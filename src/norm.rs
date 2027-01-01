//! The norms, compiled into the engine by tools/rules.
use crate::{
    check::ROOT,
    date,
    eval::Scope,
    id::{Id, Key},
    input::{self, Field, decode},
    java,
    report::{Anomaly, Severity},
    tree::Tree,
};
use regex::Regex;
use serde::Serialize;
use std::{cmp::Ordering, sync::OnceLock};

/// The data and the rules of each edition.
#[expect(clippy::nonminimal_bool, reason = "conditions keep the form that the norm gives them")]
#[expect(clippy::unnecessary_wraps, reason = "every rule has the same type")]
mod compiled {
    use super::{
        Active, Block, Blocks, Edition, Fields, Format, Id, Nature, Norm, Operand, Path, Pattern,
        Profile, Rule, Severity, Spec, Table, Test, Usage, java,
    };
    use crate::{
        eval::{
            Function, Kind, Result, Scope, allocation_period, apply, compare, concat, days, every,
            literal, matches, math, member, required, some,
        },
        values,
    };
    use std::{
        cmp::Ordering,
        ops::{Add, Div, Mul, Sub},
    };

    include!(concat!(env!("OUT_DIR"), "/norms.rs"));

    /// How many rules both norms have together.
    pub(crate) const RULE_COUNT: usize = RULES.len();

    pub(super) fn norms() -> &'static [Norm; 2] {
        &NORMS
    }
}

pub(crate) use compiled::{BLOCK_OF, FIELDS, NAMES, RULE_COUNT};

/// A yearly version of the norm, from the oldest.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Edition {
    P26V01,
    P27V01,
}

impl Edition {
    pub const ALL: [Self; 2] = [Self::P26V01, Self::P27V01];

    pub fn name(self) -> &'static str {
        match self {
            Self::P26V01 => "P26V01",
            Self::P27V01 => "P27V01",
        }
    }

    /// The one that a declaration names, if it is known.
    pub fn of(declaration: &[u8]) -> Option<Self> {
        let mut lines = declaration.split(|byte| *byte == b'\n');
        let line = lines.find(|line| line.trim_ascii_start().starts_with(b"S10.G00.00.006"))?;
        let line = decode(line);
        Self::ALL.into_iter().find(|edition| line.contains(edition.name()))
    }
}

pub(crate) const DECLARATION: &str = "S20.G00.05";

pub struct Norm {
    pub(crate) edition: Edition,
    release: &'static str,
    /// The characters allowed in every value.
    pub(crate) allowed: &'static Pattern,
    pub(crate) tables: &'static [&'static Table],
    /// The norm before the changes that each kind of declaration makes.
    pub(crate) base: Blocks,
    /// Its fields, by number.
    specs: &'static [Option<&'static Spec>],
    pub(crate) profiles: &'static [Profile],
}

/// A regular expression, prepared on first use.
pub(crate) struct Pattern {
    source: &'static str,
    regex: OnceLock<Option<Regex>>,
}

/// The values of a reference table, sorted, one per line.
pub(crate) struct Table(&'static str);

/// Blocks in the order of their identifiers.
#[derive(Clone, Copy)]
pub(crate) struct Blocks {
    list: &'static [&'static Block],
    /// The same by number.
    places: &'static [Option<&'static Block>],
}

/// Fields in the order of their identifiers.
pub(crate) struct Fields(pub(crate) &'static [&'static Spec]);

/// The norm for one kind of declaration.
pub(crate) struct Profile {
    /// The values that select it, by field.
    keys: &'static [(&'static str, &'static [&'static str])],
    pub(crate) blocks: Blocks,
}

pub(crate) struct Block {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) parent: &'static str,
    /// The number of the parent, unless it is the file.
    pub(crate) above: Option<Id>,
    pub(crate) children: &'static [&'static str],
    pub(crate) order: usize,
    pub(crate) min: usize,
    pub(crate) max: Option<usize>,
    pub(crate) forbidden: bool,
    pub(crate) fields: Fields,
    pub(crate) rules: &'static [Active],
}

