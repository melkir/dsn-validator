//! What the window shows of an open declaration, but for the card.
use crate::{
    document::{Document, Fix, Kind, Record, Row, Scope, request},
    editor::{Editor, Fold, Reveal, Seek},
    menu::Command,
};
use cpui::{Align, Color, IconName, Key, Response, Sizing, TableColumn, TableRow, Theme, Ui};
use dsn_validator::{Description, Line, Outcome, Severity};
use std::{borrow::Cow, collections::BTreeMap, iter::successors, ops::RangeInclusive};

/// From this width, the window has room for the size of the file and for the card with the norm.
pub const WIDE: f32 = 1100.0;
/// How many letters of a name are shown where there is little room.
pub const NAME: usize = 28;
/// The height of a row in the list of items, and of the box that edits a value.
const ITEM: u32 = 40;
const EDITED: f32 = 24.0;
/// The width of the arrow that opens or closes an item.
const ARROW: u32 = 24;
/// The corrections beside the anomalies: their width and height, and how many characters.
const FIXES: f32 = 148.0;
const FIX: f32 = 22.0;
const FIXED: usize = 14;
/// What the report says of every file that it could check.
const PARTIAL: &str = "Contrôle partiel. Seul DSN-Val fait foi.";

/// What to show in the list.
fn filters(editor: &mut Editor, ui: &mut Ui<'_>) {
    ui.column().w_fill().p(8).gap(8).children(|ui| {
        let theme = ui.theme();
        let filled = Theme { surface: theme.muted, ..theme };
        let search = ui.with_theme(filled, |ui| {
            let search = ui.text_input(&mut editor.query).placeholder("Nom ou numéro");
            search.aria_label("Rechercher").response()
        });
        if editor.seek.take_if(|seek| *seek == Seek::Search).is_some() {
            ui.focus(&search);
        }
        if !editor.document.report.diagnostics.is_empty() {
            let scopes = ui.segmented(&mut editor.scope).small().w_fill().aria_label("Afficher");
            scopes.children(|scopes| {
                scopes.item(Scope::All, "Tout");
                scopes.item(Scope::Anomalies, "Avec anomalies");
            });
        }
    });
}

/// The employees, and the parts of the file that hold them.
pub fn items(editor: &mut Editor, ui: &mut Ui<'_>) {
    filters(editor, ui);
    let shown = editor.document.search(&editor.query, editor.scope, &editor.closed);
    if shown.is_empty() {
        ui.empty("Aucun résultat");
        return;
    }
    let before = editor.item().and_then(|item| shown.binary_search(&item).ok());
    let mut selected = before;
    let theme = ui.theme();
    // The table is there for its keys and its role: its rows draw their own rounded background.
    let plain = Theme { accent: theme.surface, muted: theme.surface, ..theme };
    let mut toggled = None;
    let columns = [TableColumn::new("Déclaration")];
    let entries = |ui: &mut Ui<'_>| {
        let table = ui.table(&columns, shown.len()).row_height(ITEM).h_fill();
        let table = table.selected(&mut selected).show(|row, at| {
            let on = Some(at) == before;
            let item = shown.get(at).copied();
            toggled = toggled.or(item.filter(|item| entry(editor, row, *item, on, &theme)));
        });
        (table.activated(), table.response())
    };
    let (activated, table) = ui.column().fill().overflow_hidden().children(|ui| {
        // The search box above is enough of a header: push the one of the table out of view.
        let below = ui.column().fill().mt(-f64::from(ITEM + 2));
        below.children(|ui| ui.with_theme(plain, entries))
    });
    if toggled.is_some() {
        // The arrow keys go on from the list, not from the button.
        ui.focus(&table);
    }
    let at = |at: Option<usize>| shown.get(at?).copied();
    if let Some(item) = at(selected.filter(|_| selected != before)) {
        editor.select_item(item);
    }
    if let Some(item) = toggled.or(at(activated)) {
        editor.toggle(item);
        ui.request_repaint();
    }
}

