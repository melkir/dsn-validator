//! The window as it is used, on copies of the sample.
use crate::{
    app::{Closing, Explorer, Target},
    document::{Document, Kind, Row, Scope, request},
    draft::Drafts,
    editor::{Editor, Fold},
    menu::{Command, keymap},
    view::cut,
};
use cpui::{Action as _, App as _, Key, Shortcut};
use cpui_test::{Harness, Role, Setup};
use dsn_validator::{Action, Diagnostic, Edit, replace};
use std::{
    collections::BTreeSet,
    fs,
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};
use tempfile::TempDir;

const SAMPLE: &str = include_str!("../../tests/sample.dsn");

/// A window with a file of its own.
struct Window {
    harness: Harness<Explorer>,
    path: PathBuf,
    _folder: TempDir,
}

impl Deref for Window {
    type Target = Harness<Explorer>;
    fn deref(&self) -> &Self::Target {
        &self.harness
    }
}

impl DerefMut for Window {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.harness
    }
}

fn open(input: &[u8]) -> Window {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("sample.dsn");
    fs::write(&path, input).unwrap();
    let mut explorer = Explorer::new(Vec::new(), None);
    explorer.tabs.push(Editor::open(path.clone(), 2026, None).unwrap());
    let mut harness = Harness::with(Setup::new().size(1280, 820), explorer);
    harness.ctx.set_keymap(keymap());
    let mut window = Window { harness, path, _folder: folder };
    window.settle();
    window
}

/// Make a file look like it was written a while ago.
fn age(path: &Path) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
}

fn sample() -> Window {
    open(SAMPLE.as_bytes())
}

fn document(input: &str) -> Document {
    Document::new(input.as_bytes().to_vec().into(), 2026)
}

/// The sample with its employee entered twice.
fn twice() -> String {
    let (before, rest) = SAMPLE.split_once("S21.G00.30.001").unwrap();
    let (employee, end) = rest.split_once("S90.G00.90.001").unwrap();
    let employee = format!("S21.G00.30.001{employee}");
    format!("{before}{employee}{employee}S90.G00.90.001{end}")
}

impl Window {
    /// Draw until nothing moves and the other threads are done.
    fn settle(&mut self) {
        while {
            self.harness.frame();
            self.app.busy()
        } {
            thread::sleep(Duration::from_millis(1));
        }
        self.harness.settle();
    }

    fn tab(&mut self) -> &mut Editor {
        let active = self.app.active;
        &mut self.app.tabs[active]
    }

    fn value(&mut self, line: usize) -> String {
        self.tab().document.line(line).unwrap().value
    }

    fn field(&mut self, line: usize) -> String {
        self.tab().document.line(line).unwrap().field
    }

    fn errors(&mut self) -> usize {
        self.tab().document.report.diagnostics.len()
    }

    fn items(&mut self) -> Vec<usize> {
        let tab = self.tab();
        tab.document.search(&tab.query, tab.scope, &tab.closed)
    }

    fn choose(&mut self, line: usize) {
        self.tab().select(Row::Field(line));
        self.settle();
    }

    fn choose_block(&mut self, line: usize) {
        self.choose(line);
        self.tab().ascend();
        self.settle();
    }

    /// The middle of a text on the left, as the card may repeat it.
    fn place(&self, text: &str) -> (f32, f32) {
        let labels = self.all(Role::Label).into_iter().filter(|e| e.name() == Some(text));
        labels.map(|e| e.center()).min_by(|a, b| a.0.total_cmp(&b.0)).expect(text)
    }

    fn click_text(&mut self, text: &str) {
        let at = self.place(text);
        self.click_at(at);
        self.settle();
    }

    fn press(&mut self, role: Role, name: &str) {
        self.click(role, name);
        self.settle();
    }

    fn keys(&mut self, key: char) {
        self.shortcut(Shortcut::command(key));
        self.settle();
    }

    fn hit(&mut self, key: Key) {
        self.key(key);
        self.settle();
    }

    /// Choose from the menu of a text.
    fn pick(&mut self, text: &str, item: &str) {
        let at = self.place(text);
        self.secondary_click_at(at);
        self.settle();
        self.press(Role::MenuItem, item);
    }

    /// Give a line another value, from the table.
    fn retype(&mut self, line: usize, text: &str, end: Key) {
        self.choose(line);
        let value = self.value(line);
        // These clicks do not follow those of before.
        self.advance(Duration::from_secs(1));
        self.double_click(Role::Label, &value);
        self.settle();
        assert_eq!(self.tab().typing, Some(value));
        self.keys('a');
        self.type_text(text);
        self.hit(end);
    }

    fn has(&self, role: Role, name: &str) -> bool {
        self.all(role).iter().any(|e| e.name() == Some(name))
    }
}