pub(crate) struct Spec {
    pub(crate) id: &'static str,
    pub(crate) number: Id,
    pub(crate) name: &'static str,
    pub(crate) usage: Usage,
    pub(crate) format: &'static Format,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Usage {
    Mandatory,
    Conditional,
    Optional,
    Forbidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Nature {
    Text,
    Numeric,
    Date,
    Enumeration,
    ExternalReferential,
}

/// What a value may look like.
pub(crate) struct Format {
    pub(crate) nature: Nature,
    pub(crate) pattern: Option<&'static Pattern>,
    pub(crate) min: usize,
    pub(crate) max: usize,
    pub(crate) values: &'static [&'static str],
    /// What each of the values means.
    pub(crate) meanings: &'static [&'static str],
    pub(crate) tables: &'static [&'static str],
}

pub(crate) struct Rule {
    pub(crate) code: &'static str,
    pub(crate) severity: Severity,
    pub(crate) message: &'static str,
    pub(crate) subject: Path,
    /// Where to report the absence of the subject.
    pub(crate) fallback: Path,
    /// The fields that it names, if the norm says so.
    fields: &'static [&'static str],
    pub(crate) test: Test,
}

/// Fields or blocks: climb from the block that runs the rule, then search below.
pub(crate) struct Path {
    up: usize,
    pub(crate) id: &'static str,
    number: Id,
}

pub(crate) enum Test {
    /// Compiled from CEL.
    Cel {
        run: fn(&Scope<'_>) -> crate::eval::Result<bool>,
        /// Fields whose unusable values silence the rule.
        operands: &'static [Operand],
    },
    /// The subject never repeats inside the block that runs the rule.
    Unique,
    /// Written by hand in Rust.
    Native(java::Rule),
}

/// A field that a rule names.
pub(crate) enum Operand {
    Single(Path),
    /// Repeats, so only the occurrence next to the subject counts.
    BesideSubject(&'static str),
}

/// A rule of one profile.
pub(crate) struct Active {
    pub(crate) rule: &'static Rule,
    /// The place of the rule among all of them.
    pub(crate) number: usize,
    /// The subject is forbidden, which already covers its presence.
    pub(crate) if_absent: bool,
}

/// A block that another one can hold.
#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    pub id: &'static str,
    pub name: &'static str,
    /// How many times it must be there, and can be.
    pub min: usize,
    pub max: Option<usize>,
    /// The fields that it must have, or its first one if none is mandatory.
    pub fields: Vec<&'static str>,
}

/// What the norm says about a field.
#[derive(Serialize)]
pub struct Description {
    /// The version of the norm.
    pub norm: &'static str,
    pub field: &'static str,
    pub name: &'static str,
    pub block_name: &'static str,
    /// Before the changes that some kinds of declaration make.
    pub default_usage: Usage,
    pub nature: Nature,
    pub min_length: usize,
    pub max_length: usize,
    pub pattern: Option<&'static str>,
    pub allowed_values: &'static [&'static str],
    /// What they mean, in the same order.
    pub meanings: &'static [&'static str],
    /// Reference tables that hold the allowed values.
    pub tables: &'static [&'static str],
    pub rules: Vec<RuleText>,
}

#[derive(Serialize)]
pub struct RuleText {
    pub code: &'static str,
    pub severity: Severity,
    pub message: &'static str,
    /// The fields that it names, or none when they are unknown.
    pub fields: &'static [&'static str],
}

/// The block part of an identifier, such as S21.G00.30.
pub(crate) fn block_of(id: &str) -> &str {
    id.get(..10).unwrap_or(id)
}

impl Pattern {
    const fn new(source: &'static str) -> Self {
        Self { source, regex: OnceLock::new() }
    }

    /// The build already checked the expression.
    pub(crate) fn is_match(&self, text: &str) -> bool {
        let regex = self.regex.get_or_init(|| Regex::new(self.source).ok());
        regex.as_ref().is_some_and(|regex| regex.is_match(text))
    }
}

impl Table {
    pub(crate) fn contains(&self, value: &str) -> bool {
        let mut rest = self.0;
        while !rest.is_empty() {
            // Look at the line around the middle.
            let bytes = rest.as_bytes();
            let (before, after) = bytes.split_at(bytes.len() / 2);
            let start = before.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
            let end = after.iter().position(|byte| *byte == b'\n');
            let end = end.map_or(bytes.len(), |at| before.len() + at);
            let half = match bytes.get(start..end).unwrap_or_default().cmp(value.as_bytes()) {
                Ordering::Equal => return true,
                Ordering::Less => rest.get(end + 1..),
                Ordering::Greater => rest.get(..start.saturating_sub(1)),
            };
            rest = half.unwrap_or_default();
        }
        false
    }
}

