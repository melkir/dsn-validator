//! An open declaration: what is selected, and the changes. Nothing here draws. The changes stay
//! out of the file until it is saved.
use crate::{
    document::{Addition, Document, Kind, Record, Row, Scope},
    draft::Draft,
    later::Later,
};
use dsn_validator::{Action, Edit, replace};
use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, File},
    io::ErrorKind,
    mem,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

/// How many bytes of older declarations are kept to be undone.
const MEMORY: usize = 1 << 28;
/// A file is read again once nothing was written to it for this long, as it may not be written
/// at once.
const SETTLED: Duration = Duration::from_millis(500);

/// What to tell of a file whose changes were not saved.
const REPLACED: &str = "a été modifié par un autre programme. Annulez pour revenir à vos \
                        modifications non enregistrées.";
const MISSING: &str = "est introuvable. Vos modifications non enregistrées sont là.";

/// A declaration to come back to, and what was selected in it.
type Moment = (Arc<Vec<u8>>, Row);

/// What is done to the declaration, one after the other.
#[derive(Clone, Debug)]
enum Step {
    Edit(Vec<Edit>, Then),
    /// Make every correction that needs no choice.
    Fix,
    Undo,
    Redo,
    /// Take the file as another program wrote it.
    Reload(Arc<Vec<u8>>),
    Save,
    /// Write another file, with where its copy would be.
    SaveAs(PathBuf, Option<PathBuf>),
}

/// What to select after an edit.
#[derive(Clone, Copy, Debug)]
enum Then {
    /// Every line keeps its place.
    Stay,
    /// Type in the first line that was added.
    Type(usize),
    /// The row that replaces those removed from this line.
    Next(usize),
}

impl Step {
    /// Whether what is on a line may be on another one after it.
    fn moves(&self) -> bool {
        matches!(
            self,
            Self::Edit(_, Then::Type(_) | Then::Next(_))
                | Self::Undo
                | Self::Redo
                | Self::Reload(_)
        )
    }

    /// Whether it changes what the user wrote.
    fn changes(&self) -> bool {
        matches!(self, Self::Edit(..) | Self::Fix | Self::Undo | Self::Redo)
    }
}

/// A step, and what was selected when it was asked for.
struct Task {
    step: Step,
    at: Row,
}

/// A step being done.
type Work = (Task, Later<Document>);

/// What another thread needs to make the next declaration.
enum Input {
    Edits(Vec<Edit>),
    Bytes(Arc<Vec<u8>>),
}

fn edit(line: usize, action: Action) -> Edit {
    Edit { line, field: None, action }
}

/// The box that the keyboard must reach in the next frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Seek {
    Search,
    Addition,
}

/// Whether the tables scroll to what is selected. They may already be drawn when it changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reveal {
    No,
    Now,
    Next,
}

/// Whether an item hides what it holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fold {
    Open,
    Closed,
}

/// A file in its own tab.
pub struct Editor {
    pub path: PathBuf,
    /// When it was last written.
    written: Option<SystemTime>,
    pub document: Arc<Document>,
    /// The file as it was read or last saved.
    saved: Arc<Vec<u8>>,
    /// The changes that another program's version of the file replaced, until something else is
    /// done.
    replaced: Option<Arc<Vec<u8>>>,
    /// The copy of what is not saved, if this window has them.
    draft: Option<Draft>,
    pub past: Vec<Moment>,
    pub future: Vec<Moment>,
    /// The step whose result another thread checks, as a large file takes seconds.
    work: Option<Work>,
    /// The steps after it, from the first.
    waiting: VecDeque<Task>,
    /// The selected row, from which all that is shown follows.
    pub at: Row,
    /// The text being typed in place of its value, or of all of the line if it is unreadable.
    pub typing: Option<String>,
    /// The last anomaly chosen, among those selected.
    pub anomaly: Option<usize>,
    pub anomalies: BTreeSet<usize>,
    pub reveal: Reveal,
    pub query: String,
    pub scope: Scope,
    /// The items that hide what they hold, except from a search.
    pub closed: BTreeSet<usize>,
    pub seek: Option<Seek>,
    /// What to tell the user once.
    pub notice: Option<String>,
}

