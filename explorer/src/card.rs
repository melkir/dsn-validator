//! The card: what the norm says of the selected row, what is wrong with it, and what can be
//! changed.
use crate::{
    document::{Addition, Record, Row},
    editor::{Editor, Seek},
    menu::Command,
    view::{NAME, WIDE, counted, cut, removal},
};
use cpui::{Color, IconName, Theme, Ui};
use dsn_validator::{Description, Diagnostic, Nature, Severity, Usage};
use std::collections::BTreeSet;

/// The space around the card, and inside it.
const MARGIN: f32 = 8.0;
const INSIDE: f32 = 16.0;
/// The space between it and the fields, whose scrollbar has some of its own.
const NEAR: f32 = 2.0;
/// How many allowed values it lists.
const VALUES: usize = 60;

/// What the user asks for.
enum Wish {
    /// Another value for a line, or another text if it is unreadable.
    Set(usize, String),
    Add(Addition),
    /// The number of another line to show.
    Go(usize),
}

/// As high as what it holds, if there is room.
pub fn card(editor: &mut Editor, ui: &mut Ui<'_>) {
    let width = if ui.window_size().0 >= WIDE { 300.0 } else { 240.0 };
    let room = ui.local("room", || f32::MAX);
    // Its border tells it from the pane, more than its background.
    let Theme { surface, foreground, .. } = ui.theme();
    let (background, border) = (surface.mix(foreground, 0.02), edge(ui));
    // It is lost if there is nothing to add.
    let sought = editor.seek.take_if(|seek| *seek == Seek::Addition).is_some();
    let around = ui.column().w(NEAR + width + MARGIN).h_fill().p(MARGIN).pl(NEAR);
    let (wish, around) = around.overflow_hidden().children_with_response(|ui| {
        let card = ui.scroll().w_fill().max_h(room).bg(background).border(1, border).rounded(16);
        card.p(INSIDE).gap(12).children(|ui| match editor.at {
            Row::Block(at) => block(editor, ui, at, sought),
            Row::Field(line) => field(editor, ui, line),
        })
    });
    match wish {
        Some(Wish::Set(line, value)) => editor.set([(line, value)]),
        Some(Wish::Add(addition)) => editor.add(addition),
        Some(Wish::Go(line)) => editor.select(Row::Field(line)),
        None => {}
    }
    let measured = around.rect().h - 2.0 * MARGIN;
    if measured > 0.0 && (measured - room).abs() > 0.5 {
        ui.local_mut("room", || measured, |room| *room = measured);
        ui.request_repaint();
    }
}

fn block(editor: &Editor, ui: &mut Ui<'_>, at: usize, sought: bool) -> Option<Wish> {
    let document = &editor.document;
    let section = document.section(at)?;
    ui.heading(section.name);
    ui.text(section.block).mono().text_sm().muted();
    let additions = document.additions(at);
    let mut wish = None;
    // The same block may be asked for by several rules.
    let mut offered = BTreeSet::new();
    for (_, d) in document.anomalies(Row::Block(at)) {
        let field = d.field.as_deref().filter(|_| d.block.is_none());
        alert(ui, d, field);
        let block = d.block.or(field.and_then(|field| field.get(..10)));
        let lacking = additions.iter().find(|addition| {
            // Another block of a kind that is there would not be what is missing.
            Some(addition.id) == field
                || Some(addition.id) == block && !document.holds(at, addition.id)
        });
        if let Some(addition) = lacking
            && offered.insert(addition.id)
        {
            let label = if Some(addition.id) == block {
                format!("Ajouter le bloc {}", brief(addition.name))
            } else {
                format!("Ajouter {}", addition.id)
            };
            if ui.button(label).small().clicked() {
                wish = Some(Wish::Add(addition.clone()));
            }
        }
        wish = compared(editor, ui, d).map(Wish::Go).or(wish);
    }
    if !additions.is_empty() {
        wish = choose(ui, additions, sought).map(Wish::Add).or(wish);
    }
    if let Some(lines) = document.whole(at) {
        let delete = ui.button(removal(document, &lines)).icon(IconName::Trash).small();
        delete.tooltip("Avec les blocs qu'il contient").action(Command::Delete);
    }
    wish
}

