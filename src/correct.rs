//! Corrections to a declaration, checked by the engine before they are returned.
//!
//! Only errors with a single possible answer are fixed without being asked:
//! stray spaces, values that are only written differently, and the totals at the
//! end of the file. Everything else must come as an explicit edit, chosen by a
//! person.
use crate::{
    check::{DECLARATION, TRAILER},
    date,
    input::{self, File, decode, is_utf8},
    norm::{Format, Norm, block_of},
    report::{Diagnostic, Outcome, Report, UTF8},
};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    sync::LazyLock,
};

const SPACES: &str = "CV01";
const FIELD_TOTAL: &str = "S90.G00.90.001/CST-11";
const DECLARATION_TOTAL: &str = "S90.G00.90.002/CST-11";
/// The codes of a value that does not fit its field.
const VALUE: &str = "CSL-";
const AUTOMATIC: [&str; 3] = [SPACES, FIELD_TOTAL, DECLARATION_TOTAL];
/// How finely the fixes of one field are split. Each part can take two checks of the file.
const PARTS: usize = 16;

/// A change to the original file. Every line number refers to that file, and
/// `field`, if given, must name what is there, so that an outdated edit is refused.
/// An insertion needs it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Edit {
    pub line: usize,
    pub field: Option<String>,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Replace {
        value: String,
    },
    /// Replace all of the line, such as one that cannot be read.
    Rewrite {
        text: String,
    },
    /// Add a field to the block that holds the line, at its place in the norm.
    /// A field of another block goes right after the line.
    Insert {
        value: String,
    },
    /// Add a field right after the line. It opens a new block unless it follows the line in the
    /// norm. Fields added after the same line keep the order of their edits.
    Append {
        value: String,
    },
    Delete,
    /// Put the line right after another one. Lines moved to the same place keep
    /// the order of their edits.
    Move {
        after: usize,
    },
}

/// What happened to one line of the corrected file, or of the original one for
/// a deletion.
#[derive(Debug, Serialize)]
pub struct Change {
    pub line: usize,
    pub field: String,
    pub before: Option<String>,
    pub after: Option<String>,
    /// Why a change was made without being asked.
    pub reason: Option<&'static str>,
}

#[derive(Debug)]
pub struct Correction<'a> {
    /// The report on the original file, and the one on the output.
    pub before: Report,
    pub after: Report,
    /// The corrected file, in Latin-1. It is the original one if nothing changed.
    pub output: Cow<'a, [u8]>,
    pub changes: Vec<Change>,
    /// Diagnostics that disappeared, with their original lines.
    pub resolved: Vec<Diagnostic>,
    /// Diagnostics that appeared, with their lines in the corrected file.
    pub introduced: Vec<Diagnostic>,
}

#[derive(Clone, Copy)]
enum Ending {
    Lf,
    CrLf,
}

impl Ending {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Lf => b"\n",
            Self::CrLf => b"\r\n",
        }
    }
}

/// A line that is new without `before`, and deleted without `after`.
#[derive(Clone, Default)]
struct Line {
    origin: Option<usize>,
    ending: Option<Ending>,
    before: Option<String>,
    after: Option<String>,
    reason: Option<&'static str>,
    edited: bool,
}

impl Line {
    fn field(&self) -> &str {
        let text = self.before.as_ref().or(self.after.as_ref());
        let field = text.and_then(|text| text.split(',').next());
        field.unwrap_or_default().trim_ascii_end()
    }
}

/// An automatic correction of a line, which can be undone.
struct Fix {
    number: usize,
    original: Line,
    text: String,
    reason: &'static str,
}

/// How fixes are tried.
struct Trial<'a> {
    norm: &'a Norm,
    year: i32,
    /// The fixes of one field that are not split any more.
    least: usize,
}

impl Trial<'_> {
    fn check(&self, output: &[u8]) -> Report {
        self.norm.check(output, self.year)
    }
}

struct Draft {
    lines: Vec<Line>,
    ending: Ending,
    /// The original file is not in Latin-1, so a new accent would mix two encodings.
    utf8: bool,
}