#[test]
fn an_item_an_anomaly_and_a_row_lead_to_each_other() {
    let mut window = sample();
    window.click_text("DUPONT JEANNE");
    assert_eq!(window.tab().item(), Some(3));
    assert!(window.has(Role::Label, "S21.G00.30.006") && window.has(Role::Label, "31021990"));
    window.press(Role::Link, "Envoi");
    assert_eq!(window.tab().item(), Some(0));
    window.click_text("S21.G00.30.006/CSL-11");
    assert_eq!((window.tab().item(), window.tab().at), (Some(3), Row::Field(42)));
    assert!(window.has(Role::Heading, "Date de naissance"));
    window.click_text("S21.G00.30.002");
    assert_eq!(window.tab().anomalies, [].into());
    window.click_text("S21.G00.30.006");
    assert_eq!(window.tab().anomalies.len(), 1);
    // A far line comes into view, with its anomalies.
    window.choose(80);
    assert_eq!(window.tab().anomalies.len(), 2);
    let anomaly = window.tab().anomaly.unwrap();
    let code = window.tab().document.report.diagnostics[anomaly].code.clone();
    assert!(window.has(Role::Label, "34,40") && window.has(Role::Label, &code));
}

#[test]
fn a_search_filters_the_list_and_keeps_the_selection() {
    let mut window = sample();
    window.keys('b');
    assert!(!window.has(Role::Label, "DUPONT JEANNE"));
    window.keys('f');
    for (text, shown) in [("dupont", &[3][..]), ("x", &[])] {
        window.type_text(text);
        assert_eq!((window.items(), window.tab().item()), (shown.to_vec(), Some(0)));
    }
}

#[test]
fn an_establishment_closes_and_opens() {
    let mut window = sample();
    window.click_text("DUPONT JEANNE");
    let city = window.tab().document.items[2].label.clone();
    window.press(Role::Button, &format!("Replier {city}"));
    // The selected employee is hidden, so what holds them is selected instead.
    assert_eq!((window.items(), window.tab().item()), (vec![0, 1, 2], Some(2)));
    // A search finds what is hidden, and an anomaly shows it.
    window.tab().query = "dupont".into();
    assert_eq!(window.items(), [3]);
    window.tab().query.clear();
    window.choose(80);
    assert_eq!(window.items(), [0, 1, 2, 3]);
    window.press(Role::Button, &format!("Replier {city}"));
    // The keys go on from the list.
    window.hit(Key::Enter);
    assert_eq!(window.tab().fold(2), Some(Fold::Open));
    window.hit(Key::Up);
    window.hit(Key::Enter);
    assert_eq!((window.tab().item(), window.items().len()), (Some(1), 4));
}

#[test]
fn the_card_hides_and_comes_back() {
    let (mut window, name) = (sample(), "Nom du logiciel utilisé");
    for (width, shown) in [(1280, true), (900, false), (1280, true)] {
        window.resize(width, 820);
        window.settle();
        assert_eq!(window.has(Role::Heading, name), shown, "{width}");
    }
    window.press(Role::Button, "Masquer la norme");
    assert!(!window.has(Role::Heading, name));
    window.resize(900, 820);
    window.settle();
    window.press(Role::Button, "Afficher la norme");
    assert!(window.has(Role::Heading, name));
}

#[test]
fn unreadable_lines_are_repaired_one_after_the_other() {
    let mut lines: Vec<_> = SAMPLE.lines().map(str::to_string).collect();
    (lines[40], lines[59]) = (lines[40].replace(',', ";"), String::new());
    let mut window = open(lines.join("\n").as_bytes());
    assert_eq!((window.tab().at, window.errors()), (Row::Field(41), 1));
    window.press(Role::Button, "Remplacer la ligne");
    assert_eq!((&*window.field(41), window.tab().at), ("S21.G00.30.005", Row::Field(60)));
    // Nothing tells what an empty line meant.
    assert!(!window.has(Role::Button, "Remplacer la ligne"));
    window.press(Role::Button, "Supprimer la ligne");
    assert_eq!((window.tab().document.lines(), window.tab().document.unreadable()), (121, None));
    for line in [60, 41] {
        window.keys('z');
        assert_eq!(window.tab().at, Row::Field(line));
    }
    assert!(!window.tab().unsaved());
    window.pick(&lines[40], "Modifier la ligne");
    window.keys('a');
    window.type_text("S21.G00.30.005,'02'");
    window.hit(Key::Enter);
    assert_eq!(window.value(41), "02");
}

