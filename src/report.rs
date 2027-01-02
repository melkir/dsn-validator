//! What a check found.
pub use crate::norm::Severity;
use crate::norm::{Block, Edition, RuleText};
use serde::Serialize;
use std::{borrow::Cow, collections::BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// At least one diagnostic is an error.
    Errors,
    /// No error among the rules that ran. This is not an official acceptance.
    NoErrors,
    /// The norm of the declaration is not supported, or not clear.
    NotChecked,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub line: Option<usize>,
    pub field: Option<String>,
    /// French name of the field.
    pub name: Option<String>,
    /// French explanation. It never quotes the declaration.
    pub message: String,
    /// The block that is missing, if this is the problem.
    #[serde(skip)]
    pub block: Option<&'static str>,
}

/// The list of the rules that ran is not written in JSON: it is long, and only tells
/// what the engine covers.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub outcome: Outcome,
    pub norm: &'static str,
    /// Some checks of DSN-Val are not covered, or none ran.
    pub notice: &'static str,
    /// In file order.
    pub diagnostics: Vec<Diagnostic>,
    #[serde(skip)]
    pub checked: BTreeSet<&'static str>,
    /// Rules that a missing or unusable value kept from running. Another
    /// block can still have checked them.
    pub skipped: BTreeSet<&'static str>,
}

/// Why a file is not checked.
#[derive(Clone, Copy)]
pub(crate) enum Obstacle {
    UnknownNorm,
    /// It names its norm several times, as several files put together do.
    Joined,
    /// The positions of its values do not fit.
    TooLarge,
}

macro_rules! utf8 {
    () => {
        "Le fichier est en UTF-8, mais une DSN se lit en ISO-8859-1. Enregistrez-le avec cet \
         encodage."
    };
}

/// What to do about a file in another encoding.
pub const UTF8: &str = utf8!();

impl Report {
    fn new(outcome: Outcome, edition: Edition, notice: &'static str) -> Self {
        Self {
            outcome,
            norm: edition.name(),
            notice,
            diagnostics: Vec::new(),
            checked: BTreeSet::new(),
            skipped: BTreeSet::new(),
        }
    }

    /// Without any problem yet.
    pub(crate) fn started(edition: Edition, utf8: bool) -> Self {
        let notice = if utf8 {
            concat!("Contrôle partiel. Seul DSN-Val fait foi. ", utf8!())
        } else {
            "Contrôle partiel. Seul DSN-Val fait foi."
        };
        Self::new(Outcome::NoErrors, edition, notice)
    }

    pub(crate) fn not_checked(edition: Edition, obstacle: Obstacle) -> Self {
        let notice = match obstacle {
            Obstacle::UnknownNorm => {
                "Déclaration non contrôlée. Sa version de la norme n'est pas prise en charge."
            }
            Obstacle::Joined => {
                "Déclaration non contrôlée. Le fichier indique plusieurs fois sa version de la \
                 norme, comme plusieurs envois réunis. Contrôlez-les séparément."
            }
            Obstacle::TooLarge => "Déclaration non contrôlée. Le fichier dépasse 2 Gio.",
        };
        Self::new(Outcome::NotChecked, edition, notice)
    }
}