/// A row of the list of items. Returns whether its arrow was clicked.
fn entry(editor: &Editor, row: &mut TableRow<'_, '_>, at: usize, on: bool, theme: &Theme) -> bool {
    let items = &editor.document.items;
    let Some(item) = items.get(at) else { return false };
    let background = match (on, row.response().hovered()) {
        (true, _) => theme.accent.alpha(0.16),
        (false, true) => theme.muted,
        (false, false) => theme.surface,
    };
    let fold = editor.fold(at);
    // What it hides must not go unnoticed.
    let below = items.iter().skip(at + 1).filter(|_| fold == Some(Fold::Closed));
    let below = below.take_while(|below| below.parent == Some(at));
    let (errors, warnings) = below
        .fold((item.errors, item.warnings), |(errors, warnings), item| {
            (errors + item.errors, warnings + item.warnings)
        });
    let (indent, bold) = match item.kind {
        Kind::Employee => (16, false),
        Kind::File | Kind::Declaration | Kind::Establishment => (0, true),
    };
    let pill = |ui: &mut Ui<'_>| {
        let row = ui.row().w_fill().h(ITEM - 2).mx(-6).pl(4).pr(8).gap(4);
        row.bg(background).rounded_md().children(|ui| {
            let room = ui.row().w(indent + ARROW).pl(indent);
            let clicked = room.children(|ui| arrow(ui, &item.label, fold));
            ui.column().w_fill().children(|ui| {
                if bold {
                    ui.text(&item.label).truncate().font_bold();
                } else {
                    ui.text(&item.label).truncate();
                }
                if !item.detail.is_empty() {
                    ui.text(&item.detail).text_sm().muted().truncate();
                }
            });
            match (errors, warnings) {
                (0, 0) => {}
                (0, _) => drop(ui.badge(warnings).warning()),
                _ => drop(ui.badge(errors).danger()),
            }
            clicked
        })
    };
    // Seen on a selected row too, when the pointer is on the arrow.
    let muted = theme.surface.mix(theme.foreground, 0.14);
    row.cell(|ui| ui.with_theme(Theme { muted, ..*theme }, pill))
}

/// The button that opens or closes an item.
fn arrow(ui: &mut Ui<'_>, label: &str, fold: Option<Fold>) -> bool {
    let (icon, verb) = match fold {
        None => return false,
        Some(Fold::Open) => (IconName::ChevronDown, "Replier"),
        Some(Fold::Closed) => (IconName::ChevronRight, "Déplier"),
    };
    // The keys of the list do the same, so Tab does not stop here.
    let button = ui.button(format_args!("{verb} {label}")).icon(icon).icon_only();
    button.ghost().small().w(ARROW).tooltip(verb).tab_stop(false).clicked()
}

/// How the editing of a value ends, and what has the keyboard after that.
#[derive(Clone, Copy)]
enum Leaving {
    Enter,
    Elsewhere,
}

/// The blocks and values of the selected item.
pub fn fields(editor: &mut Editor, ui: &mut Ui<'_>) {
    let rows = editor.item().map_or(Vec::new(), |item| editor.document.rows(item));
    if rows.is_empty() {
        ui.empty("Rien à parcourir").description("Le fichier est vide ou illisible.");
        return;
    }
    let columns = [
        TableColumn::new("Ligne").w(60).align(Align::End),
        TableColumn::new("Rubrique").w(124).resizable(),
        TableColumn::new("Libellé").w(Sizing::Grow(1.6)).resizable(),
        TableColumn::new("Valeur").resizable(),
        TableColumn::new("Signification"),
    ];
    let mut selected = rows.iter().position(|row| *row == editor.at);
    let (before, theme) = (selected, ui.theme());
    // Nothing typed is left to keep. The box takes this key too, to give the keyboard back.
    let dropped = editor.typing.take_if(|_| ui.take_key(Key::Escape)).is_some();
    let (mut typing, mut leaving) = (editor.typing.take(), dropped.then_some(Leaving::Enter));
    let table = ui.table(&columns, rows.len()).h_fill().selected(&mut selected);
    let table = table.show(|row, at| match rows.get(at) {
        None => {}
        Some(Row::Block(at)) => block(&editor.document, row, *at, &theme),
        Some(Row::Field(line)) => {
            let typed = typing.as_mut().filter(|_| Some(at) == before);
            leaving = leaving.or(field(editor, row, *line, typed, &theme));
        }
    });
    let response = table.response();
    if let Some(row) = before.filter(|_| editor.reveal == Reveal::Now) {
        ui.scroll_to_row(&response, row);
    }
    editor.typing = typing;
    let row = |at: Option<usize>| rows.get(at?).copied();
    match (leaving, row(table.activated()), row(selected)) {
        (Some(Leaving::Enter), ..) => {
            editor.commit();
            ui.focus(&response);
            ui.request_repaint();
        }
        (None, Some(Row::Field(line)), _) => editor.type_in(line),
        // A click on the selected row goes back to its anomalies.
        (_, _, Some(row))
            if selected != before || (response.clicked() && editor.typing.is_none()) =>
        {
            editor.select(row);
        }
        (Some(Leaving::Elsewhere), ..) => editor.commit(),
        (None, ..) => {}
    }
    row_actions(editor, ui, &response);
}

