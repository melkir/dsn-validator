//! The window: its tabs, and the commands.
use crate::{
    card::card,
    draft::Drafts,
    editor::{Editor, Reveal, Seek},
    later::Later,
    menu::{Bar, Command},
    title_bar::{self, Buttons},
    view::{self, WIDE},
};
use cpui::{Action as _, App, Date, FileDialog, IconName, Scrollbar, Theme, Ui};
use std::{
    mem::take,
    path::{PathBuf, absolute},
    time::Duration,
};

/// The space around the panes, as wide as the handles between them.
const GAP: f32 = 5.0;
/// The height of the row of tabs, where the buttons of macOS do not set it.
const BAR: f32 = 42.0;
/// The height of a tab.
const TAB: f32 = 28.0;
/// The size of the icons that show or hide a pane.
const TOGGLE: f32 = 15.0;
/// The room for the button that closes a tab, kept when it is not shown.
const CLOSE: f32 = 24.0;
/// How often to look at what other programs write.
const PACE: Duration = Duration::from_millis(500);
/// The keys of the file dialogs, and of the question about what is not saved.
const OPEN: &str = "open";
const SAVE: &str = "save";
const UNSAVED: &str = "unsaved";

/// What to close.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    /// The tab of a file.
    Tab(PathBuf),
    Window,
}

impl Target {
    /// Whether closing it would lose changes of a tab. Those that have a copy come back with the
    /// window.
    fn loses(&self, tab: &Editor) -> bool {
        match self {
            Self::Tab(path) => tab.path == *path && tab.unsaved(),
            Self::Window => tab.unsaved() && !tab.kept(),
        }
    }
}

/// How far closing is, when there are changes that are not saved.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Closing {
    /// The user has to decide about them.
    Asked(Target),
    /// The window closes once they have a copy.
    Keeping,
    /// It closes once they are saved, and stays open if they cannot be.
    Saving(Target),
}

#[derive(Clone, Copy)]
enum Answer {
    Cancel,
    Discard,
    Save,
}

/// A file that another thread reads and checks.
type Opening = (PathBuf, Later<Editor>);

pub struct Explorer {
    /// The copies of what is not saved, if this window has them.
    drafts: Option<Drafts>,
    /// The files to open in the next frame.
    next: Vec<PathBuf>,
    /// The files that have no tab yet.
    opening: Vec<Opening>,
    pub tabs: Vec<Editor>,
    /// The position of the tab shown.
    pub active: usize,
    pub closing: Option<Closing>,
    /// Where the buttons of macOS are, if they are there.
    buttons: Option<Buttons>,
    /// The menu bar of the system, once the window is there.
    menu: Option<Bar>,
    list: bool,
    /// Whether the card with the norm is shown. Until this is chosen, it is in a wide window.
    norm: Option<bool>,
    list_width: f32,
    anomalies_height: f32,
}

impl Explorer {
    /// Open files, after those that were not saved the last time.
    pub fn new(files: Vec<PathBuf>, drafts: Option<Drafts>) -> Self {
        let mut next = drafts.as_ref().map_or(Vec::new(), Drafts::paths);
        next.extend(files);
        Self {
            drafts,
            next,
            opening: Vec::new(),
            tabs: Vec::new(),
            active: 0,
            closing: None,
            buttons: None,
            menu: None,
            list: true,
            norm: None,
            list_width: 300.0,
            anomalies_height: 190.0,
        }
    }

    fn open(&mut self, path: PathBuf) {
        // The next window may start from another folder.
        let path = absolute(&path).unwrap_or(path);
        if let Some(at) = self.tabs.iter().position(|tab| tab.path == path) {
            self.active = at;
        } else if self.opening.iter().all(|(other, _)| *other != path) {
            let (file, year) = (path.clone(), Date::today().year());
            let draft = self.drafts.as_ref().map(|drafts| drafts.file(&path));
            self.opening.push((path, Later::new(move || Editor::open(file, year, draft))));
        }
    }

    /// Give a tab to the files that are ready.
    fn receive(&mut self, ui: &mut Ui<'_>) {
        for (path, editor) in take(&mut self.opening) {
            match editor.poll() {
                None => self.opening.push((path, editor)),
                Some(Ok(tab)) => {
                    self.active = self.tabs.len();
                    self.tabs.push(tab);
                }
                Some(Err(error)) => {
                    ui.toast(format_args!("{} : {error}", path.display())).danger();
                }
            }
        }
    }

