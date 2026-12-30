//! The rules that run on some declarations, for tools/compare.ts.
use anyhow::Result;
use dsn_validator::Norm;
use std::{collections::BTreeSet, env, fs};

fn main() -> Result<()> {
    let mut rules = BTreeSet::new();
    for file in env::args().skip(1) {
        let input = fs::read(file)?;
        let report = Norm::of(&input).check(&input, 2026);
        rules.extend(report.checked);
        rules.extend(report.skipped);
    }
    for rule in rules {
        println!("{rule}");
    }
    Ok(())
}
