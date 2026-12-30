//! A declaration to browse, which never changes: an edit makes another one.
use dsn_validator::{Action, Diagnostic, Edit, Line, Norm, Report, Section, Severity};
use std::{
    collections::{BTreeMap, BTreeSet},
    iter::successors,
    ops::{Range, RangeInclusive},
    path::{Path, absolute},
    sync::Arc,
};

/// What the list on the left names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    File,
    Declaration,
    Establishment,
    Employee,
}

/// An employee, or another part of the file with a name of its own.
#[derive(Debug)]
pub struct Item {
    pub kind: Kind,
    pub label: String,
    /// What tells it from another with the same label.
    pub detail: String,
    /// The item that holds it.
    pub parent: Option<usize>,
    /// Its first line.
    pub line: usize,
    /// How many anomalies it has, without those of the items that it holds.
    pub errors: usize,
    pub warnings: usize,
}

/// A row of an item, and where an anomaly is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Row {
    /// The position of a section.
    Block(usize),
    /// The number of a line.
    Field(usize),
}

/// What a line holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Field(Line),
    /// Nothing in the file is checked while there is such a line.
    Unreadable(String),
}

/// The only possible correction of a line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fix {
    pub value: String,
    pub reason: &'static str,
}

/// A field or a block that a section could also have. It comes empty.
#[derive(Clone, Debug, PartialEq)]
pub struct Addition {
    pub id: &'static str,
    pub name: &'static str,
    /// Its first line.
    pub line: usize,
    pub edits: Vec<Edit>,
}

pub struct Document {
    /// Shared with the changes that can be undone.
    pub bytes: Arc<Vec<u8>>,
    /// Where each line starts.
    starts: Vec<usize>,
    sections: Vec<Section>,
    /// The item of each section.
    owners: Vec<usize>,
    pub items: Vec<Item>,
    pub norm: &'static Norm,
    year: i32,
    pub report: Report,
    /// The corrections that need no choice, by line.
    pub fixes: BTreeMap<usize, Fix>,
}

impl Document {
    pub fn new(bytes: Arc<Vec<u8>>, year: i32) -> Self {
        let report = Norm::of(&bytes).check(&bytes, year);
        Self::checked(bytes, report, year)
    }

    fn checked(bytes: Arc<Vec<u8>>, report: Report, year: i32) -> Self {
        let norm = Norm::of(&bytes);
        let fixes = norm.suggestions(&bytes, &report.diagnostics, year).into_iter();
        let fixes = fixes.filter_map(|change| {
            // Every character comes from the file or from the norm.
            let after = change.after?.chars().map(u8::try_from).collect::<Result<Vec<_>, _>>();
            let value = Line::read(&after.ok()?)?.value;
            Some((change.line, Fix { value, reason: change.reason? }))
        });
        let ends = bytes.iter().enumerate().filter(|(_, byte)| **byte == b'\n');
        let starts = [0].into_iter().chain(ends.map(|(at, _)| at + 1));
        let mut document = Self {
            starts: starts.filter(|start| *start < bytes.len()).collect(),
            sections: norm.outline(&bytes),
            owners: Vec::new(),
            items: Vec::new(),
            fixes: fixes.collect(),
            norm,
            year,
            report,
            bytes,
        };
        document.list();
        document
    }

    /// Another version of the same file.
    pub fn with(&self, bytes: Arc<Vec<u8>>) -> Self {
        Self::new(bytes, self.year)
    }

    /// The declaration after some edits, which are refused together.
    pub fn edit(&self, edits: &[Edit]) -> Result<Self, String> {
        let done = self.norm.revise(&self.bytes, self.report.clone(), edits, self.year);
        let done = done.map_err(|error| error.to_string())?;
        let report = done.corrected().clone();
        let bytes = Arc::new(done.output);
        Ok(if Norm::of(&bytes).edition() == self.norm.edition() {
            Self::checked(bytes, report, self.year)
        } else {
            self.with(bytes)
        })
    }

