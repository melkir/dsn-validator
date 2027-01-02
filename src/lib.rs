//! Offline checks for DSN declarations. Reports are always incomplete.
mod check;
mod correct;
mod date;
mod eval;
#[cfg(not(target_arch = "wasm32"))]
mod file;
mod input;
mod java;
mod model;
mod norm;
mod outline;
mod report;
mod tree;
mod values;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use correct::{Action, Change, Correction, Edit};
#[cfg(not(target_arch = "wasm32"))]
pub use file::{replace, replace_if_unchanged};
pub use input::decode;
pub use norm::{Child, Description, Edition, Nature, Norm, RuleText, Usage};
pub use outline::{Line, Section};
pub use report::{Diagnostic, Outcome, Report, Severity, UTF8};

/// What each norm says about a field, from the latest.
pub fn describe(field: &str) -> Vec<Description> {
    let editions = Edition::ALL.into_iter().rev();
    editions.filter_map(|edition| Norm::get(edition).describe(field)).collect()
}