    /// Write a tab to another file, which it is then about.
    pub fn save_as(&mut self, at: usize, path: PathBuf) {
        let mut others = self.tabs.iter().enumerate().filter(|(other, _)| *other != at);
        let taken = others.any(|(_, tab)| tab.path == path)
            || self.opening.iter().any(|(other, _)| *other == path);
        let draft = self.drafts.as_ref().map(|drafts| drafts.file(&path));
        let Some(tab) = self.tabs.get_mut(at) else { return };
        if taken {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            tab.notice =
                Some(format!("{name} est ouvert dans un autre onglet. Fermez-le d'abord."));
        } else {
            tab.save_as(path, draft);
        }
    }

    /// Close a tab, or ask first if it has changes that are not saved.
    fn leave(&mut self, ui: &mut Ui<'_>, at: usize) {
        let Some(tab) = self.tabs.get(at) else { return };
        let target = Target::Tab(tab.path.clone());
        if target.loses(tab) {
            (self.active, self.closing) = (at, Some(Closing::Asked(target)));
        } else {
            self.close(ui, at);
        }
    }

    fn close(&mut self, ui: &mut Ui<'_>, at: usize) {
        if let Err(error) = self.tabs.remove(at).forget() {
            ui.toast(error).danger();
        }
        // The tab after it takes its place, or the one before the last.
        if at < self.active || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }

    /// Ask once what to do with all the changes that closing would lose, then close. Nothing is
    /// closed before the answer, or if one of the files cannot be saved.
    fn settle(&mut self, ui: &mut Ui<'_>) {
        let target = match self.closing.take() {
            None => return,
            Some(Closing::Keeping) if self.tabs.iter().any(Editor::busy) => {
                self.closing = Some(Closing::Keeping);
                return;
            }
            Some(Closing::Keeping) => {
                if !self.tabs.iter().any(|tab| Target::Window.loses(tab)) {
                    return ui.close_window();
                }
                Target::Window
            }
            Some(Closing::Saving(target)) => {
                if self.tabs.iter().any(Editor::busy) {
                    self.closing = Some(Closing::Saving(target));
                } else if !self.tabs.iter().any(|tab| target.loses(tab)) {
                    self.end(ui, &target);
                }
                return;
            }
            Some(Closing::Asked(target)) => target,
        };
        let names = self.tabs.iter().filter(|tab| target.loses(tab)).map(Editor::name);
        let Some(answer) = question(ui, &names.collect::<Vec<_>>()) else {
            self.closing = Some(Closing::Asked(target));
            return;
        };
        ui.request_repaint();
        match answer {
            Answer::Cancel => {}
            Answer::Discard => {
                // An older copy would come back in their place.
                for tab in self.tabs.iter_mut().filter(|tab| target.loses(tab)) {
                    if let Err(error) = tab.forget() {
                        ui.toast(error).danger();
                        return;
                    }
                }
                self.end(ui, &target);
            }
            Answer::Save => {
                for tab in self.tabs.iter_mut().filter(|tab| target.loses(tab)) {
                    tab.save();
                }
                self.closing = Some(Closing::Saving(target));
            }
        }
    }

    fn end(&mut self, ui: &mut Ui<'_>, target: &Target) {
        match target {
            Target::Window => ui.close_window(),
            Target::Tab(path) => {
                if let Some(at) = self.tabs.iter().position(|tab| tab.path == *path) {
                    self.close(ui, at);
                    ui.request_repaint();
                }
            }
        }
    }

    /// Whether a command would do something now.
    pub fn possible(&self, command: Command) -> bool {
        // The question comes first.
        if self.closing.is_some() {
            return false;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return matches!(command, Command::Open | Command::Close | Command::Quit);
        };
        match command {
            Command::Save => tab.unsaved(),
            Command::Undo => tab.unsaved() || !tab.past.is_empty(),
            Command::Redo => !tab.future.is_empty(),
            Command::Delete => !tab.moving() && tab.lines().is_some(),
            Command::Fix => !tab.moving() && !tab.document.fixes.is_empty(),
            Command::Open
            | Command::Close
            | Command::Quit
            | Command::List
            | Command::Norm
            | Command::Search
            | Command::SaveAs
            | Command::Add => true,
        }
    }

