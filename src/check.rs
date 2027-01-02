//! Checks a declaration file against the norm.
use crate::{
    eval::{Scope, Skipped},
    input::{self, Field, File, LARGEST, Texts, is_utf8},
    java::Verdict,
    norm::{Active, Block, Blocks, Edition, Id, NORMS, Norm, Operand, Path, Test, Usage, ids},
    report::{Anomaly, Diagnostic, Obstacle, Outcome, Report, Severity},
    tree::{At, Tree},
};
use std::{collections::HashSet, iter::successors};

/// The block that holds every declaration, the one that starts each of them, and the last one.
const HEADER: Option<Id> = Some(ids::S10_G00_00);
pub(crate) const DECLARATION: Option<Id> = Some(ids::S20_G00_05);
pub(crate) const TRAILER: Option<Id> = Some(ids::S90_G00_90);

impl Path {
    /// The occurrences, from the block that runs the rule.
    fn all<'a>(self, tree: &'a Tree<'_>, owner: At) -> &'a [At] {
        tree.find(owner, self.up, self.id)
    }

    fn first(self, tree: &Tree<'_>, owner: At) -> Option<At> {
        self.all(tree, owner).first().copied()
    }
}

impl Norm {
    /// Check a file. Birth dates depend on the current year.
    pub fn check(&self, input: &[u8], year: i32) -> Report {
        if input.len() > LARGEST {
            return Report::not_checked(self.edition, Obstacle::TooLarge);
        }
        let report = Report::started(self.edition, is_utf8(input));
        let mut checker =
            Checker { norm: self, year, report, ran: vec![Ran::default(); NORMS.rules.len()] };
        match File::parse(self, input) {
            _ if input.is_empty() => checker.add(&Anomaly::EmptyFile, None, Some(1)),
            Err(line) => checker.add(&Anomaly::Malformed, None, Some(line)),
            Ok(file) => match self.obstacle(&file) {
                Some(obstacle) => return Report::not_checked(self.edition, obstacle),
                None => checker.file(file),
            },
        }
        let Checker { mut report, .. } = checker;
        report.diagnostics.sort_by_key(|diagnostic| diagnostic.line);
        if report.diagnostics.iter().any(|d| d.severity == Severity::Error) {
            report.outcome = Outcome::Errors;
        }
        report
    }

    fn obstacle(&self, file: &File<'_>) -> Option<Obstacle> {
        let fields = file.fields.iter().filter(|field| field.id == Some(ids::S10_G00_00_006));
        let versions: Vec<_> = fields.map(|field| file.texts.value(field)).collect();
        match versions[..] {
            [] => None,
            [version] => (version != self.edition.name()).then_some(Obstacle::UnknownNorm),
            _ => Some(Obstacle::Joined),
        }
    }
}

struct Checker<'a> {
    norm: &'a Norm,
    year: i32,
    report: Report,
    /// By number.
    ran: Vec<Ran>,
}

/// Whether a rule gave a verdict somewhere, and whether it could not somewhere.
#[derive(Clone, Copy, Default)]
struct Ran {
    checked: Option<&'static str>,
    skipped: Option<&'static str>,
}

