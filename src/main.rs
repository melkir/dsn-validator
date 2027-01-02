//! The command line.
mod edit;
mod groups;
mod lsp;
mod mcp;

use anyhow::{Context, Result, ensure};
use clap::{ArgAction::SetTrue, Args, Parser, Subcommand};
use dsn_validator::{Correction, Edition, Norm, Outcome, Report, Severity, describe};
use edit::Mode;
use groups::{Advice, grouped};
use jiff::{Timestamp, tz::Offset};
use serde::Serialize;
use std::{
    collections::VecDeque,
    fmt::Write as _,
    fs::{self, File},
    io::{self, Read, Write},
    num::NonZero,
    panic::resume_unwind,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::LazyLock,
    thread::{self, ScopedJoinHandle},
};

/// Contrôle des déclarations DSN, hors ligne et partiel. Seul DSN-Val fait foi.
#[derive(Parser)]
#[command(
    name = "dsn",
    version = versions(),
    arg_required_else_help = true,
    after_help = "\
Code de retour de check et de edit, le plus grave de tous les fichiers :
  0  aucune erreur parmi les règles contrôlées
  1  au moins une erreur
  2  option invalide ou fichier illisible
  3  déclaration non contrôlée, car sa norme est inconnue ou indiquée plusieurs fois"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// What to check, and how.
#[derive(Args)]
struct Check {
    /// Déclarations à contrôler, dossiers qui en contiennent (.dsn), ou - pour l'entrée standard
    #[arg(required = true, value_name = "FICHIER")]
    files: Vec<PathBuf>,
    /// Corriger dans les fichiers ce qui n'a qu'une réponse : espaces, écriture des valeurs, totaux
    #[arg(long)]
    fix: bool,
    /// Montrer ce que --fix corrigerait, sans rien écrire
    #[arg(long = "dry-run", requires = "fix", conflicts_with = "json", action = SetTrue, value_parser = edit::mode())]
    mode: Mode,
    /// Écrire en JSON, avec un rapport par ligne et par fichier contrôlé
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Contrôler des déclarations, et les corriger avec --fix
    Check(Check),
    /// Lire des lignes, avec leurs accents et le nom de leur rubrique
    Show(edit::Show),
    /// Modifier des lignes, recalculer les totaux, puis contrôler
    #[command(
        override_usage = "dsn edit <FICHIER> <MODIFICATIONS>...",
        after_help = "\
Les numéros sont ceux du fichier avant la commande, même avec plusieurs options :
  dsn edit juin.dsn --set 57=00001 --add 64:S21.G00.40.039=200 --delete 20-22"
    )]
    Edit {
        /// Déclaration à modifier
        #[arg(value_name = "FICHIER")]
        file: PathBuf,
        #[command(flatten)]
        edits: edit::Edits,
        /// Montrer les modifications et leur contrôle, sans rien écrire
        #[arg(long = "dry-run", action = SetTrue, value_parser = edit::mode())]
        mode: Mode,
    },
    /// Décrire une rubrique, comme S21.G00.30.018, et ses règles en JSON, pour chaque norme
    Describe { field: String },
    /// Servir un assistant, qui reçoit les erreurs mais pas les valeurs déclarées
    Mcp,
    /// Servir un éditeur, qui montre les erreurs pendant la saisie
    Lsp,
}

/// The releases of DSN-Val that the results follow.
fn versions() -> &'static str {
    static TEXT: LazyLock<String> = LazyLock::new(|| {
        let norms = Edition::ALL
            .map(|edition| format!("\nDSN-Val {} ({})", edition.release(), edition.name()));
        env!("CARGO_PKG_VERSION").to_string() + &norms.concat()
    });
    &TEXT
}

/// A report, with the file that it is about.
#[derive(Serialize)]
struct Row<'a> {
    file: &'a str,
    #[serde(flatten)]
    report: &'a Report,
}

/// Lines or values listed in one message.
const LISTED: usize = 12;

/// The first lines, and whether there are more.
fn listed(lines: &[usize]) -> String {
    let first: Vec<_> = lines.iter().take(LISTED).map(ToString::to_string).collect();
    first.join(", ") + if lines.len() > LISTED { "…" } else { "" }
}