    fn run(&mut self, ui: &mut Ui<'_>, command: Command) {
        let norm = self.norm(ui);
        match (command, self.tabs.get_mut(self.active)) {
            (Command::Open, _) => {
                ui.show_file_dialog(OPEN, declarations(FileDialog::open_files()));
            }
            (Command::Quit, _) | (_, None) => ui.request_close(),
            (Command::Close, _) => self.leave(ui, self.active),
            (Command::List, _) => self.list = !self.list,
            (Command::Norm, _) => self.norm = Some(!norm),
            (Command::Search, Some(tab)) => (tab.seek, self.list) = (Some(Seek::Search), true),
            (Command::Add, Some(tab)) => {
                tab.ascend();
                // What to choose from is in the card.
                (tab.seek, self.norm) = (Some(Seek::Addition), Some(true));
            }
            (Command::Save, Some(tab)) => tab.save(),
            (Command::SaveAs, Some(tab)) => {
                let file = declarations(FileDialog::save_file()).file_name(tab.name());
                let folder = tab.path.parent().filter(|folder| folder.is_dir());
                let file = folder.map_or(file.clone(), |folder| file.directory(folder));
                // Another tab may be shown when it closes.
                ui.show_file_dialog((SAVE, &tab.path), file);
            }
            (Command::Undo, Some(tab)) => tab.undo(),
            (Command::Redo, Some(tab)) => tab.redo(),
            (Command::Delete, Some(tab)) => tab.delete(),
            (Command::Fix, Some(tab)) => tab.fix(),
        }
    }

    /// Do what was asked with a key, a button or the menu bar, and follow the files.
    fn act(&mut self, ui: &mut Ui<'_>) {
        let all = Command::all().iter().copied();
        let possible = all.filter(|command| self.possible(*command)).collect();
        let menu = self.menu.get_or_insert_with(|| Bar::new(ui.waker()));
        for command in menu.sync(possible) {
            ui.trigger(command);
        }
        for command in Command::all() {
            if ui.action(*command) && self.possible(*command) {
                self.run(ui, *command);
            }
        }
        self.next.extend(ui.file_dialog_result(OPEN).unwrap_or_default().iter().cloned());
        self.next.extend(ui.dropped_files().iter().cloned());
        for path in take(&mut self.next) {
            self.open(path);
        }
        self.receive(ui);
        for at in 0..self.tabs.len() {
            let Some(tab) = self.tabs.get(at) else { continue };
            if let Some([path]) = ui.file_dialog_result((SAVE, &tab.path)) {
                self.save_as(at, path.clone());
            }
        }
        for tab in &mut self.tabs {
            tab.advance();
            if let Some(notice) = tab.notice.take() {
                ui.toast(notice);
            }
        }
    }

    /// Whether something is being made for the next frames.
    pub fn busy(&self) -> bool {
        !self.opening.is_empty() || self.tabs.iter().any(Editor::busy)
    }

    fn norm(&self, ui: &Ui<'_>) -> bool {
        self.norm.unwrap_or(ui.window_size().0 >= WIDE)
    }

