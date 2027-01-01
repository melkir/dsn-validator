//! Corrections to a declaration, checked by the engine before they are returned.
//!
//! Only errors with a single possible answer are fixed without being asked:
//! stray spaces, values that are only written differently, and the totals at the
//! end of the file. Everything else must come as an explicit edit, chosen by a
//! person.
use crate::{
    check::TRAILER,
    date,
    input::{File, decode, is_utf8, parse},
    norm::{DECLARATION, Format, Norm, block_of},
    report::{Diagnostic, Outcome, Report, UTF8},
};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    sync::LazyLock,
};

const SPACES: &str = "CV01";
const FIELD_TOTAL: &str = "S90.G00.90.001/CST-11";
const DECLARATION_TOTAL: &str = "S90.G00.90.002/CST-11";
/// The codes of a value that does not fit its field.
const VALUE: &str = "CSL-";
const AUTOMATIC: [&str; 3] = [SPACES, FIELD_TOTAL, DECLARATION_TOTAL];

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
pub struct Correction {
    /// The report on the original file.
    pub report: Report,
    after: Option<Report>,
    /// The corrected file, in Latin-1.
    pub output: Vec<u8>,
    /// State of the corrected file.
    pub outcome: Outcome,
    pub changes: Vec<Change>,
    /// Diagnostics that disappeared, with their original lines.
    pub resolved: Vec<Diagnostic>,
    /// Diagnostics that appeared, with their lines in the corrected file.
    pub introduced: Vec<Diagnostic>,
}

impl Correction {
    fn unchanged(input: &[u8], report: Report) -> Self {
        Self {
            output: input.into(),
            outcome: report.outcome,
            changes: Vec::new(),
            resolved: Vec::new(),
            introduced: Vec::new(),
            report,
            after: None,
        }
    }

    /// The report on the output, even if nothing changed.
    pub fn corrected(&self) -> &Report {
        self.after.as_ref().unwrap_or(&self.report)
    }
}

/// A line that is new without `before`, and deleted without `after`.
#[derive(Clone)]
struct Line {
    origin: Option<usize>,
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

struct Draft {
    lines: Vec<Line>,
    ending: &'static str,
    /// The original file is not in Latin-1, so a new accent would mix two encodings.
    utf8: bool,
}

impl Draft {
    fn new(input: &[u8]) -> Self {
        let text = decode(input);
        let windows = text.contains('\n') && !text.replace("\r\n", "").contains('\n');
        let ending = if windows { "\r\n" } else { "\n" };
        // The last line is empty when the file ends with a line ending.
        let lines = text.split(ending).enumerate().map(|(index, line)| Line {
            origin: Some(index + 1),
            before: Some(line.into()),
            after: Some(line.into()),
            reason: None,
            edited: false,
        });
        Self { lines: lines.collect(), ending, utf8: is_utf8(input) }
    }

