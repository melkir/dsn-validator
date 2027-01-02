//! Reading and changing lines of a declaration, whose encoding is not the one of a terminal.
use crate::{changes, counted, groups::Advice, listed, read, summary, year};
use anyhow::{Context, Result, bail, ensure};
use clap::{
    Args,
    builder::{BoolValueParser, TypedValueParser},
};
use dsn_validator::{Action, Correction, Edit, Norm, Outcome, decode, replace_if_unchanged};
use std::{
    fmt::Write as _,
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

/// Where to look in a file.
#[derive(Clone)]
enum Place {
    Lines(RangeInclusive<usize>),
    /// Every line that holds this field.
    Field(String),
}

/// The lines to print.
#[derive(Args)]
pub struct Show {
    /// Déclaration à lire
    #[arg(value_name = "FICHIER")]
    pub file: PathBuf,
    /// Lignes, comme 57 ou 85-90, ou rubriques, comme S21.G00.51.010. Tout le fichier par défaut
    #[arg(value_name = "LIGNES|RUBRIQUE", value_parser = place)]
    places: Vec<Place>,
}

/// What to change. Every number is a line of the file before the command.
#[derive(Args)]
#[group(required = true, multiple = true)]
pub struct Edits {
    /// Donner une autre valeur à une ligne, comme 57=00001, ou à une rubrique présente une seule fois
    #[arg(long, value_name = "LIGNE|RUBRIQUE=VALEUR", value_parser = set)]
    set: Vec<(Place, String)>,
    /// Ajouter une rubrique au bloc de cette ligne, comme 64:S21.G00.40.039=200
    #[arg(long, value_name = "LIGNE:RUBRIQUE=VALEUR", value_parser = add)]
    add: Vec<Edit>,
    /// Supprimer des lignes, comme 20 ou 20-22
    #[arg(long, value_name = "LIGNES", value_parser = range)]
    delete: Vec<RangeInclusive<usize>>,
    /// Déplacer des lignes juste après une autre, comme 93-95:87
    #[arg(long = "move", value_name = "LIGNES:LIGNE", value_parser = moved)]
    moved: Vec<(RangeInclusive<usize>, usize)>,
}

fn number(text: &str) -> Result<usize> {
    text.parse()
        .ok()
        .filter(|line| *line > 0)
        .with_context(|| format!("{text} n'est pas une ligne"))
}

fn range(text: &str) -> Result<RangeInclusive<usize>> {
    let (first, last) = text.split_once('-').unwrap_or((text, text));
    let lines = number(first)?..=number(last)?;
    ensure!(!lines.is_empty(), "{text} va à l'envers");
    Ok(lines)
}

fn place(text: &str) -> Result<Place> {
    if text.starts_with('S') {
        return Ok(Place::Field(text.into()));
    }
    range(text).map(Place::Lines)
}

fn set(text: &str) -> Result<(Place, String)> {
    let (at, value) = text.split_once('=').context("écrivez LIGNE=VALEUR ou RUBRIQUE=VALEUR")?;
    Ok((place(at)?, value.into()))
}

fn add(text: &str) -> Result<Edit> {
    let parts = text.split_once(':').and_then(|(line, rest)| Some((line, rest.split_once('=')?)));
    let (line, (field, value)) = parts.context("écrivez LIGNE:RUBRIQUE=VALEUR")?;
    let action = Action::Insert { value: value.into() };
    Ok(Edit { line: number(line)?, field: Some(field.into()), action })
}

fn moved(text: &str) -> Result<(RangeInclusive<usize>, usize)> {
    let (lines, after) = text.split_once(':').context("écrivez LIGNES:LIGNE")?;
    let (lines, after) = (range(lines)?, number(after)?);
    ensure!(!lines.contains(&after), "la ligne {after} fait partie des lignes à déplacer");
    Ok((lines, after))
}

/// The lines of a file, as text.
fn lines(input: &[u8]) -> Vec<String> {
    let lines = input.strip_suffix(b"\n").unwrap_or(input).split(|byte| *byte == b'\n');
    lines.map(|line| decode(line.trim_ascii_end())).collect()
}

fn field(line: &str) -> &str {
    line.split(',').next().unwrap_or_default().trim_ascii_end()
}

impl Place {
    /// The numbers of the lines, at least one.
    fn find(&self, lines: &[String]) -> Result<Vec<usize>> {
        match self {
            Self::Lines(range) => {
                let last = range.end();
                ensure!(*last <= lines.len(), "la ligne {last} n'existe pas");
                Ok(range.clone().collect())
            }
            Self::Field(id) => {
                let found = (1..).zip(lines).filter(|(_, line)| field(line) == id);
                let found: Vec<_> = found.map(|(number, _)| number).collect();
                ensure!(!found.is_empty(), "aucune ligne ne contient {id}");
                Ok(found)
            }
        }
    }

    /// The only line that is meant.
    fn only(&self, lines: &[String]) -> Result<usize> {
        let found = self.find(lines)?;
        if let [line] = found[..] {
            return Ok(line);
        }
        bail!("--set change une seule ligne. Choisissez parmi {}", listed(&found))
    }
}

impl Edits {
    fn all(self, input: &[u8]) -> Result<Vec<Edit>> {
        let lines = lines(input);
        let edit = |line, action| Edit { line, field: None, action };
        let set = self
            .set
            .into_iter()
            .map(|(place, value)| Ok(edit(place.only(&lines)?, Action::Replace { value })));
        let set: Vec<_> = set.collect::<Result<_>>()?;
        let mut edits: Vec<_> = set.into_iter().chain(self.add).collect();
        for range in self.delete {
            let found = Place::Lines(range).find(&lines)?.into_iter();
            edits.extend(found.map(|line| edit(line, Action::Delete)));
        }
        for (range, after) in self.moved {
            let found = Place::Lines(range).find(&lines)?.into_iter();
            edits.extend(found.map(|line| edit(line, Action::Move { after })));
        }
        Ok(edits)
    }
}

/// Numbered lines, each with the name of its field.
pub fn show(options: &Show) -> Result<String> {
    let input = read(&options.file)?;
    let norm = Norm::of(&input);
    let lines = lines(&input);
    let asked = match options.places.as_slice() {
        [] => (1..=lines.len()).collect(),
        places => {
            let found = places.iter().map(|place| place.find(&lines));
            found.collect::<Result<Vec<_>>>()?.concat()
        }
    };
    let mut text = String::new();
    for number in asked {
        let line = lines.get(number - 1).map_or_default(String::as_str);
        let name = norm.describe(field(line)).map(|about| format!("  ({})", about.name));
        writeln!(text, "{number:>5}  {}{}", crate::printable(line), name.unwrap_or_default())?;
    }
    Ok(text)
}

/// What to do with a correction.
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Write,
    DryRun,
}

