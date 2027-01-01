//! Checks a declaration file against the norm.
use crate::{
    eval::{Scope, Skipped},
    id::id,
    input::{self, Field, is_utf8, parse},
    java::Verdict,
    norm::{
        Active, Block, Blocks, DECLARATION, Edition, Norm, Operand, RULE_COUNT, Test, Usage,
        block_of,
    },
    report::{Anomaly, Diagnostic, Obstacle, Outcome, Report, Severity},
    tree::Tree,
};
use std::{collections::HashSet, iter::successors};

/// The block that holds every declaration.
pub(crate) const HEADER: &str = "S10.G00.00";
pub(crate) const TRAILER: &str = "S90.G00.90";
/// The parent of the first and last blocks of a file.
pub(crate) const ROOT: &str = "DSN";

impl Norm {
    /// Find where each block opens.
    pub(crate) fn open(&self, fields: &mut [Field<'_>]) {
        // A block begins when the block changes or the order of its fields
        // resets. Unknown fields do not end one.
        let mut previous = None;
        for field in fields.iter_mut() {
            let Some(number) = field.number.filter(|id| self.field(*id).is_some()) else {
                continue;
            };
            let follows = |(id, block)| block == field.block && id < number;
            field.opens = !previous.is_some_and(follows);
            previous = Some((number, field.block));
        }
    }

    /// Check a file. Birth dates depend on the current year.
    pub fn check(&self, input: &[u8], year: i32) -> Report {
        let report = Report::started(self.edition, is_utf8(input));
        let mut checker = Checker {
            norm: self,
            year,
            report,
            checked: [None; RULE_COUNT],
            skipped: [None; RULE_COUNT],
        };
        match parse(input) {
            _ if input.is_empty() => checker.add(Anomaly::EmptyFile, None, Some(1)),
            Err(line) => checker.add(Anomaly::Malformed, None, Some(line)),
            Ok(fields) => {
                let version = Some(id!("S10.G00.00.006"));
                let versions = fields.iter().filter(|field| field.number == version);
                let versions: Vec<_> = versions.map(|field| &*field.value).collect();
                let obstacle = match versions[..] {
                    [] => None,
                    [version] => (version != self.edition.name()).then_some(Obstacle::UnknownNorm),
                    _ => Some(Obstacle::Joined),
                };
                if let Some(obstacle) = obstacle {
                    return Report::not_checked(self.edition, obstacle);
                }
                checker.file(fields);
            }
        }
        let mut report = checker.report;
        report.checked.extend(checker.checked.into_iter().flatten());
        report.skipped.extend(checker.skipped.into_iter().flatten());
        report.diagnostics.sort_by_key(|diagnostic| diagnostic.line);
        if report.diagnostics.iter().any(|d| d.severity == Severity::Error) {
            report.outcome = Outcome::Errors;
        }
        report
    }
}

struct Checker<'a> {
    norm: &'a Norm,
    year: i32,
    report: Report,
    /// The codes of the rules that ran, and of those that could not.
    checked: [Option<&'static str>; RULE_COUNT],
    skipped: [Option<&'static str>; RULE_COUNT],
}

impl<'a> Checker<'a> {
    fn add(&mut self, anomaly: Anomaly, field: Option<&str>, line: Option<usize>) {
        let block = anomaly.block();
        let (code, message) = anomaly.describe();
        self.diagnose(code, Severity::Error, field, line, &message);
        if let Some(last) = self.report.diagnostics.last_mut() {
            last.block = block;
        }
    }

    fn at(&mut self, anomaly: Anomaly, field: &Field<'_>) {
        self.add(anomaly, Some(field.id), Some(field.line));
    }

    fn diagnose(
        &mut self,
        code: &str,
        severity: Severity,
        field: Option<&str>,
        line: Option<usize>,
        message: &str,
    ) {
        let spec = field.and_then(|field| self.norm.field(field));
        self.report.diagnostics.push(Diagnostic {
            code: code.into(),
            severity,
            line,
            field: field.map(Into::into),
            name: spec.map(|spec| spec.name.into()),
            message: message.into(),
            block: None,
        });
    }

    fn file(&mut self, mut fields: Vec<Field<'a>>) {
        self.norm.open(&mut fields);
        let fields = self.recognize(fields);
        let fields = self.attach(fields);
        let tree = Tree::new(self.norm.base, fields);
        self.report.checked.extend(Anomaly::CHECKED);
        for block in self.norm.base.iter().filter(|block| block.parent == ROOT) {
            if tree.all(block.id).len() < block.min {
                self.add(Anomaly::missing(block), None, None);
            }
        }
        let mut blocks = self.norm.base;
        let declaration = Some(id!(DECLARATION));
        for start in tree.blocks() {
            // Only the declarations have a parent and children in a profile.
            if tree.kind(start) == declaration {
                let profile = self.norm.profile(tree.block(start));
                blocks = profile.map_or(self.norm.base, |profile| profile.blocks);
            } else if tree.above(start, declaration).is_none() {
                blocks = self.norm.base;
            }
            self.block(&tree, start, blocks);
        }
    }

    /// Set aside the blocks that have no place under the open ones. DSN-Val
    /// reports the last block of each group and ignores all of their fields.
    fn attach(&mut self, mut fields: Vec<Field<'a>>) -> Vec<Field<'a>> {
        let mut open = vec![ROOT];
        let mut detached: Vec<(&str, usize)> = Vec::new();
        fields.retain(|field| {
            let id = block_of(field.id);
            let known = field.number.filter(|id| self.norm.field(*id).is_some());
            let Some(block) = known.and_then(|id| self.norm.base.get(id.block())) else {
                self.at(Anomaly::UnknownField, field);
                return false;
            };
            if field.opens {
                let place = open.iter().rposition(|open| *open == block.parent);
                let above = detached.iter().rposition(|(id, _)| block_of(id) == block.parent);
                if let (None, Some(above)) = (place, above) {
                    detached.truncate(above + 1);
                } else if let Some((id, line)) = detached.last().copied() {
                    self.add(Anomaly::Detached, Some(id), Some(line));
                    detached.clear();
                }
                if let Some(place) = place {
                    open.truncate(place + 1);
                    open.push(id);
                } else {
                    detached.push((field.id, field.line));
                }
            }
            detached.is_empty()
        });
        if let Some((id, line)) = detached.last().copied() {
            self.add(Anomaly::Detached, Some(id), Some(line));
        }
        for field in &fields {
            for _ in 0..field.untidy {
                self.at(Anomaly::Spaces, field);
            }
            // DSN-Val measures the value before it removes control characters.
            if !field.emptied && !(1..=256).contains(&field.value.chars().count()) {
                self.at(Anomaly::Size, field);
            }
        }
        fields
    }

    /// Drop what follows the header of a declaration of unknown kind.
    fn recognize(&mut self, fields: Vec<Field<'a>>) -> Vec<Field<'a>> {
        let mut unknown = Vec::new();
        let (mut rooted, mut inside) = (false, false);
        for block in input::blocks(&fields) {
            let Some(first) = block.first() else { continue };
            let id = block_of(first.id);
            rooted |= id == HEADER;
            if rooted && id == DECLARATION {
                inside = self.norm.profile(block).is_none();
                if inside {
                    self.at(Anomaly::UnknownDeclaration, first);
                }
            }
            inside &= id != TRAILER;
            unknown.extend(block.iter().map(|_| inside && id != DECLARATION));
        }
        let kept = fields.into_iter().zip(unknown);
        kept.filter(|(_, unknown)| !unknown).map(|(field, _)| field).collect()
    }

    fn block(&mut self, tree: &Tree<'a>, start: usize, blocks: Blocks) {
        let id = tree.kind(start);
        let Some(block) = blocks.get(id) else { return };
        let parent = tree.parent(start);
        let forbidden = |at: usize| blocks.get(tree.kind(at)).is_some_and(|block| block.forbidden);
        // What a forbidden block above silences: excess blocks, and missing content.
        let (covered, complete) = match self.norm.edition {
            Edition::P26V01 => (block.forbidden && parent.is_some_and(forbidden), !block.forbidden),
            Edition::P27V01 => {
                let below = successors(parent, |at| tree.parent(*at)).any(forbidden);
                (below, !below && !block.forbidden)
            }
        };
        // DSN-Val reports the first excess block of each kind.
        let siblings = parent.map_or(tree.all(id), |parent| tree.within(parent, id));
        if block.max.and_then(|max| siblings.get(max)) == Some(&start) && !covered {
            self.add(Anomaly::excess(block), Some(tree.id(start)), Some(tree.line(start)));
        }
        self.children(tree, start, block, blocks, complete);
        self.fields(tree, start, block, complete);
        if !block.forbidden {
            for active in block.rules {
                self.rule(tree, start, active);
            }
        }
    }

    /// Check the blocks below. They must all be there if the block is `complete`.
    fn children(
        &mut self,
        tree: &Tree<'a>,
        start: usize,
        block: &Block,
        blocks: Blocks,
        complete: bool,
    ) {
        let order = |at: &usize| blocks.get(tree.kind(*at)).map(|block| block.order);
        let mut pairs = tree.children(start).windows(2);
        // DSN-Val reports the first misplaced block under each parent.
        if let Some([_, wrong]) =
            pairs.find(|pair| pair.first().map(order) > pair.last().map(order))
        {
            self.add(Anomaly::Order, Some(tree.id(*wrong)), Some(tree.line(*wrong)));
        }
        let below = block.children.iter().filter(|_| complete);
        for child in below.filter_map(|id| blocks.get(*id)) {
            if tree.within(start, child.id).len() < child.min {
                let (field, line) = (tree.id(start), tree.line(start));
                self.add(Anomaly::missing(child), Some(field), Some(line));
            }
        }
    }

    fn fields(&mut self, tree: &Tree<'a>, start: usize, block: &Block, complete: bool) {
        // The norm and a block list their fields in the same order.
        let mut own = tree.block(start).iter().peekable();
        for spec in block.fields.iter() {
            let Some(field) = own.next_if(|field| field.number == Some(spec.number)) else {
                if complete && spec.usage == Usage::Mandatory {
                    self.add(Anomaly::Mandatory, Some(spec.id), Some(tree.line(start)));
                }
                continue;
            };
            if spec.usage == Usage::Forbidden {
                self.at(Anomaly::Forbidden, field);
            }
            if !field.value.is_empty() && !self.norm.allowed.is_match(&field.value) {
                self.at(Anomaly::Characters, field);
            }
            for anomaly in spec.format.anomalies(&field.value) {
                self.at(anomaly, field);
            }
        }
    }

    fn rule(&mut self, tree: &Tree<'a>, owner: usize, active: &Active) {
        let rule = active.rule;
        let subject = rule.subject.first(tree, owner);
        if active.if_absent && subject.is_some() {
            return;
        }
        let verdict = match &rule.test {
            Test::Cel { run, operands } => {
                let scope = Scope { tree, tables: self.norm.tables, root: owner, year: self.year };
                let unusable = |operand| self.unusable(tree, owner, subject, operand);
                match run(&scope) {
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
            Test::Native(test) => test(tree, owner),
        };
        let list = match verdict {
            Verdict::Skip => &mut self.skipped,
            Verdict::Pass | Verdict::Fail(_) | Verdict::Unplaced => &mut self.checked,
        };
        if let Some(ran) = list.get_mut(active.number) {
            *ran = Some(rule.code);
        }
        let (field, line) = match verdict {
            Verdict::Pass | Verdict::Skip => return,
            Verdict::Fail(at) => (Some(rule.subject.id), Some(tree.line(at))),
            Verdict::Unplaced => (None, None),
        };
        self.diagnose(rule.code, rule.severity, field, line, rule.message);
    }

    /// Whether a field that a rule names has a value that DSN-Val forgets.
    fn unusable(
        &self,
        tree: &Tree<'a>,
        owner: usize,
        subject: Option<usize>,
        operand: &Operand,
    ) -> bool {
        let found = match operand {
            Operand::Single(path) => path.first(tree, owner),
            Operand::BesideSubject(id) => {
                subject.and_then(|subject| tree.first(tree.start(subject), *id))
            }
        };
        found.is_some_and(|at| {
            let spec = self.norm.field(tree.id(at));
            spec.is_some_and(|spec| spec.format.unusable(tree.text(at)))
        })
    }
}