/// The box to search what can be added.
fn choose(ui: &mut Ui<'_>, additions: Vec<Addition>, sought: bool) -> Option<Addition> {
    let options = additions.iter().map(|Addition { id, name, .. }| {
        // The card already names the block of the fields.
        (*id, format!("{}  {name}", id.get(11..).unwrap_or(id)))
    });
    let (options, mut picked) = (options.collect::<Vec<_>>(), "");
    let label = "Ajouter une rubrique ou un bloc";
    let add = ui.combobox(&mut picked, &options).placeholder(format!("{label}…"));
    let add = add.w_fill().aria_label(label).response();
    if sought {
        ui.focus(&add);
    }
    additions.into_iter().find(|addition| add.changed() && addition.id == picked)
}

fn field(editor: &Editor, ui: &mut Ui<'_>, number: usize) -> Option<Wish> {
    let document = &editor.document;
    let line = match document.record(number) {
        Record::Field(line) => line,
        Record::Unreadable(text) => return repair(editor, ui, number, &text),
    };
    let about = document.norm.describe(&line.field);
    ui.row().w_fill().gap(6).items_start().children(|ui| {
        ui.column().fill().gap(12).children(|ui| {
            ui.heading(about.as_ref().map_or("Rubrique inconnue", |about| about.name));
            ui.text(&line.field).mono().text_sm().muted();
        });
        let delete = ui.button("Supprimer la ligne").icon(IconName::Trash).icon_only();
        delete.ghost().small().tooltip("Supprimer la ligne").action(Command::Delete);
    });
    let (mut wish, mut unexpected) = (None, false);
    for (_, d) in document.anomalies(Row::Field(number)) {
        let other = d.field.as_deref().filter(|field| *field != line.field);
        alert(ui, d, other);
        unexpected |= d.unexpected() && other.is_none();
        wish = compared(editor, ui, d).map(Wish::Go).or(wish);
    }
    if unexpected {
        ui.button("Supprimer cette ligne").small().action(Command::Delete);
    }
    if let Some(fix) = document.fixes.get(&number) {
        if ui.button(format_args!("Remplacer par {}", fix.value)).small().clicked() {
            wish = Some(Wish::Set(number, fix.value.clone()));
        }
        ui.text(fix.reason).text_sm().muted();
    }
    let set = |value| Wish::Set(number, value);
    let value = editor.coming(number).unwrap_or(&line.value);
    wish.or(about.and_then(|about| describe(ui, &about, value)).map(set))
}

/// What is wrong with a line that cannot be read, and what it seems to mean.
fn repair(editor: &Editor, ui: &mut Ui<'_>, number: usize, text: &str) -> Option<Wish> {
    ui.heading("Ligne illisible");
    ui.text(format_args!("Ligne {number}")).text_sm().muted();
    // The table may not have the room for all of it.
    ui.text(text).mono().text_sm();
    // Only the first one is among the anomalies.
    ui.text(
        "Une ligne s'écrit S10.G00.00.001,'valeur'. Le reste du fichier n'est pas contrôlé tant \
         qu'une ligne est illisible.",
    );
    let guess = editor.document.guess(text).filter(|text| {
        title(ui, "Correction proposée");
        ui.text(text).mono().text_sm();
        ui.button("Remplacer la ligne").small().clicked()
    });
    let delete = ui.button("Supprimer la ligne").icon(IconName::Trash).small();
    delete.action(Command::Delete);
    guess.map(|text| Wish::Set(number, text))
}