/// A problem that is found.
pub(crate) enum Anomaly<'a> {
    Rule(&'static RuleText),
    EmptyFile,
    Malformed,
    Spaces,
    Size,
    UnknownField,
    Detached,
    UnknownDeclaration,
    Order,
    MissingBlock(&'a Block),
    ExcessBlock(&'a Block),
    Mandatory,
    Forbidden,
    Empty,
    Pattern,
    Length { min: usize, max: usize },
    Number,
    DateShape,
    Date,
    Characters,
    Value(&'a [&'static str]),
}

impl Anomaly<'_> {
    /// The codes that every check covers.
    pub(crate) const CHECKED: [&str; 17] = [
        "CSL-00", "CSL-01", "CSL-02", "CSL-03", "CSL-04", "CSL-05", "CSL-11", "CST-01", "CST-02",
        "CST-03", "CST-04", "CST-06", "CV01", "CV02", "CV10", "CV11", "CV12",
    ];

    pub(crate) fn severity(&self) -> Severity {
        if let Self::Rule(text) = self { text.severity } else { Severity::Error }
    }

    /// The code of DSN-Val and its explanation.
    pub(crate) fn describe(&self) -> (&'static str, Cow<'static, str>) {
        let fixed = |code, text: &'static str| (code, text.into());
        match self {
            Self::Rule(rule) => fixed(rule.code, rule.message),
            Self::EmptyFile => fixed("empty-input", "Le fichier est vide."),
            Self::Malformed => fixed("malformed-record", MALFORMED),
            Self::Spaces => fixed("CV01", SPACES),
            Self::Size => fixed("CV02", "La valeur doit comporter entre 1 et 256 caractères."),
            Self::UnknownField => fixed("CV10", "La rubrique n'existe pas dans la norme."),
            Self::Detached => fixed("CV11", DETACHED),
            Self::UnknownDeclaration => fixed("CV12", UNKNOWN),
            Self::Order => fixed("CST-01", "Le bloc n'est pas dans l'ordre prévu par la norme."),
            Self::MissingBlock(block) => ("CST-02", missing(block).into()),
            Self::ExcessBlock(block) => ("CST-02", excess(block).into()),
            Self::Mandatory => fixed("CST-03", "La rubrique obligatoire est absente."),
            Self::Forbidden => fixed("CST-04", FORBIDDEN),
            Self::Empty => fixed("CST-06", "La rubrique est vide."),
            Self::Pattern => fixed("CSL-00", "La valeur ne respecte pas le format attendu."),
            Self::Length { min, max } => ("CSL-01", length(*min, *max).into()),
            Self::Number => fixed("CSL-02", "La valeur doit être numérique."),
            Self::DateShape => fixed("CSL-03", "La date doit être au format JJMMAAAA."),
            Self::Date => fixed("CSL-04", "La date n'existe pas dans le calendrier."),
            Self::Characters => fixed("CSL-05", "La valeur contient des caractères interdits."),
            Self::Value(values) if values.len() > 12 => fixed("CSL-11", UNLISTED),
            Self::Value(values) => {
                let values = values.join(", ");
                ("CSL-11", format!("La valeur doit être l'une des suivantes : {values}.").into())
            }
        }
    }
}

const MALFORMED: &str =
    "La ligne n'est pas une rubrique valide. Format attendu : S10.G00.00.001,'valeur'.";
const SPACES: &str = "La ligne contient des espaces ou des caractères de contrôle interdits.";
const DETACHED: &str = "Le bloc n'est pas attendu à cet endroit. Ses rubriques sont ignorées.";
const UNKNOWN: &str = "La nature de la déclaration n'est pas reconnue. Le contenu de la \
                       déclaration est ignoré.";
const FORBIDDEN: &str = "La rubrique est interdite pour cette nature de déclaration.";
const UNLISTED: &str = "La valeur ne fait pas partie des valeurs autorisées.";

fn missing(block: &Block) -> String {
    format!("Le bloc obligatoire {} ({}) est absent.", block.id.name(), block.name)
}

fn excess(block: &Block) -> String {
    let problem = match block.max {
        Some(0) => "est interdit pour cette nature de déclaration",
        Some(1) => "ne peut être présent qu'une seule fois",
        _ => "est présent trop de fois",
    };
    format!("Le bloc {} ({}) {problem}.", block.id.name(), block.name)
}

fn length(min: usize, max: usize) -> String {
    if min == max {
        return format!("La valeur doit comporter exactement {min} caractères.");
    }
    format!("La valeur doit comporter entre {min} et {max} caractères.")
}