/// Read `--dry-run`, which has no value.
pub fn mode() -> impl TypedValueParser<Value = Mode> {
    BoolValueParser::new().map(|dry_run| if dry_run { Mode::DryRun } else { Mode::Write })
}

/// Write a correction to its file unless this is a dry run, and tell what changes.
pub fn save(file: &Path, input: &[u8], correction: &Correction<'_>, mode: Mode) -> Result<String> {
    let count = correction.changes.len();
    if count == 0 {
        return Ok(String::new());
    }
    let count = match mode {
        Mode::Write => {
            replace_if_unchanged(file, input, &correction.output)
                .with_context(|| file.display().to_string())?;
            counted(count, "ligne corrigée", "lignes corrigées")
        }
        Mode::DryRun => {
            counted(count, "ligne à corriger", "lignes à corriger") + ", rien n'est écrit"
        }
    };
    Ok(format!("{} : {count}\n{}", file.display(), changes(correction)?))
}

/// Change the file unless this is a dry run, then check the result.
pub fn edit(file: &Path, edits: Edits, mode: Mode) -> Result<(String, Outcome)> {
    let input = read(file)?;
    let year = year();
    let norm = Norm::of(&input);
    let correction = norm.correct(&input, norm.check(&input, year), &edits.all(&input)?, year)?;
    let norm = Norm::of(&correction.output);
    let saved = save(file, &input, &correction, mode)?;
    let report = correction.after.clone();
    let remaining = norm.correct(&correction.output, report, &[], year)?;
    let advice = Advice { norm, resolved: &remaining.resolved };
    let left = summary(file, &remaining.before, &advice);
    Ok((saved + &left, remaining.before.outcome))
}