fn year() -> i32 {
    Offset::UTC.to_datetime(Timestamp::now()).year().into()
}

fn print(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()
}

fn read(file: &Path) -> Result<Vec<u8>> {
    let mut input = Vec::new();
    let read = if file.as_os_str() == "-" {
        io::stdin().read_to_end(&mut input)
    } else {
        File::open(file).and_then(|mut file| file.read_to_end(&mut input))
    };
    read.with_context(|| file.display().to_string())?;
    Ok(input)
}

/// What a command ends with, from the least to the most serious.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Status {
    Fine,
    Errors,
    NotChecked,
    Failed,
}

impl From<Outcome> for Status {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::NoErrors => Self::Fine,
            Outcome::Errors => Self::Errors,
            Outcome::NotChecked => Self::NotChecked,
        }
    }
}

impl From<Status> for ExitCode {
    fn from(status: Status) -> Self {
        match status {
            Status::Fine => 0,
            Status::Errors => 1,
            Status::Failed => 2,
            Status::NotChecked => 3,
        }
        .into()
    }
}

fn summary(file: &Path, report: &Report, advice: &Advice<'_>) -> String {
    let file = file.display().to_string();
    if report.outcome == Outcome::NotChecked {
        return format!("{file} : {}\n", report.notice);
    }
    let groups = grouped(&report.diagnostics);
    let details: String = groups.iter().map(|group| advice.describe(&file, group)).collect();
    let warnings = report.diagnostics.iter();
    let warnings = warnings.filter(|d| d.severity == Severity::Warning).count();
    let errors = match report.diagnostics.len() - warnings {
        0 => "aucune erreur trouvée".into(),
        errors => counted(errors, "erreur", "erreurs"),
    };
    let warnings = match warnings {
        0 => String::new(),
        _ => format!(", {}", counted(warnings, "avertissement", "avertissements")),
    };
    let skipped = match report.skipped.len() {
        0 => String::new(),
        skipped => format!(", {}", counted(skipped, "règle ignorée", "règles ignorées")),
    };
    format!(
        "{details}{file} : {errors}{warnings} ({} règles{skipped}, norme {}). {}\n",
        report.checked.len(),
        report.norm,
        report.notice
    )
}

fn counted(count: usize, one: &str, several: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { several })
}

/// Report on one file, after its correction if there is one.
fn check_one(file: &Path, options: &Check) -> Result<(String, Outcome)> {
    let input = read(file)?;
    let (norm, year) = (Norm::of(&input), year());
    let report = norm.check(&input, year);
    let (mut text, report, resolved) = match (options.fix, options.json) {
        (false, true) => (String::new(), report, Vec::new()),
        (false, false) => {
            let fixes = norm.correct(&input, report, &[], year)?;
            (String::new(), fixes.before, fixes.resolved)
        }
        (true, _) => {
            let fixes = norm.correct(&input, report, &[], year)?;
            let saved = edit::save(file, &input, &fixes, options.mode)?;
            (saved, fixes.after, Vec::new())
        }
    };
    if options.json {
        let row = Row { file: &file.to_string_lossy(), report: &report };
        text = serde_json::to_string(&row)? + "\n";
    } else {
        text += &summary(file, &report, &Advice { norm, resolved: &resolved });
    }
    Ok((text, report.outcome))
}

/// The declarations in a folder and those below, in order. Links to folders are not followed.
fn declarations(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).with_context(|| folder.display().to_string())? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("dsn")) {
                found.push(path);
            }
        }
    }
    ensure!(!found.is_empty(), "{} : aucun fichier .dsn", folder.display());
    found.sort();
    Ok(found)
}

/// Print what was found in a file.
fn show(found: Result<(String, Outcome)>) -> io::Result<Status> {
    match found {
        Ok((text, outcome)) => print(&text).map(|()| outcome.into()),
        Err(error) => {
            eprintln!("{error:#}");
            Ok(Status::Failed)
        }
    }
}