    /// Name the items, and give them every section and anomaly.
    fn list(&mut self) {
        for section in &self.sections {
            let above = section.parent.and_then(|parent| self.owners.get(parent).copied());
            let kind = match section.block {
                "S10.G00.00" => Kind::File,
                "S20.G00.05" => Kind::Declaration,
                "S21.G00.11" => Kind::Establishment,
                "S21.G00.30" => Kind::Employee,
                // A misplaced block stays with what comes before it, and the totals at the end
                // belong to the file.
                block => {
                    let last = self.items.len().saturating_sub(1);
                    let last = if block.starts_with("S90") { 0 } else { last };
                    self.owners.push(above.unwrap_or(last));
                    continue;
                }
            };
            let (label, detail) = self.name(kind, section);
            self.owners.push(self.items.len());
            let (line, errors, warnings) = (*section.lines.start(), 0, 0);
            self.items.push(Item { kind, label, detail, parent: above, line, errors, warnings });
        }
        for d in &self.report.diagnostics {
            let item = d.line.and_then(|line| self.item_of(Row::Field(line))).unwrap_or_default();
            match (self.items.get_mut(item), d.severity) {
                (Some(item), Severity::Error) => item.errors += 1,
                (Some(item), Severity::Warning) => item.warnings += 1,
                (None, _) => {}
            }
        }
    }

    /// The label and the detail of an item.
    fn name(&self, kind: Kind, section: &Section) -> (String, String) {
        let value = |number: &str| {
            let mut lines = section.lines.clone().filter_map(|line| self.line(line));
            let line = lines.find(|line| line.field.ends_with(number));
            line.map_or(String::new(), |line| line.value)
        };
        let (label, detail, unnamed) = match kind {
            Kind::File => (String::new(), value(".006"), "Envoi"),
            Kind::Declaration => {
                let month = value(".005");
                let month = month.get(2..4).zip(month.get(4..8));
                let label = month.map(|(month, year)| format!("Déclaration {month}/{year}"));
                (label.unwrap_or_default(), String::new(), "Déclaration")
            }
            Kind::Establishment => {
                (format!("Établissement {}", value(".005")), value(".001"), "Établissement")
            }
            Kind::Employee => {
                (format!("{} {}", value(".002"), value(".004")), value(".001"), "Salarié sans nom")
            }
        };
        let label = label.trim();
        (if label.is_empty() { unnamed } else { label }.into(), detail)
    }

    pub fn lines(&self) -> usize {
        self.starts.len()
    }

    fn bytes_of(&self, lines: &RangeInclusive<usize>) -> Option<&[u8]> {
        let start = *self.starts.get(lines.start().checked_sub(1)?)?;
        let end = self.starts.get(*lines.end()).copied().unwrap_or(self.bytes.len());
        self.bytes.get(start..end)
    }

    /// Lines are read when they are shown: copies of a whole file would be larger than it.
    pub fn record(&self, number: usize) -> Record {
        let bytes = self.bytes_of(&(number..=number)).unwrap_or_default();
        Line::read(bytes).map_or_else(
            || {
                let text: String = bytes.iter().copied().map(char::from).collect();
                Record::Unreadable(text.trim_end_matches(['\r', '\n']).into())
            },
            Record::Field,
        )
    }

    pub fn line(&self, number: usize) -> Option<Line> {
        Line::read(self.bytes_of(&(number..=number))?)
    }

    pub fn section(&self, at: usize) -> Option<&Section> {
        self.sections.get(at)
    }

    /// The sections of a section: itself, then all that it holds.
    fn within(&self, at: usize) -> Range<usize> {
        let below = self.sections.get(at + 1..).unwrap_or_default().iter();
        let held = |section: &&Section| section.parent.is_some_and(|parent| parent >= at);
        at..at + 1 + below.take_while(held).count()
    }

    /// The lines of a section and of all that it holds.
    pub fn whole(&self, at: usize) -> Option<RangeInclusive<usize>> {
        let last = self.sections.get(self.within(at).end - 1)?;
        Some(*self.sections.get(at)?.lines.start()..=*last.lines.end())
    }

    /// How many employees are in some lines.
    pub fn employees(&self, lines: &RangeInclusive<usize>) -> usize {
        let employees = self.items.iter().filter(|item| item.kind == Kind::Employee);
        employees.filter(|item| lines.contains(&item.line)).count()
    }

    /// Whether a section directly holds a block.
    pub fn holds(&self, at: usize, block: &str) -> bool {
        let below = self.sections.get(self.within(at)).unwrap_or_default();
        below.iter().any(|below| below.parent == Some(at) && below.block == block)
    }

    /// The section of a row.
    pub fn block_of(&self, row: Row) -> Option<usize> {
        match row {
            Row::Block(at) => Some(at),
            Row::Field(line) => {
                let sections = &self.sections;
                sections.partition_point(|section| *section.lines.start() <= line).checked_sub(1)
            }
        }
    }