impl Blocks {
    pub(crate) fn iter(self) -> impl Iterator<Item = &'static Block> {
        self.list.iter().copied()
    }

    pub(crate) fn get(self, id: impl Key) -> Option<&'static Block> {
        self.places.get(id.id()?.index()).copied()?
    }
}

impl Fields {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &'static Spec> {
        self.0.iter().copied()
    }

    pub(crate) fn get(&self, id: &str) -> Option<&'static Spec> {
        let at = self.0.binary_search_by_key(&id, |spec| spec.id).ok()?;
        self.0.get(at).copied()
    }
}

impl Path {
    /// The occurrences, from the block that runs the rule.
    pub(crate) fn all<'a>(&self, tree: &'a Tree<'_>, owner: usize) -> &'a [usize] {
        tree.find(owner, self.up, self.number)
    }

    pub(crate) fn first(&self, tree: &Tree<'_>, owner: usize) -> Option<usize> {
        self.all(tree, owner).first().copied()
    }
}

/// The order of two numbers from their digits, or nothing if one is not a number.
pub(crate) fn compare_numbers(left: &str, right: &str) -> Option<Ordering> {
    /// The sign, and the digits without the zeros around them.
    fn parts(text: &str) -> Option<(bool, &str, &str)> {
        let digits = text.strip_prefix('-').unwrap_or(text);
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let (whole, fraction) = (whole.trim_start_matches('0'), fraction.trim_end_matches('0'));
        let negative = digits.len() != text.len() && !(whole.is_empty() && fraction.is_empty());
        numeric(text).then_some((negative, whole, fraction))
    }
    let (minus, a, b) = parts(left)?;
    let (other, x, y) = parts(right)?;
    let order = (a.len(), a, b).cmp(&(x.len(), x, y));
    Some(match (minus, other) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, true) => order.reverse(),
        (false, false) => order,
    })
}

pub(crate) fn numeric(text: &str) -> bool {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    digits(whole.strip_prefix('-').unwrap_or(whole)) && digits(fraction)
}

impl Format {
    fn matches(&self, value: &str) -> bool {
        self.pattern.is_none_or(|pattern| pattern.is_match(value))
    }

    /// DSN-Val forgets these values after it reports their format.
    pub(crate) fn unusable(&self, value: &str) -> bool {
        match self.nature {
            Nature::Date => date::parse(value).is_none() || !self.matches(value),
            Nature::Numeric => !numeric(value),
            Nature::Text | Nature::Enumeration | Nature::ExternalReferential => value.is_empty(),
        }
    }

    /// The anomalies of a value, in the order of DSN-Val.
    pub(crate) fn anomalies(&self, value: &str) -> Vec<Anomaly> {
        let mut found = Vec::new();
        let mut check = |failed: bool, anomaly| found.extend(failed.then_some(anomaly));
        check(value.is_empty(), Anomaly::Empty);
        if self.nature == Nature::Date {
            let shaped = self.matches(value);
            check(!shaped, Anomaly::DateShape);
            check(shaped && date::parse(value).is_none(), Anomaly::Date);
        } else if !value.is_empty() {
            let (min, max) = (self.min, self.max);
            let length = (min..=max).contains(&value.chars().count());
            if self.values.is_empty() {
                check(!length, Anomaly::Length { min, max });
            } else {
                let known = self.values.contains(&value);
                check(!known, Anomaly::Value(self.values));
            }
            check(self.nature == Nature::Numeric && !numeric(value), Anomaly::Number);
            check(!self.matches(value), Anomaly::Pattern);
        }
        found
    }
}

