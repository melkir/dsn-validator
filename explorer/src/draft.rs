//! Copies of the changes that are not saved, to find them again after the window closes or the
//! program stops. There is one for each file, which only the user can read, and it is removed as
//! soon as nothing needs it.
use crate::later::Later;
use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    process,
    sync::Arc,
};

type Bytes = Arc<Vec<u8>>;

/// The end of the names of the copies, and of those being written.
const COPY: &str = "draft";
const NEW: &str = "new";

/// The folder of the copies. Only one window at a time has it.
pub struct Drafts {
    folder: PathBuf,
    /// The system gives it back when the program ends, in any way.
    _lock: File,
}

impl Drafts {
    /// Where the system keeps what programs need, for this user.
    pub fn folder() -> Option<PathBuf> {
        let base = if cfg!(target_os = "macos") {
            env::home_dir()?.join("Library/Application Support")
        } else if cfg!(windows) {
            env::var_os("LOCALAPPDATA")?.into()
        } else {
            let state = env::var_os("XDG_STATE_HOME").map(PathBuf::from);
            state.or_else(|| Some(env::home_dir()?.join(".local/state")))?
        };
        Some(base.join("dsn-explorer"))
    }

    /// Nothing if another window has the folder, or if it cannot be written.
    pub fn claim(folder: PathBuf) -> Option<Self> {
        if !folder.exists() {
            private_folder(&folder).ok()?;
            exclude(&folder);
        }
        let lock = private(OpenOptions::new().write(true).create(true).truncate(false))
            .open(folder.join("lock"));
        let lock = lock.ok()?;
        lock.try_lock().ok()?;
        let drafts = Self { folder, _lock: lock };
        // The program stopped while it wrote these.
        for file in drafts.files(NEW) {
            fs::remove_file(file).ok()?;
        }
        Some(drafts)
    }

    fn files(&self, end: &str) -> Vec<PathBuf> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let files = entries.map(|entry| entry.path());
        files.filter(|file| file.extension().is_some_and(|other| other == end)).collect()
    }

    /// The copy of a file, whether it is there or not.
    pub fn file(&self, path: &Path) -> PathBuf {
        self.folder.join(format!("{:016x}", hash(path))).with_extension(COPY)
    }

    /// The files that have a copy.
    pub fn paths(&self) -> Vec<PathBuf> {
        let copies = self.files(COPY).into_iter().filter_map(|file| Copy::read(&file));
        copies.map(|copy| copy.path).collect()
    }
}

/// What a copy holds.
pub struct Copy {
    path: PathBuf,
    /// Which version of the file was changed. Nothing if it is no longer the one there.
    base: Option<u64>,
    pub bytes: Bytes,
}

impl Copy {
    fn read(file: &Path) -> Option<Self> {
        let content = fs::read(file).ok()?;
        let mut parts = content.splitn(3, |byte| *byte == 0);
        let path = PathBuf::from(str::from_utf8(parts.next()?).ok()?);
        let base = u64::from_str_radix(str::from_utf8(parts.next()?).ok()?, 16).ok();
        Some(Self { path, base, bytes: Arc::new(parts.next()?.to_vec()) })
    }

    /// Whether it changes this version of the file.
    pub fn follows(&self, file: &[u8]) -> bool {
        self.base == Some(hash(file))
    }

    /// Write it at once, so that a failure leaves the old one.
    fn write(&self, file: &Path) -> io::Result<()> {
        let path = self.path.to_str().ok_or(ErrorKind::InvalidFilename)?;
        let base = self.base.map_or(String::new(), |base| format!("{base:x}"));
        let new = file.with_extension(NEW);
        let mut output =
            private(OpenOptions::new().write(true).create(true).truncate(true)).open(&new)?;
        write!(output, "{path}\0{base}\0")?;
        output.write_all(&self.bytes)?;
        output.sync_all()?;
        fs::rename(new, file)
    }
}

/// What is being written.
type Writing = (Bytes, Later<()>);

/// The copy of an open file.
pub struct Draft {
    file: PathBuf,
    /// What it holds.
    kept: Option<Bytes>,
    writing: Option<Writing>,
    /// What could not be written.
    refused: Option<Bytes>,
}

impl Draft {
    /// The copy, with what it already holds if it is there.
    pub fn open(file: PathBuf, path: &Path) -> (Self, Option<Copy>) {
        let copy = Copy::read(&file).filter(|copy| copy.path == path);
        let kept = copy.as_ref().map(|copy| copy.bytes.clone());
        (Self { file, kept, writing: None, refused: None }, copy)
    }

    pub fn keeps(&self, bytes: &Bytes) -> bool {
        self.kept.as_ref() == Some(bytes)
    }

    pub fn busy(&self) -> bool {
        self.writing.is_some()
    }

    /// Go on until the copy holds what is wanted, or is removed if that is nothing. `base` is
    /// the version of the file that was changed.
    pub fn update(
        &mut self,
        path: &Path,
        base: Option<&Bytes>,
        wanted: Option<&Bytes>,
    ) -> Result<(), String> {
        if let Some((bytes, result)) = self.writing.take() {
            match result.poll() {
                None => self.writing = Some((bytes, result)),
                Some(Ok(())) => self.kept = Some(bytes),
                Some(Err(error)) => {
                    self.refused = Some(bytes);
                    return Err(format!("les modifications n'ont pas de copie : {error}"));
                }
            }
        }
        let Some(bytes) = wanted else { return self.remove() };
        if !self.busy() && !self.keeps(bytes) && self.refused.as_ref() != Some(bytes) {
            let (path, base, bytes) = (path.to_path_buf(), base.cloned(), bytes.clone());
            let (file, copied) = (self.file.clone(), bytes.clone());
            let write = move || {
                let base = base.map(|base| hash(base.as_slice()));
                Copy { path, base, bytes: copied }.write(&file).map_err(|error| error.to_string())
            };
            self.writing = Some((bytes, Later::new(write)));
        }
        Ok(())
    }

    /// Remove the copy, once it is no longer being written.
    fn remove(&mut self) -> Result<(), String> {
        if self.busy() || self.kept.take().is_none() {
            return Ok(());
        }
        match fs::remove_file(&self.file) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(format!("{} n'a pas pu être supprimé : {error}", self.file.display()))
            }
            Ok(()) | Err(_) => Ok(()),
        }
    }

    /// Remove the copy now.
    pub fn forget(&mut self) -> Result<(), String> {
        if let Some((bytes, result)) = self.writing.take()
            && result.wait().is_ok()
        {
            self.kept = Some(bytes);
        }
        self.remove()
    }
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Only the user can read what these make. On Windows, the folder already is only for them.
#[cfg(unix)]
fn private(options: &mut OpenOptions) -> &OpenOptions {
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600)
}

#[cfg(not(unix))]
fn private(options: &mut OpenOptions) -> &OpenOptions {
    options
}

fn private_folder(folder: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(folder)
}

/// Leave the folder out of the backups of macOS, which would keep what was removed. The copies
/// still serve if this fails. `tmutil addexclusion` does the same, but takes seconds.
fn exclude(folder: &Path) {
    const MARK: [&str; 3] =
        ["-w", "com.apple.metadata:com_apple_backup_excludeItem", "com.apple.backupd"];
    if cfg!(target_os = "macos") {
        drop(process::Command::new("/usr/bin/xattr").args(MARK).arg(folder).output());
    }
}