    fn output(&self) -> Vec<u8> {
        let lines: Vec<_> = self.lines.iter().filter_map(|line| line.after.as_deref()).collect();
        // Every character comes from the file or from `record`.
        lines.join(self.ending).chars().filter_map(|c| u8::try_from(c).ok()).collect()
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

    fn apply(&mut self, norm: &Norm, edits: &[Edit]) -> Result<()> {
        let accented = edits.iter().any(|edit| match &edit.action {
            Action::Replace { value: text }
            | Action::Rewrite { text }
            | Action::Insert { value: text }
            | Action::Append { value: text } => !text.is_ascii(),
            Action::Delete | Action::Move { .. } => false,
        });
        ensure!(!(self.utf8 && accented), "{UTF8}");
        let mut inserted: BTreeMap<usize, BTreeMap<&str, Line>> = BTreeMap::new();
        let mut moved: BTreeMap<usize, Vec<Line>> = BTreeMap::new();
        let known = |lines: &[Line], number: usize| {
            // What follows the last line ending is no line.
            let end = lines.last().is_none_or(|line| line.field().is_empty());
            let found = (1..=lines.len() - usize::from(end)).contains(&number);
            ensure!(found, "la ligne {number} n'existe pas");
            Ok(())
        };
        for Edit { line: number, field, action } in edits {
            known(&self.lines, *number)?;
            let index = number - 1;
            let field = field.as_deref();
            if let Action::Move { after } = action {
                known(&self.lines, *after)?;
            }
            if let Action::Insert { value } = action {
                let field = field.context("un ajout doit nommer sa rubrique")?;
                let after = Some(record(norm, field, value)?);
                let at = self.place(index, field);
                let present = self.lines.get(at).is_some_and(|line| line.field() == field);
                let new = Line { origin: None, before: None, after, reason: None, edited: true };
                let twice = inserted.entry(at).or_default().insert(field, new).is_some();
                ensure!(!present && !twice, "{field} existe déjà près de la ligne {number}");
                continue;
            }
            if let Action::Append { value } = action {
                let field = field.context("un ajout doit nommer sa rubrique")?;
                let after = Some(record(norm, field, value)?);
                let new = Line { origin: None, before: None, after, reason: None, edited: true };
                moved.entry(*number).or_default().push(new);
                continue;
            }
            let Some(line) = self.lines.get_mut(index) else {
                continue;
            };
            let held = line.field().to_string();
            if let Some(field) = field {
                ensure!(held == field, "la ligne {number} ne contient pas {field}");
            }
            ensure!(line.after == line.before, "la ligne {number} est modifiée deux fois");
            line.edited = true;
            line.after = match action {
                Action::Replace { value } => Some(record(norm, &held, value)?),
                Action::Rewrite { text } => Some(writable("la ligne", text)?.into()),
                Action::Move { after } => {
                    let new = Line { origin: None, before: None, edited: false, ..line.clone() };
                    moved.entry(*after).or_default().push(new);
                    None
                }
                Action::Insert { .. } | Action::Append { .. } | Action::Delete => None,
            };
        }
        for (at, lines) in inserted {
            moved.entry(at).or_default().extend(lines.into_values());
        }
        // From the end, so that the other positions stay valid.
        for (at, lines) in moved.into_iter().rev() {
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
}

fn record(norm: &Norm, field: &str, value: &str) -> Result<String> {
    ensure!(norm.field(field).is_some(), "la rubrique {field} n'existe pas dans la norme");
    Ok(format!("{field},'{}'", writable(field, value)?))
}

fn writable<'a>(place: &str, text: &'a str) -> Result<&'a str> {
    ensure!(!text.contains(char::is_control), "caractère de contrôle dans {place}");
    if text.chars().any(|c| u8::try_from(c).is_err()) {
        bail!("{place} contient un caractère absent de Latin-1");
    }
    Ok(text)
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
    let code = || Some((padded(value, format.values)?, "Code écrit comme dans la norme."));
    let found = [amount, day(), code()].into_iter().flatten();
    let (new, reason) = found.into_iter().find(|(new, _)| format.anomalies(new).is_empty())?;
    Some((format!("{id},'{new}'"), reason))
}

/// The only possible correction of a line, if there is one.
fn repair(code: &str, record: &str, totals: [usize; 2]) -> Option<(String, &'static str)> {
    const TOTAL: &str = "Total recalculé. Vérifiez qu'aucune ligne ne manque dans le fichier.";
    let [fields, declarations] = totals;
    match code {
        SPACES => Some((trim(record)?, "Espaces superflus retirés.")),
        FIELD_TOTAL => Some((format!("S90.G00.90.001,'{fields}'"), TOTAL)),
        DECLARATION_TOTAL => Some((format!("S90.G00.90.002,'{declarations}'"), TOTAL)),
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

#[derive(Clone, Copy)]
enum Mode<'a> {
    Automatic,
    Edit(&'a [Edit]),
}

impl Diagnostic {
    /// Whether the line should not be there at all: the norm does not know its field, or
    /// forbids it. Some rules do only that, and say no more. Others forbid a field because of
    /// another one, which may be the wrong one.
    pub fn unexpected(&self) -> bool {
        ["CV10", "CST-04"].contains(&self.code.as_str())
            || self.message.eq_ignore_ascii_case("Rubrique interdite")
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

    /// Preview automatic changes using diagnostics from the same input, norm and year.
    pub fn suggestions(&self, input: &[u8], diagnostics: &[Diagnostic], year: i32) -> Vec<Change> {
        if !diagnostics.iter().any(Diagnostic::fixable) {
            return Vec::new();
        }
        let mut draft = Draft::new(input);
        self.repair(&mut draft, diagnostics, Mode::Automatic, year);
        draft.changes()
    }

    /// Make the corrections that need no choice.
    pub fn fix(&self, input: &[u8], year: i32) -> Result<Correction> {
        self.automatic(input, self.check(input, year), year)
    }

    /// Preview remaining automatic fixes after a manual edit, which may change editions.
    pub fn fix_after(&self, edit: Correction, year: i32) -> Result<Correction> {
        let report = edit.after.unwrap_or(edit.report);
        if report.norm != self.edition().name() {
            return self.fix(&edit.output, year);
        }
        self.automatic(&edit.output, report, year)
    }

    fn automatic(&self, input: &[u8], report: Report, year: i32) -> Result<Correction> {
        if !report.diagnostics.iter().any(Diagnostic::fixable) {
            return Ok(Correction::unchanged(input, report));
        }
        self.compare(input, Mode::Automatic, report, year)
    }

    /// Apply edits. These lines are also written as the norm expects, and the
    /// totals follow when lines are added or removed. Nothing else changes.
    pub fn edit(&self, input: &[u8], edits: &[Edit], year: i32) -> Result<Correction> {
        self.revise(input, self.check(input, year), edits, year)
    }

    /// Apply edits to a file that this norm already checked, in the same year.
    pub fn revise(
        &self,
        input: &[u8],
        report: Report,
        edits: &[Edit],
        year: i32,
    ) -> Result<Correction> {
        self.compare(input, Mode::Edit(edits), report, year)
    }

    /// Correct a file, and compare the diagnostics before and after.
    fn compare(
        &self,
        input: &[u8],
        mode: Mode<'_>,
        before: Report,
        year: i32,
    ) -> Result<Correction> {
        let mut draft = Draft::new(input);
        let edited = match mode {
            Mode::Automatic | Mode::Edit([]) => None,
            Mode::Edit(edits) => {
                draft.apply(self, edits)?;
                let output = draft.output();
                let report = self.check(&output, year);
                // The edits may name another norm, which must be a known one.
                let unknown = |report: &Report| report.outcome == Outcome::NotChecked;
                ensure!(
                    !unknown(&report) || !unknown(&Self::of(&output).check(&output, year)),
                    "{}",
                    report.notice
                );
                Some(report)
            }
        };
        let base = edited.as_ref().unwrap_or(&before);
        let repaired = self.repair(&mut draft, &base.diagnostics, mode, year);
        let Some(after) = repaired.or(edited) else {
            return Ok(Correction::unchanged(input, before));
        };
        let outcome = after.outcome;
        let changes = draft.changes();
        let output = draft.output();
        let lines = draft.numbered();
        let old = keyed(&before, Some);
        let new = keyed(&after, |line| lines.get(&line)?.origin);
        let resolved =
            old.iter().filter(|(k, _)| !new.contains_key(*k)).map(|(_, d)| (*d).clone()).collect();
        let introduced =
            new.iter().filter(|(k, _)| !old.contains_key(*k)).map(|(_, d)| (*d).clone()).collect();
        Ok(Correction {
            report: before,
            after: Some(after),
            output,
            outcome,
            changes,
            resolved,
            introduced,
        })
    }

    /// Fix what has a single answer, and keep a fix only if it works. Returns
    /// nothing if there is nothing to fix.
    fn repair(
        &self,
        draft: &mut Draft,
        before: &[Diagnostic],
        mode: Mode<'_>,
        year: i32,
    ) -> Option<Report> {
        if matches!(mode, Mode::Edit(_)) && !before.iter().any(Diagnostic::fixable) {
            return None;
        }
        let input = draft.output();
        let mut file = parse(&input).unwrap_or_default();
        self.open(&mut file);
        let File { fields, texts } = &file;
        let opened = fields.iter().filter(|field| field.opens);
        let declarations = opened.filter(|field| block_of(texts.id(field)) == DECLARATION).count();
        // The lines up to the end of the block that holds the total.
        let lines_to = |number: usize| {
            let own = fields.iter().skip(number).take_while(|field| !field.opens);
            number + own.take_while(|field| block_of(texts.id(field)) == TRAILER).count()
        };
        let counted = draft.lines.iter().any(|l| l.before.is_none() || l.after.is_none());
        let allowed = |line: &Line, code: &str| match mode {
            Mode::Automatic => true,
            Mode::Edit(_) => {
                line.edited || counted && [FIELD_TOTAL, DECLARATION_TOTAL].contains(&code)
            }
        };
        let mut lines = draft.numbered();
        let mut saved = BTreeMap::new();
        for diagnostic in before {
            let Some(number) = diagnostic.line else {
                continue;
            };
            let line = lines.get_mut(&number).filter(|line| allowed(line, &diagnostic.code));
            let Some(line) = line else {
                continue;
            };
            let text = line.after.as_deref().unwrap_or_default();
            // The error of a missing total is on the line of another field.
            let misplaced = diagnostic.field.as_deref().is_some_and(|field| field != line.field());
            if misplaced && AUTOMATIC.contains(&diagnostic.code.as_str()) {
                continue;
            }
            // A value that also has stray spaces may miss a digit.
            let format = self.field(line.field()).map(|spec| spec.format);
            let fix = match diagnostic.code.starts_with(VALUE) {
                true if saved.contains_key(&number) => None,
                true => format.and_then(|format| rewrite(format, text)),
                false => repair(&diagnostic.code, text, [lines_to(number), declarations]),
            };
            if let Some((text, reason)) = fix {
                saved.entry(number).or_insert_with(|| line.clone());
                (line.after, line.reason) = (Some(text), Some(reason));
            }
        }
        if saved.is_empty() {
            return None;
        }
        let after = self.check(&draft.output(), year);
        let attempted = saved.len();
        let doubtful = doubtful(before, &after);
        saved.retain(|line, _| doubtful.contains(line));
        if saved.is_empty() {
            return Some(after);
        }
        let kept = saved.len() < attempted;
        let mut lines = draft.numbered();
        for (number, line) in saved {
            if let Some(changed) = lines.get_mut(&number) {
                **changed = line;
            }
        }
        // Restoring every candidate also restores the original report.
        kept.then(|| self.check(&draft.output(), year))
    }
}