impl Norm {
    pub fn get(edition: Edition) -> &'static Self {
        let [first, last] = compiled::norms();
        match edition {
            Edition::P26V01 => first,
            Edition::P27V01 => last,
        }
    }

    /// The norm that a declaration names, or the latest one.
    pub fn of(declaration: &[u8]) -> &'static Self {
        Self::get(Edition::of(declaration).unwrap_or(Edition::P27V01))
    }

    pub fn edition(&self) -> Edition {
        self.edition
    }

    /// The release of DSN-Val that the engine reproduces for this norm.
    pub fn release(&self) -> &'static str {
        self.release
    }

    /// The profile that a declaration header selects.
    pub(crate) fn profile(&self, header: &[Field<'_>]) -> Option<&'static Profile> {
        self.profiles.iter().find(|profile| {
            profile.keys.iter().all(|(id, values)| {
                let mut fields = header.iter().filter(|field| field.id == *id);
                fields.any(|field| values.contains(&&*field.value))
            })
        })
    }

    pub(crate) fn field(&self, id: impl Key) -> Option<&'static Spec> {
        self.specs.get(id.id()?.index()).copied()?
    }

    /// The fields of a block and their names, in the order of the norm.
    pub fn fields(&self, block: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
        let fields = self.base.get(block).into_iter().flat_map(|block| block.fields.iter());
        fields.map(|spec| (spec.id, spec.name))
    }

    /// The blocks that a block can hold, in their order, or those at the top without a block.
    /// They depend on the declaration that holds it, given by the lines of its header.
    pub fn children(&self, declaration: &[u8], block: Option<&str>) -> Vec<Child> {
        let profile = self.profile(&input::readable(declaration).0);
        let blocks = profile.map_or(self.base, |profile| profile.blocks);
        let parent = block.unwrap_or(ROOT);
        let children = blocks.iter().filter(|child| child.parent == parent && !child.forbidden);
        let mut children: Vec<_> = children.filter(|child| child.max != Some(0)).collect();
        children.sort_by_key(|child| child.order);
        let child = |child: &Block| {
            let mandatory = child.fields.iter().filter(|spec| spec.usage == Usage::Mandatory);
            let mut fields: Vec<_> = mandatory.map(|spec| spec.id).collect();
            if fields.is_empty() {
                fields.extend(child.fields.iter().next().map(|spec| spec.id));
            }
            Child { id: child.id, name: child.name, min: child.min, max: child.max, fields }
        };
        children.into_iter().map(child).collect()
    }

    /// Whether a rule reports the first line that repeats the value of another above it.
    pub fn unique(&self, code: &str) -> bool {
        let mut rules = self.base.iter().flat_map(|block| block.rules).map(|active| active.rule);
        rules.any(|rule| rule.code == code && matches!(rule.test, Test::Unique))
    }

    pub fn describe(&self, field: &str) -> Option<Description> {
        let block = self.base.get(block_of(field))?;
        let spec = block.fields.get(field)?;
        let format = spec.format;
        let rules = self.base.iter().flat_map(|block| block.rules);
        let rules = rules.map(|active| active.rule);
        let rules = rules.filter(|rule| rule.subject.id == spec.id);
        let mut rules: Vec<_> = rules
            .map(|rule| RuleText {
                code: rule.code,
                severity: rule.severity,
                message: rule.message,
                fields: rule.fields,
            })
            .collect();
        rules.sort_by_key(|rule| rule.code);
        Some(Description {
            norm: self.edition.name(),
            field: spec.id,
            name: spec.name,
            block_name: block.name,
            default_usage: spec.usage,
            nature: format.nature,
            min_length: format.min,
            max_length: format.max,
            pattern: format.pattern.map(|pattern| pattern.source),
            allowed_values: format.values,
            meanings: format.meanings,
            tables: format.tables,
            rules,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Table, compare_numbers};
    use std::cmp::Ordering;

    #[test]
    fn numbers_compare_by_value() {
        for (left, right, order) in [
            ("1", "1.00", Ordering::Equal),
            ("007", "7", Ordering::Equal),
            ("-0.00", "0", Ordering::Equal),
            ("9", "10", Ordering::Less),
            ("0.5", "0.45", Ordering::Greater),
            ("0.05", "0.5", Ordering::Less),
            ("-2", "-1.99", Ordering::Less),
            ("-1", "0.01", Ordering::Less),
            ("99999999999999999999.99", "99999999999999999999.98", Ordering::Greater),
        ] {
            assert_eq!(compare_numbers(left, right), Some(order), "{left} {right}");
            assert_eq!(compare_numbers(right, left), Some(order.reverse()), "{right} {left}");
        }
        for text in ["", "-", ".5", "1.", "+1", "1e5", "1,5"] {
            assert_eq!(compare_numbers(text, "1"), None, "{text}");
            assert_eq!(compare_numbers("1", text), None, "{text}");
        }
    }

    #[test]
    fn tables_hold_whole_lines() {
        let table = Table("01\n0123\n02\n9");
        for value in ["01", "0123", "02", "9"] {
            assert!(table.contains(value), "{value}");
        }
        for value in ["", "0", "012", "03", "99", "01\n0123", "\n"] {
            assert!(!table.contains(value), "{value}");
        }
        assert!(!Table("").contains(""));
    }
}