#[test]
fn each_file_has_one_tab() {
    let window = sample();
    let folder = window.path.parent().unwrap().to_path_buf();
    fs::write(folder.join("other.dsn"), "hello").unwrap();
    let files = ["other.dsn", "absent.dsn", "other.dsn"].map(|file| folder.join(file));
    let explorer = Explorer::new(files.to_vec(), None);
    let harness = Harness::with(Setup::new().size(1280, 820), explorer);
    let mut window = Window { harness, ..window };
    window.ctx.set_keymap(keymap());
    window.settle();
    assert_eq!((window.app.tabs.len(), window.app.active), (1, 0));
    assert!(window.has(Role::Label, "malformed-record"));
    let sample = Editor::open(window.path.clone(), 2026, None).unwrap();
    window.app.tabs.push(sample);
    window.settle();
    // The other tab shows its button under the pointer only, and nothing moves.
    let before = window.get(Role::Tab, "sample.dsn").rect();
    assert!(!window.has(Role::Button, "Fermer sample.dsn"));
    window.hover(Role::Tab, "sample.dsn");
    window.settle();
    assert!(window.has(Role::Button, "Fermer sample.dsn"));
    assert_eq!(window.get(Role::Tab, "sample.dsn").rect(), before);
    window.press(Role::Tab, "sample.dsn");
    window.choose(42);
    window.press(Role::Tab, "other.dsn");
    window.press(Role::Tab, "sample.dsn");
    assert_eq!(window.tab().at, Row::Field(42));
    window.press(Role::Button, "Fermer sample.dsn");
    assert_eq!((window.app.tabs.len(), window.app.active), (1, 0));
    window.keys('w');
    assert!(window.has(Role::Label, "Aucune déclaration ouverte"));
}

#[test]
fn a_value_is_edited_in_the_table() {
    let mut window = sample();
    let errors = window.errors();
    window.retype(42, "01011990", Key::Escape);
    assert!(!window.tab().unsaved());
    window.retype(42, "31011990", Key::Enter);
    assert_eq!((&*window.value(42), window.errors()), ("31011990", errors - 1));
    // The same row stays selected, and the table has the keyboard.
    window.hit(Key::Enter);
    assert_eq!(window.tab().typing.as_deref(), Some("31011990"));
    // What is undone while typing is the text.
    window.type_text("9");
    window.keys('z');
    assert_eq!((window.tab().past.len(), window.tab().typing.is_some()), (1, true));
    window.keys('a');
    window.type_text("02011990");
    window.click_text("S21.G00.30.002");
    assert_eq!((&*window.value(42), &window.tab().typing), ("02011990", &None));
    // It cannot be written in the file.
    window.retype(42, "€", Key::Enter);
    assert_eq!(window.value(42), "02011990");
}

#[test]
fn an_allowed_value_is_picked_in_the_card() {
    let mut window = sample();
    window.choose(4);
    window.press(Role::RadioButton, "01 envoi fichier test");
    assert_eq!(window.value(4), "01");
    // The words do the same as the button.
    let at = window.get(Role::Label, "envoi fichier réel").center();
    window.click_at(at);
    window.settle();
    assert_eq!(window.value(4), "02");
}

#[test]
fn a_correction_is_offered_in_the_card_beside_the_anomaly_and_in_the_menu_bar() {
    let mut window = sample();
    // The menu bar has no key for it.
    window.ctx.set_keymap(keymap().bind("mod-k", Command::Fix));
    let errors = window.errors();
    for name in ["Remplacer par 122", "Corriger la ligne 121 : 122"] {
        window.choose(121);
        window.press(Role::Button, name);
        assert_eq!((&*window.value(121), window.errors()), ("122", errors - 1));
        window.keys('z');
        assert!(!window.tab().unsaved());
    }
    window.shortcut(Shortcut::command('z').shift());
    window.settle();
    assert_eq!(window.value(121), "122");
    window.keys('k');
    assert_eq!((window.tab().document.fixes.len(), &*window.value(80)), (0, "34.40"));
}

#[test]
fn the_menu_of_the_anomalies_is_about_those_selected() {
    let mut window = sample();
    window.choose(4);
    window.pick("CV01", "Corriger automatiquement");
    assert_eq!(window.tab().document.fixes.keys().copied().collect::<Vec<_>>(), [80, 121]);
    window.keys('z');
    window.click_text("S21.G00.30.006/CSL-11");
    window.keys('a');
    assert_eq!(window.tab().anomalies.len(), 8);
    // Line 80 has two anomalies and one value. The program corrects these itself.
    let at = window.place("CV01");
    window.secondary_click_at(at);
    window.settle();
    let items = window.all(Role::MenuItem);
    let names: Vec<_> = items.iter().filter_map(|e| e.name()).collect();
    assert_eq!(names, ["Corriger automatiquement (3)", "Demander à l'IA (4)"]);
    let text = window.click(Role::MenuItem, "Demander à l'IA (4)").clipboard;
    let text = text.or_else(|| window.frame().clipboard).unwrap();
    assert_eq!(text.matches("\n- ").count(), 4);
    assert!(text.contains("sample.dsn") && text.contains("- Ligne 42,"), "{text}");
    window.settle();
    window.pick("CV01", "Corriger automatiquement (3)");
    assert_eq!((window.tab().document.fixes.len(), window.tab().past.len()), (0, 1));
}