impl Checker<'_> {
    fn add(&mut self, anomaly: &Anomaly<'_>, field: Option<&str>, line: Option<usize>) {
        let (code, message) = anomaly.describe();
        let id = field.and_then(|field| self.norm.id(field));
        self.report.diagnostics.push(Diagnostic {
            code: code.into(),
            severity: anomaly.severity(),
            line,
            field: field.map(Into::into),
            name: id.and_then(|id| self.norm.field(id)).map(|spec| spec.name.into()),
            message: message.into(),
            block: if let Anomaly::MissingBlock(block) = anomaly {
                Some(block.id.name())
            } else {
                None
            },
        });
    }

    fn at(&mut self, anomaly: &Anomaly<'_>, texts: &Texts<'_>, field: &Field) {
        self.add(anomaly, Some(texts.id(field)), Some(field.line()));
    }

    fn file(&mut self, mut file: File<'_>) {
        self.recognize(&mut file);
        self.attach(&mut file);
        let tree = Tree::new(self.norm, file);
        let base = &self.norm.base;
        for block in base.iter().filter(|block| block.parent.is_none()) {
            if tree.all(block.id).len() < block.min {
                self.add(&Anomaly::MissingBlock(block), None, None);
            }
        }
        // DSN-Val checks a declaration of unknown kind as the next one that it knows.
        let declarations = tree.all(ids::S20_G00_05).iter().rev();
        let profiles = declarations.scan(None, |next, start| {
            *next = self.norm.profile(tree.texts(), tree.block(*start)).or(*next);
            Some(next.unwrap_or(base))
        });
        // The last one comes first, so that each declaration takes its own from the end.
        let mut profiles: Vec<_> = profiles.collect();
        let mut blocks = base;
        for start in tree.blocks() {
            // Only the declarations have a parent and children in a profile.
            if tree.kind(start) == DECLARATION {
                blocks = profiles.pop().unwrap_or(base);
            } else if tree.above(start, ids::S20_G00_05).is_none() {
                blocks = base;
            }
            self.block(&tree, start, blocks);
        }
        self.report.checked.extend(Anomaly::CHECKED);
        self.report.checked.extend(self.ran.iter().filter_map(|ran| ran.checked));
        self.report.skipped.extend(self.ran.iter().filter_map(|ran| ran.skipped));
    }

    /// Drop what follows the header of a declaration of unknown kind.
    fn recognize(&mut self, File { fields, texts, .. }: &mut File<'_>) {
        let mut kept = Vec::new();
        let (mut rooted, mut inside) = (false, false);
        for block in input::blocks(fields) {
            let Some(first) = block.first() else { continue };
            let id = texts.block(first);
            rooted |= id == HEADER;
            if rooted && id == DECLARATION {
                inside = self.norm.profile(texts, block).is_none();
                if inside {
                    self.at(&Anomaly::UnknownDeclaration, texts, first);
                }
            }
            // The totals close the file. What follows is detached, whatever its kind.
            rooted &= id != TRAILER;
            inside &= rooted;
            kept.extend(block.iter().map(|_| !inside || id == DECLARATION));
        }
        let mut kept = kept.into_iter();
        fields.retain(|_| kept.next() == Some(true));
    }

    /// Set aside the blocks that have no place under the open ones. DSN-Val
    /// reports the last block of each group and ignores all of their fields.
    fn attach(&mut self, File { fields, texts, .. }: &mut File<'_>) {
        // The file, then the blocks that hold the current one.
        let mut open = vec![None];
        let mut detached: Vec<(Option<Id>, &str, usize)> = Vec::new();
        fields.retain(|field| {
            let name = texts.id(field);
            let Some(block) = field.id.and_then(|id| self.norm.base.get(id.block())) else {
                self.at(&Anomaly::UnknownField, texts, field);
                return false;
            };
            if field.opens {
                let place = open.iter().rposition(|open| *open == block.parent);
                let above = detached.iter().rposition(|(id, ..)| *id == block.parent);
                if let (None, Some(above)) = (place, above) {
                    detached.truncate(above + 1);
                } else if let Some((_, name, line)) = detached.last().copied() {
                    self.add(&Anomaly::Detached, Some(name), Some(line));
                    detached.clear();
                }
                if let Some(place) = place {
                    open.truncate(place + 1);
                    open.push(Some(block.id));
                } else {
                    detached.push((Some(block.id), name, field.line()));
                }
            }
            detached.is_empty()
        });
        if let Some((_, name, line)) = detached.last() {
            self.add(&Anomaly::Detached, Some(name), Some(*line));
        }
        for field in fields {
            for _ in 0..field.untidy {
                self.at(&Anomaly::Spaces, texts, field);
            }
            // DSN-Val measures the value before it removes control characters.
            if !field.emptied() && !(1..=256).contains(&texts.value(field).chars().count()) {
                self.at(&Anomaly::Size, texts, field);
            }
        }
    }

    fn block(&mut self, tree: &Tree<'_>, start: At, blocks: &Blocks) {
        let Some(block) = tree.kind(start).and_then(|id| blocks.get(id)) else { return };
        let parent = tree.parent(start);
        let held = |at: At| tree.kind(at).and_then(|id| blocks.get(id));
        let forbidden = |at: At| held(at).is_some_and(|block| block.forbidden);
        // What a forbidden block above silences: excess blocks, and missing content.
        let (covered, complete) = match self.norm.edition {
            Edition::P26V01 => (block.forbidden && parent.is_some_and(forbidden), !block.forbidden),
            Edition::P27V01 => {
                let below = successors(parent, |at| tree.parent(*at)).any(forbidden);
                (below, !below && !block.forbidden)
            }
        };
        let (field, line) = (Some(tree.id(start)), Some(tree.line(start)));
        // DSN-Val reports the first excess block of each kind.
        let siblings = parent.map_or(tree.all(block.id), |parent| tree.within(parent, block.id));
        if block.max.and_then(|max| siblings.get(max)) == Some(&start) && !covered {
            self.add(&Anomaly::ExcessBlock(block), field, line);
        }
        // It also reports the first misplaced block under each parent.
        let order = |at: At| held(at).map(|block| block.order);
        let mut pairs = tree.children(start).zip(tree.children(start).skip(1));
        if let Some((_, wrong)) = pairs.find(|(left, right)| order(*left) > order(*right)) {
            self.add(&Anomaly::Order, Some(tree.id(wrong)), Some(tree.line(wrong)));
        }
        let children = block.children.iter().filter(|_| complete);
        for child in children.filter_map(|id| blocks.get(*id)) {
            if tree.within(start, child.id).len() < child.min {
                self.add(&Anomaly::MissingBlock(child), field, line);
            }
        }
        self.fields(tree, start, block, complete);
        for active in block.rules.iter().filter(|_| !block.forbidden) {
            self.rule(tree, start, *active);
        }
    }

    /// Check the fields, which must all be there if the block is `complete`.
    fn fields(&mut self, tree: &Tree<'_>, start: At, block: &Block, complete: bool) {
        // The norm and a block list their fields in the same order.
        let texts = tree.texts();
        let mut own = tree.block(start).iter().peekable();
        for spec in &block.fields {
            let Some(field) = own.next_if(|field| field.id == Some(spec.id)) else {
                if complete && spec.usage == Usage::Mandatory {
                    self.add(&Anomaly::Mandatory, Some(spec.id.name()), Some(tree.line(start)));
                }
                continue;
            };
            if spec.usage == Usage::Forbidden {
                self.at(&Anomaly::Forbidden, texts, field);
            }
            let value = texts.value(field);
            if !value.is_empty() && !self.norm.allowed.get().is_match(value) {
                self.at(&Anomaly::Characters, texts, field);
            }
            for anomaly in spec.format.get().anomalies(value) {
                self.at(&anomaly, texts, field);
            }
        }
    }

    fn rule(&mut self, tree: &Tree<'_>, owner: At, active: Active) {
        let rule = active.rule.get();
        let subject = rule.subject.first(tree, owner);
        if active.if_absent && subject.is_some() {
            return;
        }
        let verdict = match &rule.test {
            Test::Compiled { function, operands } => {
                let scope = Scope { tree, tables: &self.norm.tables, root: owner, year: self.year };
                let unusable = |operand| self.unusable(tree, owner, subject, operand);
                match ids::FUNCTIONS.get(*function).map_or(Err(Skipped), |run| run(&scope)) {
                    Ok(true) => Verdict::Pass,
                    // DSN-Val stays silent when a field that the rule names has
                    // no usable value, even if the result did not depend on it.
                    Ok(false) if !operands.iter().any(unusable) => {
                        let place = || rule.fallback.first(tree, owner);
                        Verdict::Fail(subject.or_else(place).unwrap_or(owner))
                    }
                    Ok(false) | Err(Skipped) => Verdict::Skip,
                }
            }
            Test::Unique => {
                let mut seen = HashSet::new();
                let mut values = rule.subject.all(tree, owner).iter();
                let repeated = values.find(|at| !seen.insert(tree.text(**at)));
                repeated.map_or(Verdict::Pass, |at| Verdict::Fail(*at))
            }
            Test::Native(native) => native.test(tree, owner),
        };
        if let Some(ran) = self.ran.get_mut(usize::from(active.rule.0)) {
            match verdict {
                Verdict::Skip => ran.skipped = Some(rule.text.code),
                Verdict::Pass | Verdict::Fail(_) | Verdict::Unplaced => {
                    ran.checked = Some(rule.text.code);
                }
            }
        }
        let failed = Anomaly::Rule(&rule.text);
        match verdict {
            Verdict::Pass | Verdict::Skip => (),
            Verdict::Fail(at) => {
                self.add(&failed, Some(rule.subject.id.name()), Some(tree.line(at)));
            }
            Verdict::Unplaced => self.add(&failed, None, None),
        }
    }

    /// Whether a field that a rule names has a value that DSN-Val forgets.
    fn unusable(&self, tree: &Tree<'_>, owner: At, subject: Option<At>, operand: &Operand) -> bool {
        let (id, at) = match operand {
            Operand::Single(path) => (path.id, path.first(tree, owner)),
            Operand::BesideSubject(id) => {
                (*id, subject.and_then(|subject| tree.first(tree.start(subject), *id)))
            }
        };
        let format = self.norm.field(id).map(|spec| spec.format.get());
        at.zip(format).is_some_and(|(at, format)| format.unusable(tree.text(at)))
    }
}