/// How many files to check at once. Corrections go one by one, so that no file changes
/// before the previous ones are reported, or twice at once. So does standard input.
fn at_once(options: &Check) -> usize {
    let writes = options.fix && options.mode == Mode::Write;
    if writes || options.files.iter().any(|file| file.as_os_str() == "-") {
        return 1;
    }
    thread::available_parallelism().map_or(1, NonZero::get)
}

fn check(options: &Check) -> Result<Status> {
    let mut files = Vec::new();
    for path in &options.files {
        match path.is_dir().then(|| declarations(path)) {
            None => files.push(Ok(path.clone())),
            Some(Ok(found)) => files.extend(found.into_iter().map(Ok)),
            Some(Err(error)) => files.push(Err(error)),
        }
    }
    let limit = at_once(options);
    thread::scope(|scope| {
        let mut worst = Status::Fine;
        // The oldest comes first, to print the results in the order of the files.
        let mut running = VecDeque::new();
        let finish = |oldest: ScopedJoinHandle<'_, _>| {
            show(oldest.join().unwrap_or_else(|panic| resume_unwind(panic)))
        };
        for file in files {
            if running.len() == limit {
                worst = worst.max(running.pop_front().map_or(Ok(worst), finish)?);
            }
            running.push_back(scope.spawn(|| check_one(&file?, options)));
        }
        for oldest in running {
            worst = worst.max(finish(oldest)?);
        }
        Ok(worst)
    })
}

/// Text without characters that could disturb a terminal.
fn printable(text: &str) -> String {
    text.replace(char::is_control, "·")
}

/// Each changed line, before and after.
fn changes(correction: &Correction<'_>) -> Result<String> {
    let mut text = String::new();
    for change in &correction.changes {
        writeln!(text, "Ligne {}", change.line)?;
        for (sign, record) in [("-", &change.before), ("+", &change.after)] {
            if let Some(record) = record {
                writeln!(text, "  {sign} {}", printable(record))?;
            }
        }
        if let Some(reason) = change.reason {
            writeln!(text, "  {reason}")?;
        }
    }
    Ok(text)
}

/// Everything that a correction changes, for a person to review.
fn review(correction: &Correction<'_>) -> Result<String> {
    let mut text = changes(correction)?;
    let lists = [("Résolu", &correction.resolved), ("Nouveau", &correction.introduced)];
    for (title, found) in lists.into_iter().filter(|(_, found)| !found.is_empty()) {
        writeln!(text, "{title} : {}", found.len())?;
        for d in found {
            let message = d.message.lines().next().unwrap_or_default();
            writeln!(text, "  ligne {}, {} : {message}", d.line.unwrap_or(1), d.code)?;
        }
    }
    text += match correction.after.outcome {
        Outcome::Errors => "Il reste des erreurs.",
        Outcome::NoErrors => "Aucune erreur parmi les règles contrôlées.",
        Outcome::NotChecked => "Déclaration non contrôlée.",
    };
    Ok(text)
}

fn run(cli: Cli) -> Result<Status> {
    match cli.command {
        Command::Check(options) => {
            let piped = options.files.iter().any(|file| file.as_os_str() == "-");
            ensure!(!(options.fix && piped), "--fix corrige des fichiers, pas l'entrée standard");
            check(&options)
        }
        Command::Show(options) => {
            print(&edit::show(&options)?)?;
            Ok(Status::Fine)
        }
        Command::Edit { file, edits, mode } => {
            ensure!(file.as_os_str() != "-", "edit modifie un fichier, pas l'entrée standard");
            let (text, outcome) = edit::edit(&file, edits, mode)?;
            print(&text)?;
            Ok(outcome.into())
        }
        Command::Describe { field } => {
            let found = describe(&field);
            ensure!(!found.is_empty(), "rubrique inconnue");
            print(&(serde_json::to_string_pretty(&found)? + "\n"))?;
            Ok(Status::Fine)
        }
        Command::Lsp => lsp::run().map(|()| Status::Fine),
        Command::Mcp => mcp::run().map(|()| Status::Fine),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(status) => status.into(),
        // A reader such as head may close the pipe early.
        Err(error)
            if error.downcast_ref().map(io::Error::kind) == Some(io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("dsn : {error:#}");
            Status::Failed.into()
        }
    }
}