/// Links to the other values that the rule of an anomaly compares. Returns the line chosen.
fn compared(editor: &Editor, ui: &mut Ui<'_>, d: &Diagnostic) -> Option<usize> {
    let document = &editor.document;
    let mut chosen = None;
    for number in document.compared(d) {
        let Some(line) = document.line(number) else { continue };
        let about = document.norm.describe(&line.field);
        // The same value elsewhere is better told by whose it is.
        let other =
            document.item_of(Row::Field(number)).filter(|item| Some(*item) != editor.item());
        let other = other.and_then(|item| document.items.get(item)).map(|item| &item.label);
        ui.column().w_fill().gap(4).children(|ui| {
            ui.text(about.map_or("", |about| about.name)).text_sm().muted();
            let what = cut(other.unwrap_or(&line.value), NAME);
            if ui.button(format_args!("{what}, ligne {number}")).small().clicked() {
                chosen = Some(number);
            }
        });
    }
    chosen
}

/// What is wrong, and with which field if it is not that of the row.
fn alert(ui: &mut Ui<'_>, d: &Diagnostic, field: Option<&str>) {
    let title = field.map_or(d.code.clone(), |field| format!("{} {field}", d.code));
    let alert = ui.alert(&d.message).title(title);
    match d.severity {
        Severity::Error => alert.danger(),
        Severity::Warning => alert.warning(),
    };
}

/// What the norm says of a field. Returns the value picked among those allowed.
fn describe(ui: &mut Ui<'_>, about: &Description, value: &str) -> Option<String> {
    let usage = match about.default_usage {
        Usage::Mandatory => "Obligatoire",
        Usage::Conditional => "Conditionnelle",
        Usage::Optional => "Facultative",
        Usage::Forbidden => "Interdite",
    };
    let nature = match about.nature {
        Nature::Text => "Texte",
        Nature::Numeric => "Nombre",
        Nature::Date => "Date",
        Nature::Enumeration => "Liste de valeurs",
        Nature::ExternalReferential => "Table de référence",
    };
    let length = match (about.min_length, about.max_length) {
        (min, max) if min == max => format!("{min}"),
        (min, max) => format!("{min} à {max}"),
    };
    ui.description_list().children(|list| {
        list.item("Bloc").text(about.block_name);
        list.item("Présence").text(usage);
        list.item("Type").text(nature);
        list.item("Longueur").text(length);
    });
    let mut picked = value;
    if !about.allowed_values.is_empty() {
        title(ui, "Valeurs possibles");
        ui.column().w_fill().gap(6).children(|ui| {
            for (allowed, text) in about.allowed_values.iter().zip(about.meanings).take(VALUES) {
                option(ui, &mut picked, allowed, text);
            }
        });
        let more = about.allowed_values.len().saturating_sub(VALUES);
        if more > 0 {
            ui.text(format_args!("et {}", counted(more, "autre"))).text_sm().muted();
        }
    }
    if !about.rules.is_empty() {
        title(ui, "Contrôles");
        for rule in &about.rules {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text(rule.code).mono().text_sm();
                ui.text(rule.message).text_sm().muted();
            });
        }
    }
    (picked != value).then(|| picked.into())
}

/// An allowed value and what it means, on several lines if needed, which the text of a radio
/// button cannot do. A click on either picks it.
fn option<'v>(ui: &mut Ui<'_>, picked: &mut &'v str, value: &'v str, text: &str) {
    let row = ui.row().w_fill().gap(8).items_start().tabular_nums(true);
    let ((), row) = row.children_with_response(|ui| {
        ui.radio(picked, value, value).aria_label(format_args!("{value} {text}"));
        ui.column().fill().children(|ui| {
            ui.text(text).muted();
        });
    });
    if row.clicked() {
        *picked = value;
    }
}

/// The title of a part of the card, under a line from side to side.
fn title(ui: &mut Ui<'_>, title: &str) {
    let color = edge(ui);
    ui.row().w_fill().h(1).mx(-INSIDE).bg(color).children(|_| {});
    ui.text(title).font_bold();
}

/// The color of the border of the card, and of the lines inside.
fn edge(ui: &Ui<'_>) -> Color {
    let theme = ui.theme();
    theme.surface.mix(theme.foreground, 0.12)
}

/// The name of a block without what explains it.
fn brief(name: &str) -> std::borrow::Cow<'_, str> {
    const LENGTH: usize = 24;
    cut(name.split_once(" (").map_or(name, |(name, _)| name), LENGTH)
}