impl Draft {
    fn new(input: &[u8]) -> Self {
        let text = decode(input);
        let mut windows = 0;
        let mut records = text.split('\n').peekable();
        let mut lines = Vec::new();
        while let Some(record) = records.next() {
            let (text, ending) = match (records.peek(), record.strip_suffix('\r')) {
                (None, _) => (record, None),
                (Some(_), Some(text)) => {
                    windows += 1;
                    (text, Some(Ending::CrLf))
                }
                (Some(_), None) => (record, Some(Ending::Lf)),
            };
            lines.push(Line {
                origin: Some(lines.len() + 1),
                ending,
                before: Some(text.into()),
                after: Some(text.into()),
                ..Line::default()
            });
        }
        // New lines use the majority ending. The last record has no separator.
        let ending = if windows * 2 >= lines.len() { Ending::CrLf } else { Ending::Lf };
        Self { lines, ending, utf8: is_utf8(input) }
    }

    fn output(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut separator = &[][..];
        for line in &self.lines {
            let Some(text) = &line.after else { continue };
            bytes.extend_from_slice(separator);
            // Every character comes from the file or from `writable`.
            bytes.extend(text.chars().filter_map(|c| u8::try_from(c).ok()));
            separator = line.ending.unwrap_or(self.ending).bytes();
        }
        bytes
    }

    /// The lines of the corrected file, by line number.
    fn numbered(&mut self) -> BTreeMap<usize, &mut Line> {
        (1..).zip(self.lines.iter_mut().filter(|line| line.after.is_some())).collect()
    }

    /// The index at which a new field goes.
    fn place(&self, index: usize, field: &str) -> usize {
        let id = |at: usize| self.lines.get(at).map_or("", Line::field);
        if block_of(id(index)) != block_of(field) {
            return index + 1;
        }
        let continues = |at: usize| {
            let previous = at.checked_sub(1).map_or("", id);
            block_of(previous) == block_of(id(at)) && previous < id(at)
        };
        let start = (0..=index).rev().find(|at| !continues(*at)).unwrap_or(index);
        let mut after = start + 1..;
        if id(start) >= field {
            return start;
        }
        after.find(|at| id(*at) >= field || !continues(*at)).unwrap_or(index)
    }