    /// The row at the top of a pane. The first has room for the buttons of macOS.
    fn top(&mut self, ui: &mut Ui<'_>, first: bool, content: impl FnOnce(&mut Self, &mut Ui<'_>)) {
        let height = self.buttons.map_or(BAR, |b| (2.0 * (b.middle - GAP)).max(TAB));
        let left = self.buttons.filter(|_| first).map_or(8.0, |b| b.right - GAP);
        // Windows has its buttons at the right.
        let right = (ui.title_bar_insets().right - GAP).max(8.0);
        let row = ui.row().w_fill().h(height).pl(left).pr(right).gap(8).drag_window();
        row.children(|ui| content(self, ui));
    }

    fn body(&mut self, ui: &mut Ui<'_>) {
        if self.tabs.is_empty() || !self.list {
            return self.main(ui);
        }
        let mut width = self.list_width;
        let split = ui.resizable(&mut width).min(220).max(480).min_rest(600);
        let split = split.first(|ui| {
            pane(ui, |ui| {
                self.top(ui, true, |_, ui| toggle(ui, Command::List, true));
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    ui.key(tab.path.clone(), |ui| view::items(tab, ui));
                }
            });
        });
        split.second(|ui| self.main(ui));
        self.list_width = width;
    }

    /// The active file, over its anomalies if it has any.
    fn main(&mut self, ui: &mut Ui<'_>) {
        let tab = self.tabs.get(self.active);
        if tab.is_none_or(|tab| tab.document.report.diagnostics.is_empty()) {
            return pane(ui, |ui| self.file(ui));
        }
        let mut height = self.anomalies_height;
        let split = ui.resizable(&mut height).vertical().size_second().min(90).min_rest(200);
        let split = split.first(|ui| pane(ui, |ui| self.file(ui)));
        split.second(|ui| {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                pane(ui, |ui| ui.key(tab.path.clone(), |ui| view::anomalies(tab, ui)));
            }
        });
        self.anomalies_height = height;
    }

    /// The tabs, which take the place of a title bar, then the active one.
    fn file(&mut self, ui: &mut Ui<'_>) {
        let (first, norm) = (self.tabs.is_empty() || !self.list, self.norm(ui));
        self.top(ui, first, |this, ui| {
            if this.tabs.is_empty() {
                return;
            }
            if first {
                toggle(ui, Command::List, false);
            }
            let tabs = ui.scroll().flex_row().w_fill().h_fill().items_center().gap(4);
            tabs.scrollbar(Scrollbar::Never).drag_window().children(|ui| this.tabs(ui));
            toggle(ui, Command::Norm, norm);
        });
        let Some(tab) = self.tabs.get_mut(self.active) else {
            if let Some((path, _)) = self.opening.first() {
                ui.column().fill().center().gap(12).children(|ui| {
                    ui.spinner();
                    ui.text(format_args!("Contrôle de {}…", path.display())).muted();
                });
                return;
            }
            let hint = "Ouvrez des fichiers ou déposez-les ici. Ils restent sur cet ordinateur.";
            ui.empty("Aucune déclaration ouverte").description(hint).children(|ui| {
                ui.button("Ouvrir…").icon(IconName::FolderOpen).action(Command::Open);
            });
            return;
        };
        let content = |ui: &mut Ui<'_>| {
            ui.column().fill().children(|ui| view::fields(tab, ui));
            if norm {
                card(tab, ui);
            }
        };
        ui.row().fill().children(|ui| ui.key(self.active, content));
    }

    fn tabs(&mut self, ui: &mut Ui<'_>) {
        let (before, mut closed) = (self.active, None);
        for (at, tab) in self.tabs.iter().enumerate() {
            match ui.key(&tab.path, |ui| draw(ui, tab, at == before)) {
                Some(Asked::Show) => self.active = at,
                Some(Asked::Close) => closed = Some(at),
                None => {}
            }
        }
        for (path, _) in &self.opening {
            ui.row().h(TAB).px(12).gap(8).items_center().children(|ui| {
                ui.spinner();
                ui.text(path.file_name().unwrap_or_default().to_string_lossy()).muted();
            });
        }
        ui.row().pl(2).children(|ui| {
            let open = ui.button("Ouvrir").icon(IconName::Plus).icon_only().ghost().small();
            open.tooltip("Ouvrir des déclarations").action(Command::Open);
        });
        if let Some(at) = closed {
            self.leave(ui, at);
            ui.request_repaint();
        }
    }
}

impl App for Explorer {
    fn close_requested(&mut self, _: cpui::Window) -> bool {
        let lost = self.tabs.iter().any(|tab| Target::Window.loses(tab));
        // What is being saved or copied closes by itself.
        if lost && !matches!(self.closing, Some(Closing::Saving(_) | Closing::Keeping)) {
            self.tabs.iter_mut().for_each(Editor::commit);
            self.closing = Some(match self.drafts {
                Some(_) => Closing::Keeping,
                None => Closing::Asked(Target::Window),
            });
        }
        !lost
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        let buttons = title_bar::fit();
        if buttons != self.buttons {
            // They may still be moving, as when the window leaves the full screen.
            ui.request_repaint();
        }
        self.buttons = buttons;
        self.act(ui);
        // Tables and handles draw their lines in this color. A handle still shows under the
        // pointer.
        let theme = ui.theme();
        let bare = Theme { border: theme.accent.alpha(0.0), ..theme };
        ui.with_theme(bare, |ui| {
            ui.column().fill().px(GAP).pt(GAP).children(|ui| self.body(ui));
        });
        ui.row().w_fill().h(26).px(12).gap(16).text_sm().muted().children(|ui| {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                view::status(tab, ui);
                // What was just selected is shown in the next frame.
                if tab.reveal == Reveal::Next {
                    ui.request_repaint();
                }
            }
        });
        self.settle(ui);
        if self.busy() {
            ui.request_repaint();
        }
        ui.request_repaint_after(PACE);
    }
}

fn declarations(dialog: FileDialog) -> FileDialog {
    dialog.filter("Déclarations DSN", &["dsn", "txt"])
}

