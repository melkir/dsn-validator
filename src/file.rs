//! Writing a declaration, on systems that have files.
use anyhow::{Context, Result};
use std::{fs::File, io::Write, path::Path};
use tempfile::NamedTempFile;

/// Replace a file at once, so that a failure leaves the old one intact.
pub fn replace(file: &Path, content: &[u8]) -> Result<()> {
    // Follow a link, and refuse a file that is protected.
    let file = file.canonicalize()?;
    let permissions = File::options().write(true).open(&file)?.metadata()?.permissions();
    let mut new = NamedTempFile::new_in(file.parent().context("un fichier est attendu")?)?;
    new.write_all(content)?;
    new.as_file().set_permissions(permissions)?;
    new.as_file().sync_all()?;
    new.persist(&file)?;
    Ok(())
}