    fn writable<'a>(&self, place: &str, text: &'a str) -> Result<&'a str> {
        ensure!(!self.utf8 || text.is_ascii(), "{UTF8}");
        ensure!(!text.contains(char::is_control), "caractère de contrôle dans {place}");
        let latin = text.chars().all(|c| u8::try_from(c).is_ok());
        ensure!(latin, "{place} contient un caractère absent de Latin-1");
        Ok(text)
    }

    fn record(&self, norm: &Norm, field: &str, value: &str) -> Result<String> {
        ensure!(norm.id(field).is_some(), "la rubrique {field} n'existe pas dans la norme");
        Ok(format!("{field},'{}'", self.writable(field, value)?))
    }

    /// The index of a line.
    fn index(&self, number: usize) -> Result<usize> {
        // What follows the last line ending is no line.
        let end = self.lines.last().is_none_or(|line| line.field().is_empty());
        let known = (1..=self.lines.len() - usize::from(end)).contains(&number);
        ensure!(known, "la ligne {number} n'existe pas");
        Ok(number - 1)
    }

    /// A line to edit, which must hold this field if there is one.
    fn line(&mut self, number: usize, field: Option<&str>) -> Result<&mut Line> {
        let index = self.index(number)?;
        let line = self.lines.get_mut(index).context("aucune ligne")?;
        if let Some(field) = field {
            ensure!(line.field() == field, "la ligne {number} ne contient pas {field}");
        }
        ensure!(line.after == line.before, "la ligne {number} est modifiée deux fois");
        line.edited = true;
        Ok(line)
    }

    fn apply(&mut self, norm: &Norm, edits: &[Edit]) -> Result<()> {
        // By position. Lines at the end of another one come before those at their own place,
        // which are in the order of their fields.
        let mut added: BTreeMap<(usize, Option<&str>), Vec<Line>> = BTreeMap::new();
        for Edit { line: number, field, action } in edits {
            let (index, field) = (self.index(*number)?, field.as_deref());
            let named = || field.context("un ajout doit nommer sa rubrique");
            let new = |after| Line { after: Some(after), edited: true, ..Line::default() };
            match action {
                Action::Insert { value } => {
                    let field = named()?;
                    let new = new(self.record(norm, field, value)?);
                    let at = self.place(index, field);
                    let added = added.entry((at, Some(field))).or_default();
                    let present = self.lines.get(at).is_some_and(|line| line.field() == field);
                    let twice = present || !added.is_empty();
                    ensure!(!twice, "{field} existe déjà près de la ligne {number}");
                    added.push(new);
                }
                Action::Append { value } => {
                    let new = new(self.record(norm, named()?, value)?);
                    added.entry((*number, None)).or_default().push(new);
                }
                Action::Replace { value } => {
                    let held = self.line(*number, field)?.field().to_string();
                    let text = self.record(norm, &held, value)?;
                    self.lines.get_mut(index).context("aucune ligne")?.after = Some(text);
                }
                Action::Rewrite { text } => {
                    let text = self.writable("la ligne", text)?.into();
                    self.line(*number, field)?.after = Some(text);
                }
                Action::Delete => self.line(*number, field)?.after = None,
                Action::Move { after } => {
                    self.index(*after)?;
                    let source = self.line(*number, field)?;
                    let moved = Line {
                        after: source.after.take(),
                        ending: source.ending,
                        ..Line::default()
                    };
                    added.entry((*after, None)).or_default().push(moved);
                }
            }
        }
        // From the end, so that the other positions stay valid.
        for ((at, _), lines) in added.into_iter().rev() {
            self.lines.splice(at..at, lines);
        }
        Ok(())
    }

    fn changes(&self) -> Vec<Change> {
        let mut number = 0;
        let mut changes = Vec::new();
        for line in &self.lines {
            number += usize::from(line.after.is_some());
            if line.before != line.after {
                changes.push(Change {
                    line: line.origin.filter(|_| line.after.is_none()).unwrap_or(number),
                    field: line.field().into(),
                    before: line.before.clone(),
                    after: line.after.clone(),
                    reason: line.reason,
                });
            }
        }
        changes
    }

    /// Fix what has a single answer, on all lines or on those that an edit concerns, and keep
    /// a fix only if it works. Returns nothing if there is nothing to fix.
    fn repair(
        &mut self,
        norm: &Norm,
        before: &[Diagnostic],
        everywhere: bool,
        year: i32,
    ) -> Option<Report> {
        if !before.iter().any(Diagnostic::fixable) {
            return None;
        }
        let input = self.output();
        let file = File::parse(norm, &input).unwrap_or_default();
        let counted = self.lines.iter().any(|l| l.before.is_none() || l.after.is_none());
        let lines = self.numbered();
        let mut fixes: BTreeMap<usize, Fix> = BTreeMap::new();
        for d in before {
            let Some(number) = d.line else { continue };
            let Some(line) = lines.get(&number) else { continue };
            let total = d.total();
            // The error of a missing total is on the line of another field.
            let own = d.field.as_deref().is_none_or(|field| field == line.field());
            let earlier = fixes.get(&number).map(|fix| fix.text.as_str());
            // A value that also has stray spaces may miss a digit.
            let twice = d.code.starts_with(VALUE) && earlier.is_some();
            if !own || twice || !(everywhere || line.edited || counted && total) {
                continue;
            }
            let text = earlier.or(line.after.as_deref()).unwrap_or_default();
            if let Some((text, reason)) = repair(norm, &file, d, text) {
                fixes.insert(number, Fix { number, original: (**line).clone(), text, reason });
            }
        }
        let mut fixes: Vec<_> = fixes.values().collect();
        fixes.sort_by(|a, b| a.original.field().cmp(b.original.field()));
        let trial = Trial { norm, year, least: fixes.len().div_ceil(PARTS) };
        self.keep(&trial, before, fixes)
    }

    /// Make the fixes that remove diagnostics without adding any, in the order of their fields.
    /// If they fail together, try them in parts. Returns the new report, or nothing if no fix
    /// is kept.
    fn keep(
        &mut self,
        trial: &Trial<'_>,
        before: &[Diagnostic],
        mut fixes: Vec<&Fix>,
    ) -> Option<Report> {
        if fixes.is_empty() {
            return None;
        }
        self.write(&fixes);
        let mut after = trial.check(&self.output());
        let doubtful = doubtful(before, &after);
        let (wrong, right): (Vec<_>, Vec<_>) =
            fixes.iter().partition(|fix| doubtful.contains(&fix.number));
        if !wrong.is_empty() {
            self.restore(&wrong);
            // A value that is still malformed would be so alone too. A total may not.
            let malformed = |d: &&Diagnostic| d.fixable() && !d.total();
            let stuck: HashSet<_> =
                after.diagnostics.iter().filter(malformed).filter_map(|d| d.line).collect();
            fixes.retain(|fix| !stuck.contains(&fix.number));
            if !right.is_empty() {
                after = trial.check(&self.output());
            }
        }
        // A corrected code can enable a check on a different line.
        let checked = after.outcome != Outcome::NotChecked;
        if !right.is_empty() && checked && improves(before, &after.diagnostics) {
            return Some(after);
        }
        self.restore(&right);
        self.split(trial, before, fixes, wrong.is_empty())
    }

    /// Try two parts of fixes that fail together. `all` tells that they failed with each of them
    /// applied, so that the second part fails too once the first one is.
    fn split(
        &mut self,
        trial: &Trial<'_>,
        before: &[Diagnostic],
        mut first: Vec<&Fix>,
        all: bool,
    ) -> Option<Report> {
        let second = first.split_off(middle(&first, trial.least)?);
        let fixed = self.keep(trial, before, first.clone());
        let left = fixed.as_ref().map_or(before, |report| &report.diagnostics);
        let fails = all && self.holds(&first);
        let rest = if fails {
            self.split(trial, left, second, all)
        } else {
            self.keep(trial, left, second)
        };
        rest.or(fixed)
    }

    /// Whether all of these fixes are made.
    fn holds(&mut self, fixes: &[&Fix]) -> bool {
        let lines = self.numbered();
        let made = |fix: &&Fix| lines.get(&fix.number)?.after.as_ref().map(|t| *t == fix.text);
        fixes.iter().all(|fix| made(fix) == Some(true))
    }

    fn write(&mut self, fixes: &[&Fix]) {
        let mut lines = self.numbered();
        for fix in fixes {
            if let Some(line) = lines.get_mut(&fix.number) {
                (line.after, line.reason) = (Some(fix.text.clone()), Some(fix.reason));
            }
        }
    }

    fn restore(&mut self, fixes: &[&Fix]) {
        let mut lines = self.numbered();
        for fix in fixes {
            if let Some(line) = lines.get_mut(&fix.number) {
                **line = fix.original.clone();
            }
        }
    }
}