/// Ask what to do with the changes of some files.
fn question(ui: &mut Ui<'_>, names: &[String]) -> Option<Answer> {
    if !ui.is_dialog_open(UNSAVED) {
        ui.open_dialog(UNSAVED);
    }
    let title = match names {
        [name] => format!("Enregistrer les modifications de {name} ?"),
        _ => format!("Enregistrer les modifications de {} fichiers ?", names.len()),
    };
    let answer = ui.dialog(UNSAVED).title(title).children(|ui| {
        if names.len() > 1 {
            ui.text(names.join(", "));
        }
        ui.text("Sinon, elles seront perdues.").muted();
        ui.row().w_fill().gap(8).justify_end().children(|ui| {
            let answers = [
                (ui.button("Annuler").ghost().clicked(), Answer::Cancel),
                (ui.button("Ne pas enregistrer").clicked(), Answer::Discard),
                (ui.button("Enregistrer").primary().clicked(), Answer::Save),
            ];
            answers.into_iter().find(|(clicked, _)| *clicked).map(|(_, answer)| answer)
        })
    });
    let dismissed = ui.dialog_dismissed(UNSAVED).then_some(Answer::Cancel);
    let answer = answer.flatten().or(dismissed);
    if answer.is_some() {
        ui.close_dialog(UNSAVED);
    }
    answer
}

/// A part of the window, told from the others by its background.
fn pane(ui: &mut Ui<'_>, content: impl FnOnce(&mut Ui<'_>)) {
    ui.column().fill().bg_surface().rounded_lg().overflow_hidden().children(content);
}

/// What the user wants of a tab.
#[derive(Clone, Copy)]
enum Asked {
    Show,
    Close,
}

/// A tab, with a dot if it has changes that are not saved. Only the active one and the one under
/// the pointer show how to close them.
fn draw(ui: &mut Ui<'_>, tab: &Editor, active: bool) -> Option<Asked> {
    let (theme, name) = (ui.theme(), tab.name());
    let hovered = ui.local("hovered", || false);
    let (background, color) = match (active, hovered) {
        (true, _) => (theme.surface.mix(theme.accent, 0.16), theme.foreground),
        (false, true) => (theme.muted, theme.foreground),
        (false, false) => (theme.surface, theme.muted_foreground),
    };
    let pill = ui.row().h(TAB).pl(12).pr(2).gap(4).bg(background).rounded_md();
    let ((show, close), response) = pill.children_with_response(|ui| {
        if tab.unsaved() {
            ui.row().w(6).h(6).rounded_full().bg(color).children(|_| {});
        }
        // A link has the keys and the focus of a button, and no background of its own.
        let plain = Theme { accent: color, accent_hover: color, control_height: TAB, ..theme };
        let role = cpui::accesskit::Role::Tab;
        let show = ui.with_theme(plain, |ui| ui.button(&name).link().aria_role(role).clicked());
        let muted = Theme { muted: background.mix(theme.foreground, 0.14), ..theme };
        let close = |ui: &mut Ui<'_>| {
            let close = ui.button(format_args!("Fermer {name}")).icon(IconName::Close).icon_only();
            close.ghost().small().tooltip("Fermer").clicked()
        };
        let room = ui.row().w(CLOSE).h(CLOSE);
        (show, room.children(|ui| (active || hovered) && ui.with_theme(muted, close)))
    });
    ui.tooltip(&response, tab.path.display());
    if response.hovered() != hovered {
        ui.local_mut("hovered", || false, |hovered| *hovered = !*hovered);
        ui.request_repaint();
    }
    if close || response.middle_clicked() {
        return Some(Asked::Close);
    }
    let show = show || response.clicked();
    if show {
        ui.scroll_into_view(&response);
    }
    show.then_some(Asked::Show)
}

/// The button that shows or hides the list or the norm.
fn toggle(ui: &mut Ui<'_>, command: Command, shown: bool) {
    let verb = if shown { "Masquer" } else { "Afficher" };
    let theme = ui.theme();
    let (icon, what, background) = match (command, shown) {
        // Nothing else tells that this icon is for the card.
        (Command::Norm, true) => (IconName::Callout, "la norme", theme.muted),
        (Command::Norm, false) => (IconName::Callout, "la norme", theme.surface),
        (_, true) => (IconName::Sidebar, "la liste", theme.surface),
        (_, false) => (IconName::SidebarCollapsed, "la liste", theme.surface),
    };
    let tip = format!("{verb} {what}");
    // The icon of a button follows the size of its text.
    let large = Theme { font_size: TOGGLE, control_height: TAB, ..theme };
    ui.row().bg(background).rounded_md().children(|ui| {
        ui.with_theme(large, |ui| {
            let button = ui.button(&tip).icon(icon).icon_only().ghost();
            button.tooltip(&tip).action(command);
        });
    });
}
