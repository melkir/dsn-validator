//! What a check found.
use crate::norm::{Block, Edition};
use serde::Serialize;
use std::{borrow::Cow, collections::BTreeSet};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// DSN-Val rejects the declaration.
    Error,
    Warning,
}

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

#[derive(Clone, Debug, PartialEq, Serialize)]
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

pub(crate) const UTF8: &str = "Le fichier est en UTF-8, mais une DSN se lit en ISO-8859-1. \
                               Enregistrez-le avec cet encodage.";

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
            "Contrôle partiel. Seul DSN-Val fait foi. Le fichier est en UTF-8, mais une DSN se lit \
             en ISO-8859-1. Enregistrez-le avec cet encodage."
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

/// Problems that do not come from a rule of the norm.
pub(crate) enum Anomaly {
    EmptyFile,
    Malformed,
    Spaces,
    Size,
    UnknownField,
    Detached,
    UnknownDeclaration,
    Order,
    MissingBlock(&'static str, String),
    ExcessBlock(String),
    Mandatory,
    Forbidden,
    Empty,
    Pattern,
    Length { min: usize, max: usize },
    Number,
    DateShape,
    Date,
    Characters,
    Value(&'static [&'static str]),
}

impl Anomaly {
    /// The codes that every check covers.
    pub(crate) const CHECKED: [&str; 17] = [
        "CSL-00", "CSL-01", "CSL-02", "CSL-03", "CSL-04", "CSL-05", "CSL-11", "CST-01", "CST-02",
        "CST-03", "CST-04", "CST-06", "CV01", "CV02", "CV10", "CV11", "CV12",
    ];

    pub(crate) fn missing(block: &Block) -> Self {
        let Block { id, name, .. } = block;
        Self::MissingBlock(id, format!("Le bloc obligatoire {id} ({name}) est absent."))
    }

    pub(crate) fn excess(block: &Block) -> Self {
        let problem = match block.max {
            Some(0) => "est interdit pour cette nature de déclaration",
            Some(1) => "ne peut être présent qu'une seule fois",
            _ => "est présent trop de fois",
        };
        Self::ExcessBlock(format!("Le bloc {} ({}) {problem}.", block.id, block.name))
    }

    /// The block that is missing.
    pub(crate) fn block(&self) -> Option<&'static str> {
        let Self::MissingBlock(id, _) = self else { return None };
        Some(id)
    }

    /// The code of DSN-Val and its explanation.
    pub(crate) fn describe(self) -> (&'static str, Cow<'static, str>) {
        const LISTED: usize = 12;
        let (code, text) = match self {
            Self::EmptyFile => ("empty-input", "Le fichier est vide."),
            Self::Malformed => (
                "malformed-record",
                "La ligne n'est pas une rubrique valide. Format attendu : S10.G00.00.001,'valeur'.",
            ),
            Self::Spaces => {
                ("CV01", "La ligne contient des espaces ou des caractères de contrôle interdits.")
            }
            Self::Size => ("CV02", "La valeur doit comporter entre 1 et 256 caractères."),
            Self::UnknownField => ("CV10", "La rubrique n'existe pas dans la norme."),
            Self::Detached => {
                ("CV11", "Le bloc n'est pas attendu à cet endroit. Ses rubriques sont ignorées.")
            }
            Self::UnknownDeclaration => (
                "CV12",
                "La nature de la déclaration n'est pas reconnue. Le contenu de la déclaration est ignoré.",
            ),
            Self::Order => ("CST-01", "Le bloc n'est pas dans l'ordre prévu par la norme."),
            Self::MissingBlock(_, text) | Self::ExcessBlock(text) => {
                return ("CST-02", text.into());
            }
            Self::Mandatory => ("CST-03", "La rubrique obligatoire est absente."),
            Self::Forbidden => {
                ("CST-04", "La rubrique est interdite pour cette nature de déclaration.")
            }
            Self::Empty => ("CST-06", "La rubrique est vide."),
            Self::Pattern => ("CSL-00", "La valeur ne respecte pas le format attendu."),
            Self::Length { min, max } if min == max => {
                let text = format!("La valeur doit comporter exactement {min} caractères.");
                return ("CSL-01", text.into());
            }
            Self::Length { min, max } => {
                let text = format!("La valeur doit comporter entre {min} et {max} caractères.");
                return ("CSL-01", text.into());
            }
            Self::Number => ("CSL-02", "La valeur doit être numérique."),
            Self::DateShape => ("CSL-03", "La date doit être au format JJMMAAAA."),
            Self::Date => ("CSL-04", "La date n'existe pas dans le calendrier."),
            Self::Characters => ("CSL-05", "La valeur contient des caractères interdits."),
            Self::Value(values) if values.len() <= LISTED => {
                let values = values.join(", ");
                let text = format!("La valeur doit être l'une des suivantes : {values}.");
                return ("CSL-11", text.into());
            }
            Self::Value(_) => ("CSL-11", "La valeur ne fait pas partie des valeurs autorisées."),
        };
        (code, text.into())
    }
}