/// Where to split fixes that fail together, if they can be. Lines of the same field often fail
/// for the same reason, so a field is only split when it is alone.
fn middle(fixes: &[&Fix], least: usize) -> Option<usize> {
    let pairs = (1..).zip(fixes.iter().zip(fixes.iter().skip(1)));
    let fields: Vec<_> = pairs
        .filter(|(_, (a, b))| a.original.field() != b.original.field())
        .map(|(at, _)| at)
        .collect();
    let half = (fixes.len() > least).then_some(fixes.len() / 2);
    fields.get(fields.len() / 2).copied().or(half)
}

/// Whether the diagnostics are strictly fewer, without any new one, counting duplicates.
fn improves(before: &[Diagnostic], after: &[Diagnostic]) -> bool {
    if after.len() >= before.len() {
        return false;
    }
    let mut counts = BTreeMap::new();
    for diagnostic in before {
        *counts.entry(diagnostic).or_insert(0_usize) += 1;
    }
    after.iter().all(|d| {
        counts.get_mut(d).is_some_and(|count| {
            let Some(left) = count.checked_sub(1) else { return false };
            *count = left;
            true
        })
    })
}

/// Remove the spaces around the separator and the value. An empty value or a
/// control character has no obvious correction.
fn trim(record: &str) -> Option<String> {
    let (id, value) = record.split_once(',')?;
    let value = value.trim_ascii_start().strip_prefix('\'')?.strip_suffix('\'')?;
    let (id, value) = (id.trim_ascii_end(), value.trim_ascii());
    let obvious = !value.is_empty() && !record.contains(char::is_control);
    obvious.then(|| format!("{id},'{value}'"))
}