impl Editor {
    /// Read a file, with the changes of its copy if there is one.
    pub fn open(path: PathBuf, year: i32, draft: Option<PathBuf>) -> Result<Self, String> {
        let (draft, copy) = draft.map(|draft| Draft::open(draft, &path)).unzip();
        let file = fs::read(&path);
        let copy = copy.flatten().filter(|copy| file.as_ref().ok() != Some(&*copy.bytes));
        // What is shown, what undoing gives back, and what to tell of the file.
        let (saved, shown, before, notice) = match (file, copy) {
            (Ok(file), None) => (Arc::new(file), None, None, None),
            (Ok(file), Some(copy)) if copy.follows(&file) => {
                let saved = Arc::new(file);
                (saved.clone(), Some(copy.bytes), Some(saved), None)
            }
            (Ok(file), Some(copy)) => (Arc::new(file), None, Some(copy.bytes), Some(REPLACED)),
            (Err(_), Some(copy)) => (Arc::default(), Some(copy.bytes), None, Some(MISSING)),
            (Err(error), None) => return Err(error.to_string()),
        };
        let replaced = before.clone().filter(|_| shown.is_none());
        let document = Document::new(shown.unwrap_or_else(|| saved.clone()), year);
        let at = Row::Field(document.unreadable().unwrap_or(1));
        let mut editor = Self {
            path,
            written: None,
            saved,
            replaced,
            draft,
            document: Arc::new(document),
            past: before.map(|bytes| (bytes, at)).into_iter().collect(),
            future: Vec::new(),
            work: None,
            waiting: VecDeque::new(),
            at,
            typing: None,
            anomaly: None,
            anomalies: BTreeSet::new(),
            reveal: Reveal::Next,
            query: String::new(),
            scope: Scope::All,
            closed: BTreeSet::new(),
            seek: None,
            notice: None,
        };
        editor.select(at);
        editor.notice = notice.map(|notice| format!("{} {notice}", editor.name()));
        Ok(editor)
    }

    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or(self.path.as_os_str()).to_string_lossy().into_owned()
    }

    /// Whether the list shows only what is searched.
    pub fn filtered(&self) -> bool {
        self.scope != Scope::All || !self.query.trim().is_empty()
    }

    pub fn item(&self) -> Option<usize> {
        self.document.item_of(self.at)
    }

    /// Select a row, wherever it is, with its anomalies.
    pub fn select(&mut self, row: Row) {
        self.go(row);
        self.mark();
    }

    /// Choose the anomalies of the selected row.
    fn mark(&mut self) {
        self.anomalies = self.document.anomalies(self.at).map(|(at, _)| at).collect();
        self.anomaly = self.anomalies.first().copied();
    }

    /// Select the block of the selected row, as fields and blocks are added from there.
    pub fn ascend(&mut self) {
        if let Some(block) = self.document.block_of(self.at) {
            self.select(Row::Block(block));
        }
    }

    pub fn select_item(&mut self, item: usize) {
        if let Some(item) = self.document.items.get(item) {
            self.select(Row::Field(item.line));
        }
    }

    /// Show the row of an anomaly, which stays the only one chosen.
    pub fn follow(&mut self, anomaly: usize) {
        let d = self.document.report.diagnostics.get(anomaly);
        if let Some(row) = d.and_then(|d| self.document.place(d)) {
            self.go(row);
        }
    }

    fn go(&mut self, row: Row) {
        self.commit();
        self.at = self.nearest(row);
        self.reveal = Reveal::Next;
        let parent = self.parent();
        self.closed.retain(|closed| Some(*closed) != parent);
    }

    /// A row that is there.
    fn nearest(&self, row: Row) -> Row {
        match row {
            Row::Field(line) => Row::Field(line.clamp(1, self.document.lines().max(1))),
            Row::Block(at) if self.document.section(at).is_some() => row,
            Row::Block(_) => Row::Field(1),
        }
    }

    /// Whether an establishment hides its employees. Nothing if it cannot.
    pub fn fold(&self, item: usize) -> Option<Fold> {
        let items = &self.document.items;
        let holds = items.get(item + 1).is_some_and(|next| next.parent == Some(item));
        let folds = holds && items.get(item)?.kind == Kind::Establishment && !self.filtered();
        let fold = if self.closed.contains(&item) { Fold::Closed } else { Fold::Open };
        folds.then_some(fold)
    }

    /// Open or close an item. The selection stays in view.
    pub fn toggle(&mut self, item: usize) {
        match self.fold(item) {
            None => {}
            Some(Fold::Closed) => drop(self.closed.remove(&item)),
            Some(Fold::Open) => {
                if self.parent() == Some(item) {
                    self.select_item(item);
                }
                self.closed.insert(item);
            }
        }
    }

    /// The item that holds the selected one.
    fn parent(&self) -> Option<usize> {
        self.document.items.get(self.item()?)?.parent
    }

    /// Start to type in a line, unless it may be about to move.
    pub fn type_in(&mut self, line: usize) {
        self.select(Row::Field(line));
        self.typing = (!self.moving()).then(|| self.text());
    }

    /// What can be typed again in the selected line.
    fn text(&self) -> String {
        match self.at {
            Row::Block(_) => String::new(),
            Row::Field(line) => match (self.coming(line), self.document.record(line)) {
                (Some(text), _) => text.into(),
                (None, Record::Field(line)) => line.value,
                (None, Record::Unreadable(text)) => text,
            },
        }
    }

    /// What a line will hold once the steps are done, if they change it.
    pub fn coming(&self, line: usize) -> Option<&str> {
        self.tasks().rev().find_map(|task| {
            let Step::Edit(edits, Then::Stay) = &task.step else { return None };
            match &edits.iter().find(|edit| edit.line == line)?.action {
                Action::Replace { value: text } | Action::Rewrite { text } => Some(&**text),
                Action::Insert { .. }
                | Action::Append { .. }
                | Action::Delete
                | Action::Move { .. } => None,
            }
        })
    }

    /// Whether what is typed is something else.
    fn typed(&self) -> bool {
        self.typing.as_ref().is_some_and(|text| *text != self.text())
    }

    /// Stop typing, and keep what was typed.
    pub fn commit(&mut self) {
        let typed = self.typed();
        if let (Some(text), true, Row::Field(line)) = (self.typing.take(), typed, self.at) {
            self.set([(line, text)]);
        }
    }

    /// Give lines another value, or another text if they are unreadable, in one step.
    pub fn set(&mut self, values: impl IntoIterator<Item = (usize, String)>) {
        let edits = values.into_iter().map(|(line, text)| {
            let action = match self.document.record(line) {
                Record::Field(_) => Action::Replace { value: text },
                Record::Unreadable(_) => Action::Rewrite { text },
            };
            edit(line, action)
        });
        self.ask(Step::Edit(edits.collect(), Then::Stay));
    }

    /// Make every correction that needs no choice.
    pub fn fix(&mut self) {
        self.ask(Step::Fix);
    }

    /// Add a field or a block, to type its first value.
    pub fn add(&mut self, addition: Addition) {
        self.ask(Step::Edit(addition.edits, Then::Type(addition.line)));
    }

    /// The lines of the selected row, with those of all that it holds if it is a block.
    pub fn lines(&self) -> Option<RangeInclusive<usize>> {
        match self.at {
            Row::Field(line) => (line <= self.document.lines()).then_some(line..=line),
            Row::Block(at) => self.document.whole(at),
        }
    }

    /// Remove the selected row.
    pub fn delete(&mut self) {
        self.typing = None;
        if let Some(lines) = self.lines() {
            let edits = lines.clone().map(|line| edit(line, Action::Delete)).collect();
            self.ask(Step::Edit(edits, Then::Next(*lines.start())));
        }
    }

    pub fn undo(&mut self) {
        self.ask(Step::Undo);
    }

    pub fn redo(&mut self) {
        self.ask(Step::Redo);
    }

    /// Write the changes to the file.
    pub fn save(&mut self) {
        self.ask(Step::Save);
    }

    /// Write the declaration to another file, which this is then about. The one before stays as
    /// it was last saved.
    pub fn save_as(&mut self, path: PathBuf, draft: Option<PathBuf>) {
        self.ask(Step::SaveAs(path, draft));
    }

    /// Do a step after the others. An edit is not possible while the lines may be about to move,
    /// as it would be made to another one.
    fn ask(&mut self, step: Step) {
        self.commit();
        let edits = matches!(step, Step::Edit(..) | Step::Fix);
        if !(edits && self.moving()) {
            self.waiting.push_back(Task { step, at: self.at });
        }
    }

    /// The steps that are not done yet, from the first.
    fn tasks(&self) -> impl DoubleEndedIterator<Item = &Task> {
        self.work.iter().map(|(task, _)| task).chain(&self.waiting)
    }

    /// Whether steps are not done yet, or not in the copy.
    pub fn busy(&self) -> bool {
        self.tasks().next().is_some() || self.draft.as_ref().is_some_and(Draft::busy)
    }

    /// Whether all the changes are in the copy.
    pub fn kept(&self) -> bool {
        let kept = self.draft.as_ref().is_some_and(|draft| draft.keeps(&self.document.bytes));
        kept && !self.typed() && self.tasks().next().is_none()
    }

    /// Remove the copy, as the user wants none of it.
    pub fn forget(&mut self) -> Result<(), String> {
        self.draft.as_mut().map_or(Ok(()), Draft::forget)
    }

    /// Copy what is not saved, or remove the copy.
    fn copy(&mut self) {
        let Some(draft) = &mut self.draft else { return };
        let done = if self.document.bytes == self.saved {
            draft.update(&self.path, None, self.replaced.as_ref())
        } else {
            draft.update(&self.path, Some(&self.saved), Some(&self.document.bytes))
        };
        if let Err(error) = done {
            self.notice = Some(format!("{} : {error}", self.name()));
        }
    }

    /// Whether the user has been waiting for a step.
    pub fn slow(&self) -> bool {
        self.work.as_ref().is_some_and(|(_, result)| result.slow())
    }

    /// Whether the lines may be about to move.
    pub fn moving(&self) -> bool {
        self.tasks().any(|task| task.step.moves())
    }

    /// Whether something is not in the file.
    pub fn unsaved(&self) -> bool {
        self.document.bytes != self.saved
            || self.typed()
            || self.tasks().any(|task| task.step.changes())
    }

    /// Start a frame: follow the file, and go on with the steps. The declaration changes only
    /// here, so all of a frame shows the same one.
    pub fn advance(&mut self) {
        self.reveal = if self.reveal == Reveal::Next { Reveal::Now } else { Reveal::No };
        self.watch();
        self.proceed();
        self.copy();
    }

    fn proceed(&mut self) {
        loop {
            if let Some((task, result)) = self.work.take() {
                match result.poll() {
                    None => return self.work = Some((task, result)),
                    Some(Ok(document)) => self.finish(&task, document),
                    Some(Err(refusal)) => self.notice = Some(refusal),
                }
            }
            let Some(task) = self.waiting.pop_front() else { return };
            if let Some(input) = self.input(&task.step) {
                let document = self.document.clone();
                let result = Later::new(move || match input {
                    Input::Edits(edits) => document.edit(&edits),
                    Input::Bytes(bytes) => Ok(document.with(bytes)),
                });
                self.work = Some((task, result));
            }
        }
    }

    /// What makes the next declaration, if the step needs one.
    fn input(&mut self, step: &Step) -> Option<Input> {
        Some(match step {
            Step::Edit(edits, _) => Input::Edits(edits.clone()),
            Step::Fix => {
                let fixes = self.document.fixes.iter();
                let action = |value: &String| Action::Replace { value: value.clone() };
                Input::Edits(fixes.map(|(line, fix)| edit(*line, action(&fix.value))).collect())
            }
            Step::Undo => Input::Bytes(self.past.last()?.0.clone()),
            Step::Redo => Input::Bytes(self.future.last()?.0.clone()),
            Step::Reload(bytes) => Input::Bytes(bytes.clone()),
            Step::Save => {
                self.write();
                return None;
            }
            Step::SaveAs(path, draft) => {
                self.write_as(path, draft.as_ref());
                return None;
            }
        })
    }

    /// Show the declaration that a step made.
    fn finish(&mut self, task: &Task, document: Document) {
        let before = mem::replace(&mut self.document, Arc::new(document));
        let moment = (before.bytes.clone(), task.at);
        let changes = (before.bytes != self.saved).then(|| before.bytes.clone());
        let replaced = self.replaced.take();
        // Once a line is repaired, the next one is to be.
        let unreadable = self.document.unreadable().map(Row::Field);
        let repair = unreadable.filter(|_| unreadable != before.unreadable().map(Row::Field));
        match &task.step {
            Step::Undo => {
                self.future.push(moment);
                let undone = self.past.pop();
                self.select(undone.map_or(self.at, |(_, at)| at));
            }
            Step::Redo => {
                self.past.push(moment);
                let undone = self.future.pop();
                self.select(undone.map_or(self.at, |(_, at)| at));
            }
            Step::Reload(bytes) => {
                self.keep(moment);
                self.saved = bytes.clone();
                self.replaced = changes.or(replaced).filter(|changes| changes != bytes);
                self.select(self.at);
                self.notice = Some(format!(
                    "{} a été modifié par un autre programme, et rechargé. Annulez pour revenir \
                     à votre version.",
                    self.name()
                ));
            }
            Step::Edit(_, then) => {
                self.keep(moment);
                match (then, repair.filter(|_| self.typing.is_none())) {
                    (Then::Type(line), _) => self.type_in(*line),
                    (_, Some(row)) => self.select(row),
                    (Then::Next(line), None) => self.select(self.after(*line, &before)),
                    (Then::Stay, None) => self.stay(),
                }
            }
            Step::Fix | Step::Save | Step::SaveAs(..) => {
                self.keep(moment);
                self.stay();
            }
        }
    }

    /// Keep the selection, as the user may be elsewhere by now.
    fn stay(&mut self) {
        self.at = self.nearest(self.at);
        self.mark();
    }

    /// The row to select once those from a line were removed: the next one, or the one before if
    /// the next is of another item.
    fn after(&self, line: usize, before: &Document) -> Row {
        let row = Row::Field(line);
        let same =
            line <= self.document.lines() && self.document.item_of(row) == before.item_of(row);
        let stays = same || self.document.unreadable().is_some();
        if stays { row } else { Row::Field(line.saturating_sub(1)) }
    }

    /// Keep a declaration to come back to, if it is another one.
    fn keep(&mut self, moment: Moment) {
        if self.document.bytes != moment.0 {
            let kept = MEMORY / self.document.bytes.len().max(1);
            self.past.drain(..self.past.len().saturating_sub(kept));
            self.past.push(moment);
            self.future.clear();
        }
    }

    /// Take the file as another program wrote it, if it did. Undoing gives back what was here.
    fn watch(&mut self) {
        let written = fs::metadata(&self.path).and_then(|about| about.modified()).ok();
        // The time may be of another computer, and later than here.
        let fresh = |time: SystemTime| time.elapsed().is_ok_and(|age| age < SETTLED);
        if written == self.written || written.is_some_and(fresh) {
            return;
        }
        self.written = written;
        // It is not there while a program replaces it.
        let Ok(bytes) = fs::read(&self.path) else { return };
        if bytes != *self.saved {
            self.ask(Step::Reload(bytes.into()));
        }
    }

    /// Write the file, unless another program has just written it. There is still something to
    /// save if it could not be done.
    fn write(&mut self) {
        let written = match fs::read(&self.path) {
            Ok(bytes) if bytes == *self.saved => {
                replace(&self.path, &self.document.bytes).map_err(|error| error.to_string())
            }
            Ok(_) => Err("un autre programme a modifié le fichier".into()),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Err("le fichier est introuvable. Utilisez « Enregistrer sous… ».".into())
            }
            Err(error) => Err(error.to_string()),
        };
        match written {
            Ok(()) => self.saved = self.document.bytes.clone(),
            Err(e) => self.notice = Some(format!("{} n'est pas enregistré : {e}", self.name())),
        }
    }

    fn write_as(&mut self, path: &Path, draft: Option<&PathBuf>) {
        if let Err(error) = create(path, &self.document.bytes) {
            self.notice = Some(format!("{} n'est pas enregistré : {error}", path.display()));
            return;
        }
        self.notice = self.forget().err();
        self.draft = draft.map(|draft| Draft::open(draft.clone(), path).0);
        (self.path, self.saved) = (path.into(), self.document.bytes.clone());
        (self.written, self.replaced) = (None, None);
        // What is drawn for another file starts at the top.
        self.reveal = Reveal::Next;
    }
}

/// Write a file that may not be there yet. The user agreed to replace it if it is.
fn create(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let new = match File::create_new(path) {
        Ok(_) => true,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
        Err(error) => return Err(error.to_string()),
    };
    replace(path, bytes).map_err(|error| {
        // Leave nothing empty behind.
        let removed = if new { fs::remove_file(path) } else { Ok(()) };
        removed.map_or_else(|other| format!("{error}, {other}"), |()| error.to_string())
    })
}