fn block(document: &Document, row: &mut TableRow<'_, '_>, at: usize, theme: &Theme) {
    let Some(section) = document.section(at) else { return };
    let color = color(theme, document, Row::Block(at));
    row.text("");
    row.text(section.block).font_bold().text_color(color);
    row.text(section.name).font_bold().text_color(color);
    row.text("");
    row.text("");
}

/// A line, with a box if it is being typed. Returns how that ends.
fn field(
    editor: &Editor,
    row: &mut TableRow<'_, '_>,
    number: usize,
    typing: Option<&mut String>,
    theme: &Theme,
) -> Option<Leaving> {
    let document = &editor.document;
    row.text(number).muted();
    let (value, about) = match document.record(number) {
        Record::Field(Line { field, value }) => {
            let about = document.norm.describe(&field);
            row.text(field).mono().text_sm().muted();
            row.text(about.as_ref().map_or("Rubrique inconnue", |about| about.name));
            (value, about)
        }
        Record::Unreadable(text) => {
            row.text("");
            row.text("Ligne illisible").text_color(theme.danger);
            (text, None)
        }
    };
    // It is shown before it is checked.
    let value = editor.coming(number).map_or(value, Into::into);
    let leaving = if let Some(text) = typing {
        row.cell(|ui| input(ui, text))
    } else {
        // Nothing else would show the color.
        let text = if value.is_empty() { "À remplir" } else { &value };
        row.text(text).text_color(color(theme, document, Row::Field(number)));
        None
    };
    row.text(about.and_then(|about| meaning(&about, &value)).unwrap_or("")).muted();
    leaving
}

/// The box that edits a value in the table. Enter or a click elsewhere keeps what was typed.
fn input(ui: &mut Ui<'_>, text: &mut String) -> Option<Leaving> {
    let low = Theme { control_height: EDITED, ..ui.theme() };
    let input =
        ui.with_theme(low, |ui| ui.text_input(text).autofocus().aria_label("Valeur").response());
    if input.submitted() {
        Some(Leaving::Enter)
    } else {
        input.lost_focus().then_some(Leaving::Elsewhere)
    }
}

/// What can be done with the selected row, which a click with the other button selects first.
fn row_actions(editor: &mut Editor, ui: &mut Ui<'_>, table: &Response) {
    let Some(lines) = editor.lines() else { return };
    let edited = ui.context_menu(table).children(|ui| {
        let (text, line) = match editor.at {
            Row::Block(_) => {
                let add = ui.menu_item("Ajouter une rubrique ou un bloc…").icon(IconName::Plus);
                add.action(Command::Add);
                let delete = ui.menu_item(removal(&editor.document, &lines));
                delete.icon(IconName::Trash).danger().action(Command::Delete);
                return None;
            }
            Row::Field(line) => match editor.document.record(line) {
                Record::Field(_) => ("Modifier la valeur", line),
                Record::Unreadable(_) => ("Modifier la ligne", line),
            },
        };
        let edit = ui.menu_item(text).icon(IconName::Edit).clicked();
        ui.menu_separator();
        let delete = ui.menu_item("Supprimer la ligne").icon(IconName::Trash).danger();
        delete.action(Command::Delete);
        edit.then_some(line)
    });
    if let Some(line) = edited.flatten() {
        editor.type_in(line);
    }
    // A block may be large, so a key alone does not remove it.
    if matches!(editor.at, Row::Field(_))
        && table.focused()
        && [Key::Delete, Key::Backspace].iter().any(|key| ui.key_pressed(*key))
    {
        editor.delete();
    }
}