/// An amount with a decimal comma, a single decimal or spaces between thousands.
fn amount(value: &str) -> Option<String> {
    static AMOUNT: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"^(-?(?:[0-9]+|[0-9]{1,3}(?:[ \x{a0}][0-9]{3})+))[.,]([0-9]{1,2})$").ok()
    });
    let [whole, decimals] = AMOUNT.as_ref()?.captures(value)?.extract().1;
    Some(format!("{}.{decimals:0<2}", whole.replace([' ', '\u{a0}'], "")))
}

/// A French or ISO date with separators.
fn day(value: &str) -> Option<String> {
    let parts: Vec<_> = value.split(['/', '-', '.', ' ']).collect();
    let digits = match parts[..] {
        [day, month, year] if (day.len(), month.len(), year.len()) == (2, 2, 4) => {
            [day, month, year]
        }
        [year, month, day] if (year.len(), month.len(), day.len()) == (4, 2, 2) => {
            [day, month, year]
        }
        _ => return None,
    };
    Some(digits.concat()).filter(|text| date::parse(text).is_some())
}

/// The only code of a list that is the same number, such as 01 for 1.
fn padded(value: &str, listed: &[&str]) -> Option<String> {
    let number = |text: &str| -> Option<u32> {
        text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse().ok())?
    };
    let wanted = number(value)?;
    let mut same = listed.iter().filter(|code| number(code) == Some(wanted));
    same.next().filter(|_| same.next().is_none()).map(ToString::to_string)
}

/// The same value in the form that the norm expects.
fn rewrite(format: &Format, record: &str) -> Option<(String, &'static str)> {
    let (id, value) = record.split_once(',')?;
    let value = value.strip_prefix('\'')?.strip_suffix('\'')?;
    let amount = amount(value).map(|new| (new, "Montant écrit avec un point et deux décimales."));
    let day = || Some((day(value)?, "Date écrite sans séparateur."));
    let code = || Some((padded(value, &format.values)?, "Code écrit comme dans la norme."));
    let found = [amount, day(), code()].into_iter().flatten();
    let (new, reason) = found.into_iter().find(|(new, _)| format.anomalies(new).is_empty())?;
    Some((format!("{id},'{new}'"), reason))
}

/// The only possible correction of a line, if there is one.
fn repair(
    norm: &Norm,
    file: &File<'_>,
    d: &Diagnostic,
    record: &str,
) -> Option<(String, &'static str)> {
    const TOTAL: &str = "Total recalculé. Vérifiez qu'aucune ligne ne manque dans le fichier.";
    let kind = |field| file.texts.block(field);
    match d.code.as_str() {
        SPACES => Some((trim(record)?, "Espaces superflus retirés.")),
        FIELD_TOTAL => {
            // The lines up to the end of the block that holds the total.
            let rest = file.fields.iter().skip(d.line?);
            let own = rest.take_while(|field| !field.opens && kind(field) == TRAILER).count();
            Some((format!("S90.G00.90.001,'{}'", d.line? + own), TOTAL))
        }
        DECLARATION_TOTAL => {
            let kinds = input::blocks(&file.fields).filter_map(|block| block.first().map(kind));
            let count = kinds.filter(|kind| *kind == DECLARATION).count();
            Some((format!("S90.G00.90.002,'{count}'"), TOTAL))
        }
        code if code.starts_with(VALUE) => {
            let spec = norm.field(norm.id(d.field.as_deref()?)?)?;
            rewrite(spec.format.get(), record)
        }
        _ => None,
    }
}