#[test]
fn an_anomaly_leads_to_the_values_that_it_compares() {
    let mut window = open(twice().as_bytes());
    window.choose(121);
    window.press(Role::Button, "DUPONT JEANNE, ligne 38");
    assert_eq!((window.tab().item(), window.tab().at), (Some(3), Row::Field(38)));
    let mut window = open(SAMPLE.replace("31021990", "20021992").as_bytes());
    window.choose(42);
    window.press(Role::Button, "2900575001001, ligne 38");
    assert_eq!(window.tab().at, Row::Field(38));
}

#[test]
fn a_line_that_should_not_be_there_can_be_deleted() {
    // Unknown to the norm, then forbidden.
    for (new, before) in
        [("S21.G00.30.099", "S21.G00.40.001"), ("S10.G00.95.001", "S20.G00.05.001")]
    {
        let input = SAMPLE.replace(before, &format!("{new},'X'\n{before}"));
        let mut window = open(input.as_bytes());
        let mut found = window.tab().document.report.diagnostics.iter();
        let line = found.find(|d| d.unexpected()).expect(new).line.unwrap();
        window.choose(line);
        window.press(Role::Button, "Supprimer cette ligne");
        assert_eq!(window.field(line), before);
        assert!(!window.tab().document.report.diagnostics.iter().any(Diagnostic::unexpected));
    }
}

#[test]
fn a_block_is_deleted_with_all_that_it_holds() {
    let mut window = open(twice().as_bytes());
    window.choose_block(121);
    // A key alone does not.
    window.click_text("Individu");
    window.hit(Key::Backspace);
    assert!(!window.tab().unsaved());
    window.press(Role::Button, "Supprimer le bloc (83 lignes, 1 salarié)");
    // The same as before, except for the total, which is now right.
    assert_eq!((window.tab().document.lines(), &*window.value(121)), (122, "122"));
    assert_eq!(window.tab().item(), Some(3));
    window.keys('z');
    assert!(!window.tab().unsaved() && matches!(window.tab().at, Row::Block(_)));
}

#[test]
fn a_line_is_deleted_from_the_card_the_menu_and_the_keyboard() {
    let mut window = sample();
    let next = window.field(42);
    for way in 0..3 {
        window.choose(41);
        match way {
            0 => window.press(Role::Button, "Supprimer la ligne"),
            1 => window.pick("S21.G00.30.005", "Supprimer la ligne"),
            _ => {
                window.click_text("S21.G00.30.005");
                window.hit(Key::Backspace);
            }
        }
        assert_eq!((window.field(41), window.tab().at), (next.clone(), Row::Field(41)), "{way}");
        assert_eq!(window.value(120), "121");
        window.keys('z');
        assert_eq!((&*window.field(41), window.tab().unsaved()), ("S21.G00.30.005", false));
    }
    // The last line of an employee leaves them selected.
    window.choose(120);
    window.press(Role::Button, "Supprimer la ligne");
    assert_eq!((window.tab().item(), window.tab().at), (Some(3), Row::Field(119)));
}

#[test]
fn a_missing_field_is_added() {
    let mut window = sample();
    let mut found = window.tab().document.report.diagnostics.iter();
    let d = found.find(|d| d.code == "CST-03").unwrap();
    let (line, wanted, errors) = (d.line.unwrap(), d.field.clone().unwrap(), window.errors());
    window.choose_block(line);
    window.press(Role::Button, &format!("Ajouter {wanted}"));
    window.type_text("200");
    window.hit(Key::Enter);
    let Row::Field(new) = window.tab().at else { panic!("no line is selected") };
    assert_eq!((window.field(new), &*window.value(new)), (wanted, "200"));
    assert!(window.field(new - 1) < window.field(new) && window.field(new) < window.field(new + 1));
    assert!(window.errors() < errors);
}

#[test]
fn a_field_is_searched_then_its_value_picked() {
    let mut window = sample();
    window.choose(41);
    let before = window.value(41);
    window.press(Role::Button, "Supprimer la ligne");
    window.keys('i');
    window.type_text("005");
    window.settle();
    window.hit(Key::Enter);
    assert_eq!((window.tab().at, &*window.field(41)), (Row::Field(41), "S21.G00.30.005"));
    let radios = window.all(Role::RadioButton);
    let mut names = radios.iter().filter_map(|e| e.name());
    let name = names.find(|name| name.starts_with(&before)).unwrap().to_string();
    window.press(Role::RadioButton, &name);
    assert_eq!((window.value(41), window.tab().at), (before, Row::Field(41)));
}

#[test]
fn a_missing_block_is_added() {
    let whole = document(SAMPLE);
    let at = (0..99).find(|at| whole.section(*at).unwrap().block == "S21.G00.40").unwrap();
    let edit = |line| Edit { line, field: None, action: Action::Delete };
    let edits: Vec<_> = whole.whole(at).unwrap().map(edit).collect();
    let mut window = open(&whole.edit(&edits).unwrap().bytes);
    let (errors, lines) = (window.errors(), window.tab().document.lines());
    let mut found = window.tab().document.report.diagnostics.iter();
    let found = found.position(|d| d.block == Some("S21.G00.40")).unwrap();
    window.tab().follow(found);
    window.settle();
    assert!(matches!(window.tab().at, Row::Block(_)));
    window.press(Role::Button, "Ajouter le bloc Contrat");
    let Row::Field(line) = window.tab().at else { panic!("no line is selected") };
    assert_eq!(window.field(line), "S21.G00.40.001");
    assert!(window.tab().document.lines() > lines + 5 && window.has(Role::Label, "À remplir"));
    window.type_text("02092024");
    window.hit(Key::Enter);
    assert_eq!(window.value(line), "02092024");
    window.keys('z');
    window.keys('z');
    assert_eq!((window.errors(), window.tab().unsaved()), (errors, false));
}