    pub fn item_of(&self, row: Row) -> Option<usize> {
        self.owners.get(self.block_of(row)?).copied()
    }

    /// The blocks and fields of an item.
    pub fn rows(&self, item: usize) -> Vec<Row> {
        let sections = self.sections.iter().zip(&self.owners).enumerate();
        let sections = sections.filter(|(_, (_, owner))| **owner == item);
        let rows = sections.flat_map(|(at, (section, _))| {
            [Row::Block(at)].into_iter().chain(section.lines.clone().map(Row::Field))
        });
        rows.collect()
    }

    /// Where an anomaly is. What a block lacks is reported on its first line, whose own field
    /// may be correct.
    pub fn place(&self, d: &Diagnostic) -> Option<Row> {
        let line = d.line?;
        let at = self.block_of(Row::Field(line))?;
        let opens = *self.sections.get(at)?.lines.start() == line;
        let own = self.line(line).map(|line| line.field);
        let lacks = opens && own.is_some() && (d.block.is_some() || d.field != own);
        Some(if lacks { Row::Block(at) } else { Row::Field(line) })
    }

    /// The anomalies of a row, with their positions among all of them.
    pub fn anomalies(&self, row: Row) -> impl Iterator<Item = (usize, &Diagnostic)> {
        let line = match row {
            Row::Block(at) => self.sections.get(at).map(|section| *section.lines.start()),
            Row::Field(line) => Some(line),
        };
        let all = &self.report.diagnostics;
        let from = all.partition_point(|d| d.line < line);
        let found = all.iter().enumerate().skip(from).take_while(move |(_, d)| d.line == line);
        found.filter(move |(_, d)| self.place(d) == Some(row))
    }

    /// The only possible correction of an anomaly.
    pub fn fix(&self, d: &Diagnostic) -> Option<(usize, &Fix)> {
        let line = d.line.filter(|_| d.fixable())?;
        // The line may also have an anomaly that is about a missing field.
        let own = self.place(d) == Some(Row::Field(line));
        self.fixes.get(&line).filter(|_| own).map(|fix| (line, fix))
    }

    /// The first line that cannot be read.
    pub fn unreadable(&self) -> Option<usize> {
        let mut lines = self.report.diagnostics.iter().filter_map(|d| d.line);
        lines.find(|line| self.line(*line).is_none())
    }

    /// What an unreadable line seems to mean: a known field, then a value.
    pub fn guess(&self, text: &str) -> Option<String> {
        const FIELD: usize = "S00.G00.00.000".len();
        let (field, value) = text.trim_start().split_at_checked(FIELD)?;
        let field = field.to_ascii_uppercase();
        self.norm.describe(&field)?;
        let around = |c: char| c.is_whitespace() || c.is_control() || "'\"`´,;:=".contains(c);
        let value = value.trim_matches(around);
        (!value.is_empty()).then(|| format!("{field},'{value}'"))
    }

    /// What a section could also have: its fields, then the blocks for which there is room.
    pub fn additions(&self, at: usize) -> Vec<Addition> {
        let Some((section, whole)) = self.sections.get(at).zip(self.whole(at)) else {
            return Vec::new();
        };
        let near = *section.lines.start();
        let present = section.lines.clone().filter_map(|line| Some((self.line(line)?.field, line)));
        let present: BTreeMap<_, _> = present.collect();
        let fields = self.norm.fields(section.block);
        let fields = fields.filter(|(id, _)| !present.contains_key(*id)).map(|(id, name)| {
            let line = present.iter().find(|(field, _)| ***field > *id);
            let line = line.map_or(*section.lines.end() + 1, |(_, line)| *line);
            let action = Action::Insert { value: String::new() };
            let edits = vec![Edit { line: near, field: Some(id.into()), action }];
            Addition { id, name, line, edits }
        });
        let above = |at: &usize| self.sections.get(*at)?.parent;
        let mut above = successors(Some(at), above).filter_map(|at| self.sections.get(at));
        let header = above.find(|section| section.block == "S20.G00.05");
        let header = header.and_then(|header| self.bytes_of(&header.lines)).unwrap_or_default();
        let blocks = self.norm.children(header, Some(section.block));
        let order: BTreeMap<_, _> = blocks.iter().map(|block| block.id).zip(0..).collect();
        let held: Vec<_> = self.sections.get(self.within(at)).unwrap_or_default().iter().collect();
        let held: Vec<_> = held.into_iter().filter(|below| below.parent == Some(at)).collect();
        let blocks = blocks.iter().filter(|block| {
            let count = held.iter().filter(|below| below.block == block.id).count();
            block.max.is_none_or(|max| count < max)
        });
        let blocks = blocks.map(|block| {
            // After those of its kind.
            let next = held.iter().find(|below| order.get(below.block) > order.get(block.id));
            let line = next.map_or(*whole.end() + 1, |next| *next.lines.start());
            let edits = block.fields.iter().map(|field| Edit {
                line: line - 1,
                field: Some((*field).into()),
                action: Action::Append { value: String::new() },
            });
            Addition { id: block.id, name: block.name, line, edits: edits.collect() }
        });
        fields.chain(blocks).collect()
    }