/// The lines that kept their problem, or have a malformed value or a new problem.
/// Then the fix is not the only possible answer: ' 1011990' may stand for
/// 01011990.
fn doubtful(before: &[Diagnostic], after: &Report) -> HashSet<usize> {
    let known: HashSet<_> = before.iter().map(|d| (d.line, d.code.as_str())).collect();
    let after = after.diagnostics.iter();
    let wrong = after.filter(|d| d.fixable() || !known.contains(&(d.line, d.code.as_str())));
    wrong.filter_map(|d| d.line).collect()
}

/// Diagnostics by original line, or by a number that no original line has.
type Diagnostics<'a> = BTreeMap<(Option<usize>, &'a str, Option<&'a str>, &'a str), &'a Diagnostic>;

fn keyed(report: &Report, origin: impl Fn(usize) -> Option<usize>) -> Diagnostics<'_> {
    report
        .diagnostics
        .iter()
        .map(|d| {
            let line = d.line.map(|line| origin(line).unwrap_or(usize::MAX - line));
            ((line, d.code.as_str(), d.field.as_deref(), d.message.as_str()), d)
        })
        .collect()
}

impl Diagnostic {
    /// Whether the line should not be there at all: the norm does not know its field, or
    /// forbids it. Some rules do only that, and say no more. Others forbid a field because of
    /// another one, which may be the wrong one.
    pub fn unexpected(&self) -> bool {
        ["CV10", "CST-04"].contains(&self.code.as_str())
            || self.message.eq_ignore_ascii_case("Rubrique interdite")
    }

    fn total(&self) -> bool {
        [FIELD_TOTAL, DECLARATION_TOTAL].contains(&self.code.as_str())
    }

    /// Whether a correction that needs no choice, if the line has one, removes it.
    pub fn fixable(&self) -> bool {
        AUTOMATIC.contains(&self.code.as_str()) || self.code.starts_with(VALUE)
    }
}

impl Norm {
    /// The lines that edits change, without any check.
    pub fn apply(&self, input: &[u8], edits: &[Edit]) -> Result<Vec<Change>> {
        let mut draft = Draft::new(input);
        draft.apply(self, edits)?;
        Ok(draft.changes())
    }

    /// Apply edits to a file, given its report in the same year. These lines are also written
    /// as the norm expects, and the totals follow when lines are added or removed. Nothing else
    /// changes. Without any edit, make the corrections that need no choice.
    pub fn correct<'a>(
        &self,
        input: &'a [u8],
        before: Report,
        edits: &[Edit],
        year: i32,
    ) -> Result<Correction<'a>> {
        if edits.is_empty() && !before.diagnostics.iter().any(Diagnostic::fixable) {
            return Ok(Correction {
                after: before.clone(),
                before,
                output: input.into(),
                changes: Vec::new(),
                resolved: Vec::new(),
                introduced: Vec::new(),
            });
        }
        let mut draft = Draft::new(input);
        let (norm, edited) = if edits.is_empty() {
            (self, before.clone())
        } else {
            draft.apply(self, edits)?;
            let output = draft.output();
            // The edits may name another norm, which must be a known one.
            let norm = Self::of(&output);
            let report = norm.check(&output, year);
            ensure!(report.outcome != Outcome::NotChecked, "{}", report.notice);
            (norm, report)
        };
        // Each successful pass removes at least one diagnostic and adds none,
        // so the initial diagnostic count bounds the loop and rules out cycles.
        let mut after = edited;
        while let Some(next) = draft.repair(norm, &after.diagnostics, edits.is_empty(), year) {
            after = next;
        }
        let (output, changes) = (draft.output(), draft.changes());
        let lines = draft.numbered();
        let old = keyed(&before, Some);
        let new = keyed(&after, |line| lines.get(&line)?.origin);
        let missing = |from: &Diagnostics<'_>, other: &Diagnostics<'_>| -> Vec<Diagnostic> {
            let only = from.iter().filter(|(key, _)| !other.contains_key(*key));
            only.map(|(_, d)| (*d).clone()).collect()
        };
        let (resolved, introduced) = (missing(&old, &new), missing(&new, &old));
        Ok(Correction { before, after, output: output.into(), changes, resolved, introduced })
    }
}