/// All that is wrong with the file.
pub fn anomalies(editor: &mut Editor, ui: &mut Ui<'_>) {
    let Editor { document, anomaly, anomalies, .. } = &mut *editor;
    let (theme, before) = (ui.theme(), *anomaly);
    // The message needs the room more, and the row leads to the field and the card.
    let (named, fixes) = (ui.window_size().0 >= WIDE, !document.fixes.is_empty());
    let columns = [
        (true, TableColumn::new("Ligne").w(64).align(Align::End)),
        (true, TableColumn::new("Gravité").w(110)),
        (named, TableColumn::new("Code").w(180).resizable()),
        (named, TableColumn::new("Rubrique").resizable()),
        (true, TableColumn::new("Message").w(Sizing::Grow(3.0))),
        (fixes, TableColumn::new("Correction").w(FIXES)),
    ];
    let columns: Vec<_> = columns.into_iter().filter(|(shown, _)| *shown).map(|(_, c)| c).collect();
    let mut chosen = None;
    let table = ui.table(&columns, document.report.diagnostics.len()).h_fill();
    let table = table.selected(anomaly).selection(anomalies).show(|row, at| {
        let Some(d) = document.report.diagnostics.get(at) else { return };
        row.text(d.line.map_or(String::new(), |line| line.to_string())).muted();
        match d.severity {
            Severity::Error => row.text("Erreur").text_color(theme.danger),
            Severity::Warning => row.text("Avertissement").text_color(theme.warning),
        };
        if named {
            row.text(&d.code).mono().text_sm();
            // The field is only where the absence of a block is reported.
            row.text(d.block.or(d.name.as_deref()).unwrap_or(""));
        }
        row.text(d.message.replace('\n', " "));
        match document.fix(d) {
            Some((line, fix)) if row.cell(|ui| result(ui, line, fix)) => {
                chosen = Some((line, fix.value.clone()));
            }
            None if fixes => drop(row.text("")),
            Some(_) | None => {}
        }
    });
    let response = table.response();
    if let Some(anomaly) = before.filter(|_| editor.reveal == Reveal::Now) {
        ui.scroll_to_row(&response, anomaly);
    }
    // A click on the selected anomaly goes back to it.
    let again = response.clicked() || table.activated().is_some();
    if let Some(anomaly) = editor.anomaly.filter(|at| again || Some(*at) != before) {
        editor.follow(anomaly);
    }
    choices(editor, ui, &response);
    if let Some(fix) = chosen {
        editor.set([fix]);
    }
}

/// The value that a click gives to the line of an anomaly. The reason may say to check first.
fn result(ui: &mut Ui<'_>, line: usize, fix: &Fix) -> bool {
    let low = Theme { control_height: FIX, ..ui.theme() };
    ui.with_theme(low, |ui| {
        let button = ui.button(format_args!("→ {}", cut(&fix.value, FIXED))).link();
        let name = format!("Corriger la ligne {line} : {}", fix.value);
        button.aria_label(name).tooltip(fix.reason).clicked()
    })
}

/// What can be done with the selected anomalies. The menu bar corrects all of them.
fn choices(editor: &mut Editor, ui: &mut Ui<'_>, table: &Response) {
    let document = &editor.document;
    let selected = editor.anomalies.iter().filter_map(|at| document.report.diagnostics.get(*at));
    // The program makes the automatic corrections, so the assistant need not know of them.
    let (automatic, asked): (Vec<_>, Vec<_>) = selected.partition(|d| document.fix(d).is_some());
    // A line may have several anomalies.
    let values = automatic.into_iter().filter_map(|d| document.fix(d));
    let values: BTreeMap<_, _> = values.map(|(line, fix)| (line, fix.value.clone())).collect();
    if values.is_empty() && asked.is_empty() {
        return;
    }
    let chosen = ui.context_menu(table).children(|ui| {
        let mut item = |label: &str, count, icon| {
            let label = if count > 1 { format!("{label} ({count})") } else { label.into() };
            count > 0 && ui.menu_item(label).icon(icon).clicked()
        };
        let fix = item("Corriger automatiquement", values.len(), IconName::Wrench);
        (fix, item("Demander à l'IA", asked.len(), IconName::Sparkle))
    });
    let (fix, ask) = chosen.unwrap_or_default();
    if ask {
        ui.copy_text(request(&editor.path, &asked));
        ui.toast("Demande copiée. Enregistrez, puis collez-la dans votre assistant IA.");
    }
    if fix {
        editor.set(values);
    }
}