    /// The other lines that the rule of an anomaly compares, such as a number and a birth date,
    /// or the line that this one repeats.
    pub fn compared(&self, d: &Diagnostic) -> Vec<usize> {
        // More than this and the links would tell nothing.
        const MANY: usize = 8;
        let Some((line, field)) = d.line.zip(d.field.as_deref()) else { return Vec::new() };
        if self.norm.unique(&d.code) {
            let own = self.bytes_of(&(line..=line));
            let twin = (1..line).rev().find(|above| self.bytes_of(&(*above..=*above)) == own);
            return twin.into_iter().collect();
        }
        let rules = self.norm.describe(field).into_iter().flat_map(|about| about.rules);
        let mut rules = rules.filter(|rule| rule.code == d.code && rule.fields.len() <= MANY);
        let fields = rules.next().map_or(&[][..], |rule| rule.fields).iter();
        fields.filter(|other| **other != field).filter_map(|id| self.nearest(line, id)).collect()
    }

    /// The only line with a field in the block of a line and those below, or else in the block
    /// above and those below it, and so on. Nothing if several are as near.
    fn nearest(&self, line: usize, field: &str) -> Option<usize> {
        let above = |at: &usize| self.sections.get(*at)?.parent;
        let found = successors(self.block_of(Row::Field(line)), above).find_map(|at| {
            let sections = self.sections.get(self.within(at))?.iter();
            let sections = sections.filter(|section| field.starts_with(section.block));
            let lines = sections.flat_map(|section| section.lines.clone());
            let is = |line: &usize| self.line(*line).is_some_and(|line| line.field == field);
            let lines: Vec<_> = lines.filter(is).take(2).collect();
            (!lines.is_empty()).then_some(lines)
        })?;
        let [line] = found[..] else { return None };
        Some(line)
    }

    /// The items whose name or number holds the text or, without one, those that no closed item
    /// holds.
    pub fn search(&self, query: &str, scope: Scope, closed: &BTreeSet<usize>) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let holds = |text: &str| text.to_lowercase().contains(&query);
        let shown = |item: &Item| match scope {
            Scope::Anomalies if item.errors + item.warnings == 0 => false,
            Scope::All if query.is_empty() => item.parent.is_none_or(|at| !closed.contains(&at)),
            Scope::All | Scope::Anomalies => holds(&item.label) || holds(&item.detail),
        };
        let items = self.items.iter().enumerate();
        items.filter(|(_, item)| shown(item)).map(|(at, _)| at).collect()
    }
}

/// What to ask an assistant that can open the file, for some of the anomalies. It says where
/// they are, never what the declaration says.
pub fn request(path: &Path, anomalies: &[&Diagnostic]) -> String {
    // The assistant may work in another folder.
    let path = absolute(path).unwrap_or_else(|_| path.into());
    let lines = anomalies.iter().map(|d| {
        let line = d.line.map_or("Fichier".into(), |line| format!("Ligne {line}"));
        let field = d.field.as_ref().map_or(String::new(), |field| format!(", {field}"));
        let name = d.name.as_ref().map_or(String::new(), |name| format!(" ({name})"));
        format!("\n- {line}{field}{name}, {} : {}", d.code, d.message.replace('\n', " "))
    });
    format!(
        "Corrige ces anomalies de {} avec les outils MCP dsn, ou sinon avec les commandes \
         dsn check et dsn edit. N'invente aucune valeur : demande-moi celles qui manquent.\n\
         {}\n",
        path.display(),
        lines.collect::<String>()
    )
}

/// Which items to list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    All,
    Anomalies,
}
