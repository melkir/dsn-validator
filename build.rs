//! Compiles the norms of the official archives that `mise run setup` downloads.
use anyhow::{Context, Result};
use dsn_rules::{Generated, model::Edition};
use std::{env, fs, path::PathBuf};

fn main() -> Result<()> {
    println!("cargo::rerun-if-changed=build.rs");
    let archives = Edition::ALL.iter().map(|edition| {
        let path = format!(".cache/dsn-{}.zip", edition.release());
        println!("cargo::rerun-if-changed={path}");
        fs::read(&path).with_context(|| format!("no {path}: run mise run setup"))
    });
    let archives = archives.collect::<Result<Vec<_>>>()?;
    let output = PathBuf::from(env::var_os("OUT_DIR").context("no OUT_DIR")?);
    let Generated { code, data } = dsn_rules::generate(&archives)?;
    fs::write(output.join("norms.rs"), code)?;
    Ok(fs::write(output.join("norms.bin"), data)?)
}