#[test]
fn an_added_block_goes_where_the_norm_wants_it() {
    let misplaced = |document: &Document| {
        let found = document.report.diagnostics.iter().filter(|d| d.block.is_none());
        found.filter(|d| ["CST-01", "CST-02", "CV11"].contains(&&*d.code)).count()
    };
    let mut added = 0;
    for first in [document(SAMPLE), document(&twice())] {
        for at in (0..).take_while(|at| first.section(*at).is_some()) {
            let blocks = first.additions(at).into_iter().filter(|a| a.id.len() == 10);
            for addition in blocks {
                let next = first.edit(&addition.edits).unwrap();
                assert_eq!(misplaced(&next), misplaced(&first), "{}", addition.id);
                let new = next.section(next.block_of(Row::Field(addition.line)).unwrap()).unwrap();
                assert_eq!((new.block, new.parent), (addition.id, Some(at)));
                let lines = new.lines.clone();
                assert_eq!((*lines.start(), lines.count()), (addition.line, addition.edits.len()));
                added += 1;
            }
        }
    }
    assert!(added > 50, "{added}");
}

#[test]
fn a_file_is_written_only_when_asked() {
    let mut window = sample();
    window.retype(42, "31011990", Key::Enter);
    assert_eq!(fs::read(&window.path).unwrap(), SAMPLE.as_bytes());
    window.keys('s');
    assert_eq!(fs::read(&window.path).unwrap(), **window.tab().document.bytes);
    assert!(!window.tab().unsaved());
    // What was saved can be undone, which is a change again.
    window.keys('z');
    assert!(window.tab().unsaved());
    // The work of another program is not lost.
    fs::write(&window.path, "other").unwrap();
    window.tab().save();
    window.settle();
    assert!(window.tab().unsaved());
    assert_eq!(fs::read(&window.path).unwrap(), b"other");
}

#[test]
fn a_file_is_read_again_when_another_program_writes_it() {
    let mut window = sample();
    window.retype(42, "31011990", Key::Enter);
    let mine = window.tab().document.bytes.clone();
    let other = SAMPLE.replace("DUPONT", "DURAND");
    replace(&window.path, other.as_bytes()).unwrap();
    // It may not be whole yet.
    window.settle();
    assert_eq!(window.tab().document.bytes, mine);
    age(&window.path);
    window.settle();
    assert_eq!(**window.tab().document.bytes, *other.as_bytes());
    assert_eq!((window.tab().at, window.tab().unsaved()), (Row::Field(42), false));
    // Neither is lost.
    window.keys('z');
    assert_eq!((window.tab().document.bytes == mine, window.tab().unsaved()), (true, true));
    window.keys('s');
    assert_eq!(fs::read(&window.path).unwrap(), **mine);
}

#[test]
fn closing_asks_about_the_changes() {
    for (answer, tabs, written) in
        [("Annuler", 1, false), ("Ne pas enregistrer", 0, false), ("Enregistrer", 0, true)]
    {
        let mut window = sample();
        window.retype(42, "31011990", Key::Enter);
        window.keys('w');
        let asked = Closing::Asked(Target::Tab(window.path.clone()));
        assert_eq!((window.app.tabs.len(), &window.app.closing), (1, &Some(asked)));
        assert!(Command::all().iter().all(|command| !window.app.possible(*command)));
        window.press(Role::Button, answer);
        assert_eq!((window.app.tabs.len(), &window.app.closing), (tabs, &None), "{answer}");
        assert_eq!(fs::read(&window.path).unwrap() != SAMPLE.as_bytes(), written, "{answer}");
    }
}

#[test]
fn closing_the_window_asks_once_about_all_files() {
    let answers = [("Annuler", false), ("Ne pas enregistrer", false), ("Enregistrer", true)];
    for (answer, written) in answers {
        let mut window = sample();
        let other = window.path.with_file_name("other.dsn");
        fs::write(&other, SAMPLE).unwrap();
        window.app.tabs.push(Editor::open(other.clone(), 2026, None).unwrap());
        for tab in &mut window.app.tabs {
            tab.set([(42, "31011990".into())]);
        }
        window.settle();
        window.app.closing = Some(Closing::Asked(Target::Window));
        window.settle();
        assert!(window.has(Role::Label, "sample.dsn, other.dsn"));
        window.click(Role::Button, answer);
        let mut closed = window.output().close_window;
        while window.app.closing.is_some() {
            closed |= window.frame().close_window;
        }
        assert_eq!(closed, answer != "Annuler", "{answer}");
        // Nothing is lost with a tab that would be closed before the others.
        assert_eq!(window.app.tabs.len(), 2);
        for path in [&window.path, &other] {
            assert_eq!(fs::read(path).unwrap() != SAMPLE.as_bytes(), written, "{answer}");
        }
    }
}