/// The selected item, after all that holds it, and the counts.
pub fn status(editor: &mut Editor, ui: &mut Ui<'_>) {
    ui.row().w_fill().h_fill().overflow_hidden().children(|ui| path(editor, ui));
    if editor.slow() {
        ui.text("Contrôle…");
    }
    let Document { report, items, .. } = &*editor.document;
    // Of what the report says, the counts keep the part that is true of every file.
    let notice = report.notice.strip_prefix(PARTIAL).unwrap_or(report.notice).trim_start();
    if !notice.is_empty() {
        ui.text(notice);
    }
    match report.outcome {
        // The notice says why.
        Outcome::NotChecked => {}
        Outcome::NoErrors | Outcome::Errors => {
            ui.text(format_args!("Norme {}", report.norm));
            ui.row().gap(6).children(|ui| {
                let errors = items.iter().map(|item| item.errors).sum();
                tally(ui, IconName::Error, errors, "erreur");
                let warnings = items.iter().map(|item| item.warnings).sum();
                tally(ui, IconName::Warning, warnings, "avertissement");
            });
        }
    }
    // The path needs the room more.
    if ui.window_size().0 >= WIDE {
        let lines = editor.document.lines();
        ui.text(counted(lines, "ligne"));
        ui.text(counted(editor.document.employees(&(1..=lines)), "salarié"));
    }
}

fn path(editor: &mut Editor, ui: &mut Ui<'_>) {
    let items = &editor.document.items;
    let Some(item) = editor.item() else { return };
    let mut path: Vec<_> = successors(Some(item), |at| items.get(*at)?.parent).collect();
    path.reverse();
    let mut chosen = None;
    ui.breadcrumb().children(|crumbs| {
        for (at, item) in path.into_iter().filter_map(|at| Some((at, items.get(at)?))) {
            let label = cut(&item.label, NAME);
            if Some(at) == editor.item() {
                crumbs.current(label);
            } else if crumbs.item(label).clicked() {
                chosen = Some(at);
            }
        }
    });
    if let Some(item) = chosen {
        editor.select_item(item);
    }
}

/// How many anomalies there are, as an icon and a number. The pointer and screen readers get words.
fn tally(ui: &mut Ui<'_>, icon: IconName, count: usize, noun: &str) {
    let words = counted(count, noun);
    let ((), tally) = ui.row().gap(3).children_with_response(|ui| {
        ui.icon(icon).size(14);
        ui.text(count).aria_label(&words);
    });
    ui.tooltip(&tally, format_args!("{words}. {PARTIAL}"));
}

/// The color of the worst anomaly of a row.
fn color(theme: &Theme, document: &Document, row: Row) -> Color {
    match document.anomalies(row).map(|(_, d)| d.severity).min() {
        None => theme.foreground,
        Some(Severity::Error) => theme.danger,
        Some(Severity::Warning) => theme.warning,
    }
}

pub fn cut(label: &str, length: usize) -> Cow<'_, str> {
    match label.char_indices().nth(length) {
        None => label.into(),
        Some((end, _)) => format!("{}…", label.get(..end).unwrap_or(label).trim_end()).into(),
    }
}

pub fn counted(count: usize, noun: &str) -> String {
    let plural = if count > 1 { "s" } else { "" };
    format!("{count} {noun}{plural}")
}

fn meaning(about: &Description, value: &str) -> Option<&'static str> {
    let at = about.allowed_values.iter().position(|allowed| *allowed == value)?;
    about.meanings.get(at).copied()
}

/// Names the deletion of a block, with what goes with it.
pub fn removal(document: &Document, lines: &RangeInclusive<usize>) -> String {
    let count = counted(lines.clone().count(), "ligne");
    match document.employees(lines) {
        0 => format!("Supprimer le bloc ({count})"),
        employees => format!("Supprimer le bloc ({count}, {})", counted(employees, "salarié")),
    }
}
