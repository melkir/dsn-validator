//! Errors for people: one entry for each problem, the most serious first.
use crate::LISTED;
use dsn_validator::{Diagnostic, Norm, Severity, describe};
use std::collections::BTreeMap;

/// The same problem, everywhere it occurs. It is never empty.
pub struct Group<'a> {
    pub first: &'a Diagnostic,
    pub all: Vec<&'a Diagnostic>,
}

impl Group<'_> {
    pub fn lines(&self) -> impl Iterator<Item = usize> {
        self.all.iter().filter_map(|d| d.line)
    }
}

/// Errors, then warnings, in the order of the file.
pub fn grouped(diagnostics: &[Diagnostic]) -> Vec<Group<'_>> {
    let mut groups: BTreeMap<_, Group<'_>> = BTreeMap::new();
    for d in diagnostics {
        let group = groups.entry((&d.code, &d.field, &d.message));
        group.or_insert(Group { first: d, all: Vec::new() }).all.push(d);
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by_key(|group| (group.first.severity, group.first.line));
    groups
}

/// What the norms say that helps to correct an error.
pub fn hint(norm: &Norm, d: &Diagnostic) -> Option<String> {
    let field = d.field.as_deref()?;
    match d.code.as_str() {
        "CV10" => {
            let other = describe(field).into_iter().next()?;
            Some(format!("Cette rubrique n'existe que dans la norme {}.", other.norm))
        }
        "CST-03" | "CST-06" => {
            let about = norm.describe(field)?;
            let values = about.allowed_values.iter().zip(about.meanings);
            let values: Vec<_> = values.map(|(value, text)| format!("{value} ({text})")).collect();
            let few = (1..=LISTED).contains(&values.len());
            few.then(|| format!("Valeurs possibles : {}.", values.join(", ")))
        }
        _ => None,
    }
}

/// The errors of one declaration, and what helps to correct them.
pub struct Advice<'a> {
    pub norm: &'a Norm,
    pub resolved: &'a [Diagnostic],
}

impl Advice<'_> {
    fn on(&self, d: &Diagnostic) -> Option<String> {
        if self.resolved.contains(d) {
            return Some("Correction automatique possible avec --fix".into());
        }
        hint(self.norm, d)
    }

    /// The first place on a line that editors and terminals turn into a link.
    pub fn describe(&self, file: &str, group: &Group<'_>) -> String {
        let d = group.first;
        let kind = match d.severity {
            Severity::Error => "erreur",
            Severity::Warning => "avertissement",
        };
        let mut text = format!("{file}:{}: {kind} {}", d.line.unwrap_or(1), d.code);
        // A rule code already starts with its field.
        let field = d.field.as_ref().filter(|field| !d.code.starts_with(*field));
        text.extend(field.map(|field| format!(" {field}")));
        text.extend(d.name.as_ref().map(|name| format!(" ({name})")));
        text.push_str("\n  ");
        text += &d.message.replace('\n', "\n  ");
        text.extend(others(group).map(|others| format!("\n  {others}")));
        text.extend(self.on(d).map(|advice| format!("\n  → {advice}")));
        text + "\n"
    }
}

/// Where else the problem occurs.
fn others(group: &Group<'_>) -> Option<String> {
    let count = group.all.len() - 1;
    let mut lines: Vec<_> = group.lines().filter(|line| Some(*line) != group.first.line).collect();
    lines.dedup();
    let times = match count {
        0 => return None,
        1 => "1 autre fois".into(),
        _ => format!("{count} autres fois"),
    };
    let label = if lines.len() == 1 { "ligne" } else { "lignes" };
    let more = if lines.len() > LISTED { "…" } else { "" };
    let listed: Vec<_> = lines.iter().take(LISTED).map(ToString::to_string).collect();
    Some(match listed.as_slice() {
        [] => format!("{times} sur la même ligne"),
        _ => format!("{times}, {label} {}{more}", listed.join(", ")),
    })
}