#[test]
fn a_file_that_cannot_be_saved_keeps_the_window_open() {
    let mut window = sample();
    age(&window.path);
    window.retype(42, "31011990", Key::Enter);
    // With the same time, the window does not read the file again before it saves.
    let written = fs::metadata(&window.path).unwrap().modified().unwrap();
    fs::write(&window.path, "other").unwrap();
    let file = fs::File::options().write(true).open(&window.path).unwrap();
    file.set_modified(written).unwrap();
    window.app.closing = Some(Closing::Asked(Target::Window));
    window.settle();
    window.click(Role::Button, "Enregistrer");
    while window.app.closing.is_some() {
        assert!(!window.frame().close_window);
    }
    assert!(window.tab().unsaved());
}

/// The window of a program that starts, with the copies of the one before.
fn start(files: &[&Path], drafts: &Path) -> Harness<Explorer> {
    let files = files.iter().map(|file| file.to_path_buf()).collect();
    let explorer = Explorer::new(files, Some(Drafts::claim(drafts.into()).unwrap()));
    Harness::with(Setup::new().size(1280, 820), explorer)
}

fn copies(drafts: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(drafts).unwrap().map(|entry| entry.unwrap().path());
    files.filter(|file| !file.ends_with("lock")).collect()
}

/// The sample, and a folder for the copies.
struct Desk {
    path: PathBuf,
    drafts: PathBuf,
    _folder: TempDir,
}

impl Desk {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (path, drafts) = (folder.path().join("sample.dsn"), folder.path().join("drafts"));
        fs::write(&path, SAMPLE).unwrap();
        Self { path, drafts, _folder: folder }
    }

    /// Start the program.
    fn begin(&self, files: &[&Path]) -> Window {
        let folder = tempfile::tempdir().unwrap();
        let harness = start(files, &self.drafts);
        let mut window = Window { harness, path: self.path.clone(), _folder: folder };
        window.ctx.set_keymap(keymap());
        window.settle();
        window
    }

    /// Change a value, then stop without a word.
    fn change(&self) -> Vec<u8> {
        let mut window = self.begin(&[&self.path]);
        window.tab().set([(42, "31011990".into())]);
        window.settle();
        assert!(window.tab().kept());
        window.tab().document.bytes.to_vec()
    }

    fn copies(&self) -> usize {
        copies(&self.drafts).len()
    }
}

#[test]
fn what_is_not_saved_comes_back_with_the_window() {
    let desk = Desk::new();
    let mine = desk.change();
    assert_eq!((fs::read(&desk.path).unwrap(), desk.copies()), (SAMPLE.into(), 1));
    let mut window = desk.begin(&[]);
    assert_eq!((window.tab().document.bytes.to_vec(), window.tab().unsaved()), (mine, true));
    // There is one copy, however many changes there are.
    window.tab().set([(42, "01011990".into())]);
    window.settle();
    assert_eq!(desk.copies(), 1);
    // Without changes, there is none.
    window.keys('z');
    window.keys('z');
    assert_eq!((window.tab().unsaved(), desk.copies()), (false, 0));
    window.shortcut(Shortcut::command('z').shift());
    window.settle();
    assert_eq!(desk.copies(), 1);
    window.keys('s');
    assert_eq!(desk.copies(), 0);
}

#[test]
fn a_file_that_changed_meanwhile_is_shown_and_the_changes_stay() {
    let desk = Desk::new();
    let mine = desk.change();
    let other = SAMPLE.replace("DUPONT", "DURAND");
    fs::write(&desk.path, &other).unwrap();
    // Neither version is lost, even if nothing is done the first time.
    for _ in 0..2 {
        let mut window = desk.begin(&[&desk.path]);
        assert_eq!(window.app.tabs.len(), 1);
        assert_eq!(**window.tab().document.bytes, *other.as_bytes());
        assert_eq!((window.tab().unsaved(), desk.copies()), (false, 1));
    }
    let mut window = desk.begin(&[]);
    window.keys('z');
    assert_eq!(**window.tab().document.bytes, *mine);
    window.keys('s');
    assert_eq!((fs::read(&desk.path).unwrap(), desk.copies()), (mine, 0));
}

#[test]
fn changes_are_shown_without_their_file() {
    let desk = Desk::new();
    desk.change();
    fs::remove_file(&desk.path).unwrap();
    let mut window = desk.begin(&[]);
    assert_eq!((&*window.value(42), desk.copies()), ("31011990", 1));
    window.keys('s');
    assert!(window.tab().unsaved());
    // Closing the tab is the way to drop them.
    window.keys('w');
    window.press(Role::Button, "Ne pas enregistrer");
    assert_eq!((window.app.tabs.len(), desk.copies()), (0, 0));
}

#[test]
fn a_tab_is_saved_as_another_file() {
    let desk = Desk::new();
    let mine = desk.change();
    // Its file is gone, so this is the only way to save it.
    fs::remove_file(&desk.path).unwrap();
    let mut window = desk.begin(&[]);
    let new = desk.path.with_file_name("new.dsn");
    window.app.save_as(0, new.clone());
    window.settle();
    assert_eq!((fs::read(&new).unwrap(), desk.copies()), (mine.clone(), 0));
    assert_eq!((&window.tab().path, desk.path.exists()), (&new, false));
    assert!(!window.tab().unsaved() && window.has(Role::Tab, "new.dsn"));
    // From now on, all is about the new file.
    window.tab().set([(42, "01011990".into())]);
    window.settle();
    assert_eq!((fs::read(&new).unwrap(), desk.copies()), (mine, 1));
    window.keys('s');
    assert_eq!(fs::read(&new).unwrap(), **window.tab().document.bytes);
    assert_eq!(desk.copies(), 0);
}

#[test]
fn a_file_is_saved_as_only_where_it_can_be() {
    let mut window = sample();
    window.retype(42, "31011990", Key::Enter);
    let (path, other) = (window.path.clone(), window.path.with_file_name("other.dsn"));
    fs::write(&other, SAMPLE).unwrap();
    window.app.tabs.push(Editor::open(other.clone(), 2026, None).unwrap());
    // One is in another tab, and the folder of the other is not there.
    for refused in [other.clone(), path.with_file_name("absent").join("new.dsn")] {
        window.app.save_as(0, refused);
        window.settle();
        assert_eq!((window.tab().path.clone(), window.tab().unsaved()), (path.clone(), true));
    }
    assert_eq!(fs::read(&other).unwrap(), SAMPLE.as_bytes());
    // The user agreed to replace this one, whatever it holds. The first one stays as it was.
    window.app.tabs.pop();
    window.app.save_as(0, other.clone());
    window.settle();
    assert_eq!(fs::read(&other).unwrap(), **window.tab().document.bytes);
    assert_eq!((fs::read(&path).unwrap(), window.tab().unsaved()), (SAMPLE.into(), false));
}

#[test]
fn a_change_replaced_by_another_program_keeps_its_copy() {
    let desk = Desk::new();
    let (mut window, drafts) = (desk.begin(&[&desk.path]), &desk.drafts);
    window.tab().set([(42, "31011990".into())]);
    window.settle();
    let copy = fs::read(&copies(drafts)[0]).unwrap();
    fs::write(&window.path, SAMPLE.replace("DUPONT", "DURAND")).unwrap();
    age(&window.path);
    window.settle();
    assert!(!window.tab().unsaved());
    assert_eq!(fs::read(&copies(drafts)[0]).unwrap(), copy);
    // Once something else is done, the copy is of that.
    window.tab().set([(42, "01011990".into())]);
    window.settle();
    window.tab().save();
    window.settle();
    assert_eq!(desk.copies(), 0);
}

#[test]
fn a_window_with_copies_closes_without_a_question() {
    for works in [true, false] {
        let desk = Desk::new();
        let mut window = desk.begin(&[&desk.path]);
        if !works {
            fs::rename(&desk.drafts, desk.path.with_file_name("elsewhere")).unwrap();
        }
        window.tab().type_in(42);
        window.tab().typing = Some("31011990".into());
        assert!(!window.app.close_requested(cpui::Window::MAIN));
        assert_eq!(window.app.closing, Some(Closing::Keeping));
        let mut closed = false;
        while window.app.closing == Some(Closing::Keeping) {
            closed = window.frame().close_window;
        }
        // It asks if there is no copy.
        assert_eq!(closed, works);
        assert_eq!(window.app.closing.is_some(), !works);
    }
}

#[test]
fn copies_are_private_and_for_one_window() {
    let desk = Desk::new();
    let (mut first, drafts) = (desk.begin(&[&desk.path]), &desk.drafts);
    first.tab().set([(42, "31011990".into())]);
    first.settle();
    assert!(Drafts::claim(drafts.clone()).is_none());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(drafts), mode(&copies(drafts)[0])), (0o700, 0o600));
    }
    drop(first);
    // What was being written is not left behind.
    fs::write(drafts.join("0.new"), "secret").unwrap();
    let again = Drafts::claim(drafts.clone()).unwrap();
    assert_eq!((again.paths(), desk.copies()), (vec![desk.path.clone()], 1));
}

#[test]
fn steps_wait_for_the_one_before() {
    let mut window = sample();
    let next = window.field(42);
    let tab = window.tab();
    tab.set([(42, "31011990".into())]);
    // The values of other lines may change meanwhile, and what is typed stays.
    assert_eq!((tab.coming(42), tab.busy(), tab.moving()), (Some("31011990"), true, false));
    tab.set([(4, "01".into())]);
    tab.type_in(42);
    assert_eq!(tab.typing.as_deref(), Some("31011990"));
    tab.typing = Some("02011990".into());
    window.settle();
    assert_eq!((&*window.value(4), window.tab().typing.as_deref()), ("01", Some("02011990")));
    let tab = window.tab();
    tab.select(Row::Field(41));
    tab.delete();
    // Another line will be there, so this one cannot be changed now.
    tab.set([(41, "wrong".into())]);
    tab.type_in(41);
    tab.delete();
    assert_eq!(tab.typing, None);
    tab.save();
    window.settle();
    assert_eq!((window.field(41), &*window.value(41)), (next, "02011990"));
    assert!(!window.tab().unsaved());
    assert_eq!(fs::read(&window.path).unwrap(), **window.tab().document.bytes);
    for _ in 0..4 {
        window.tab().undo();
    }
    window.settle();
    assert_eq!(**window.tab().document.bytes, *SAMPLE.as_bytes());
}

#[test]
fn the_menu_bar_offers_what_can_be_done() {
    let possible = |app: &Explorer| {
        let all = Command::all().iter().copied();
        all.filter(|command| app.possible(*command)).collect::<Vec<_>>()
    };
    let empty = possible(&Explorer::new(Vec::new(), None));
    assert_eq!(empty, [Command::Open, Command::Close, Command::Quit]);
    let mut window = sample();
    let all = Command::all().len();
    assert_eq!(possible(&window.app).len(), all - 3);
    window.retype(42, "31011990", Key::Enter);
    assert_eq!(possible(&window.app).len(), all - 1);
}

#[test]
fn every_line_is_in_one_item() {
    let document = document(SAMPLE);
    let kinds: Vec<_> = document.items.iter().map(|item| item.kind).collect();
    assert_eq!(kinds, [Kind::File, Kind::Declaration, Kind::Establishment, Kind::Employee]);
    let rows = (0..document.items.len()).flat_map(|item| document.rows(item));
    let lines = rows.filter(|row| matches!(row, Row::Field(_))).count();
    assert_eq!(lines, document.lines());
    let errors: Vec<_> = document.items.iter().map(|item| item.errors).collect();
    assert_eq!(errors, [3, 0, 0, 5]);
    for query in ["dupont", " Jeanne ", "29005750"] {
        assert_eq!(document.search(query, Scope::All, &BTreeSet::new()), [3], "{query}");
    }
    assert_eq!(document.search("", Scope::Anomalies, &BTreeSet::new()), [0, 3]);
}

#[test]
fn a_rule_compares_the_nearest_lines() {
    let compared = |input: &str, code: &str| {
        let document = document(input);
        let d = document.report.diagnostics.iter().find(|d| d.code == code).expect(code);
        document.compared(d)
    };
    // The birth date and the number of the second employee.
    let again = twice();
    let (one, two) = again.split_at(again.rfind("S21.G00.30.006").unwrap());
    let input = format!("{one}{}", two.replace("31021990", "20021992"));
    assert_eq!(compared(&input, "S21.G00.30.006/CCH-11"), [121]);
    assert_eq!(compared(&again, "S21.G00.30.001/CCH-14"), [38]);
    // A rule about one field compares nothing.
    assert_eq!(compared(SAMPLE, "S21.G00.30.006/CSL-11"), []);
}

#[test]
fn a_request_tells_where_but_not_what() {
    let document = document(SAMPLE);
    let all: Vec<_> = document.report.diagnostics.iter().collect();
    let text = request("/tmp/a.dsn".as_ref(), &all);
    assert!(text.starts_with("Corrige ces anomalies de /tmp/a.dsn avec "), "{text}");
    assert_eq!(text.matches("\n- ").count(), all.len());
    assert!(text.contains("- Ligne 42, S21.G00.30.006 (Date de naissance), "), "{text}");
    for secret in ["31021990", "DUPONT", "JEANNE", "2900575001001", "34,40", "paie@example"] {
        assert!(!text.contains(secret), "{secret}");
    }
}

#[test]
fn odd_files_open() {
    for (input, items) in [("", 0), ("hello", 0), ("S10.G00.00.001,'x'\nhello\n", 1)] {
        let mut window = open(input.as_bytes());
        assert_eq!((window.tab().document.items.len(), window.errors()), (items, 1), "{input}");
    }
    let guess = |text| document(SAMPLE).guess(text);
    assert_eq!(guess("s10.g00.00.001;'A'").as_deref(), Some("S10.G00.00.001,'A'"));
    assert_eq!((guess("S10.G00.00.001"), guess("S99.G00.00.001,'A'")), (None, None));
    assert_eq!(
        (&*cut("DUPONT", 28), &*cut(&"é".repeat(30), 28)),
        ("DUPONT", &*("é".repeat(28) + "…"))
    );
}
