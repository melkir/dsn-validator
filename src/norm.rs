//! The norms, compiled into the engine by tools/rules.
pub use crate::model::*;
use crate::{
    date,
    eval::numeric,
    input::{Field, File, Texts, decode},
    report::Anomaly,
};
use regex::Regex;
use serde::Serialize;
use std::{cmp::Ordering, sync::LazyLock};

/// The rules of both editions, and a constant for each field and block.
#[expect(clippy::double_parens, reason = "the build writes every parenthesis")]
#[expect(clippy::needless_question_mark, reason = "a rule can be a single call")]
#[expect(clippy::nonminimal_bool, reason = "conditions keep the form that the norm gives them")]
#[expect(clippy::unnecessary_wraps, reason = "every rule has the same type")]
#[expect(clippy::unreadable_literal, reason = "nobody reads the keys")]
#[expect(dead_code, reason = "few fields need their constant")]
#[expect(unused_parens, reason = "the build writes every parenthesis")]
pub(crate) mod ids {
    use crate::{
        eval::{
            Condition, Function, Result, Scope, allocation_period, apply, compare, concat,
            concat_both, days, every, literal, matches, math, member, required, some,
        },
        model::{Id, Kind},
        values::Predicate,
    };
    use std::{
        cmp::Ordering,
        ops::{Add, Div, Mul, Sub},
    };

    include!(concat!(env!("OUT_DIR"), "/norms.rs"));
}

pub(crate) static NORMS: LazyLock<Norms> = LazyLock::new(|| {
    let data = include_bytes!(concat!(env!("OUT_DIR"), "/norms.bin"));
    postcard::from_bytes(data).expect("the build wrote every value")
});

/// What `Ref` can point to.
pub trait Shared: Sized + 'static {
    fn list(norms: &'static Norms) -> &'static [Self];
}

macro_rules! shared {
    ($($kind:ty: $list:ident),*) => {
        $(impl Shared for $kind {
            fn list(norms: &'static Norms) -> &'static [Self] {
                &norms.$list
            }
        })*
    };
}
shared!(Pattern: patterns, Table: tables, Format: formats, Rule: rules, Block: blocks);

impl<T: Shared> Ref<T> {
    #[expect(clippy::indexing_slicing, reason = "the build only writes places of the list")]
    pub(crate) fn get(self) -> &'static T {
        &T::list(&NORMS)[usize::from(self.0)]
    }
}

impl Id {
    /// Every block and field of both norms.
    pub(crate) const COUNT: usize = ids::KEYS.len();

    /// Comparing digits is faster than comparing texts, and every line of a file looks for
    /// its field here.
    pub(crate) fn of(name: &str) -> Option<Self> {
        let place = ids::KEYS.binary_search(&digits(name)?).ok()?;
        place.try_into().ok().map(Self)
    }

    pub(crate) fn index(self) -> usize {
        self.0.into()
    }

    #[expect(clippy::indexing_slicing, reason = "only the build and `of` make numbers")]
    fn entry(self) -> &'static Name {
        &NORMS.names[self.index()]
    }

    pub(crate) fn name(self) -> &'static str {
        self.entry().text
    }

    /// The block of a field, or the block itself.
    pub(crate) fn block(self) -> Self {
        self.entry().block
    }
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
    pub rules: Vec<&'static RuleText>,
}

/// The block part of an identifier, such as S21.G00.30.
pub(crate) fn block_of(id: &str) -> &str {
    id.get(..10).unwrap_or(id)
}

impl Pattern {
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
    pub(crate) fn iter(&self) -> impl Iterator<Item = &'static Block> {
        self.0.iter().flatten().map(|block| block.get())
    }

    pub(crate) fn get(&self, id: Id) -> Option<&'static Block> {
        self.0.get(id.index()).copied().flatten().map(Ref::get)
    }
}

impl Format {
    fn matches(&self, value: &str) -> bool {
        self.pattern.is_none_or(|pattern| pattern.get().is_match(value))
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
    pub(crate) fn anomalies(&self, value: &str) -> Vec<Anomaly<'_>> {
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
                check(!known, Anomaly::Value(&self.values));
            }
            check(self.nature == Nature::Numeric && !numeric(value), Anomaly::Number);
            check(!self.matches(value), Anomaly::Pattern);
        }
        found
    }
}

impl Edition {
    /// The one that a declaration names, if it is known.
    pub fn of(declaration: &[u8]) -> Option<Self> {
        let mut lines = declaration.split(|byte| *byte == b'\n');
        let line = lines.find(|line| line.trim_ascii_start().starts_with(b"S10.G00.00.006"))?;
        let line = decode(line);
        Self::ALL.into_iter().find(|edition| line.contains(edition.name()))
    }
}

impl Norm {
    pub fn get(edition: Edition) -> &'static Self {
        let [first, last] = &NORMS.editions;
        match edition {
            Edition::P26V01 => first,
            Edition::P27V01 => last,
        }
    }

    /// The norm that a declaration names, or the latest one.
    pub fn of(declaration: &[u8]) -> &'static Self {
        Self::get(Edition::of(declaration).unwrap_or(Edition::P27V01))
    }

    /// The number of a field of this norm.
    pub(crate) fn id(&self, name: &str) -> Option<Id> {
        Id::of(name).filter(|id| self.known.get(id.index()) == Some(&true))
    }

    pub(crate) fn field(&self, id: Id) -> Option<&'static Spec> {
        let fields = &self.base.get(id.block())?.fields;
        fields.get(fields.binary_search_by_key(&id, |spec| spec.id).ok()?)
    }

    /// The blocks for the kind of declaration that a header selects, if it is known.
    pub(crate) fn profile(&self, texts: &Texts<'_>, header: &[Field]) -> Option<&Blocks> {
        let holds = |id: Id, values: &[&str]| {
            let mut fields = header.iter().filter(|field| field.id == Some(id));
            fields.any(|field| values.contains(&texts.value(field)))
        };
        let mut profiles = self.profiles.iter();
        let found = profiles.find(|p| p.keys.iter().all(|(id, values)| holds(*id, values)))?;
        Some(&found.blocks)
    }

    /// The fields of a block and their names, in the order of the norm.
    pub fn fields(&self, block: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
        let block = Id::of(block).and_then(|id| self.base.get(id));
        block.into_iter().flat_map(|block| &block.fields).map(|spec| (spec.id.name(), spec.name))
    }

    /// The blocks that a block can hold, in their order, or those at the top without a block.
    /// They depend on the declaration that holds it, given by the lines of its header.
    pub fn children(&self, declaration: &[u8], block: Option<&str>) -> Vec<Child> {
        let (File { fields, texts, .. }, _) = File::readable(self, declaration);
        let blocks = self.profile(&texts, &fields).unwrap_or(&self.base);
        let possible = |child: &&Block| {
            child.parent.map(Id::name) == block && !child.forbidden && child.max != Some(0)
        };
        let mut children: Vec<_> = blocks.iter().filter(possible).collect();
        children.sort_by_key(|child| child.order);
        let child = |child: &Block| {
            let mandatory = child.fields.iter().filter(|spec| spec.usage == Usage::Mandatory);
            let mut fields: Vec<_> = mandatory.map(|spec| spec.id.name()).collect();
            if fields.is_empty() {
                fields.extend(child.fields.first().map(|spec| spec.id.name()));
            }
            Child { id: child.id.name(), name: child.name, min: child.min, max: child.max, fields }
        };
        children.into_iter().map(child).collect()
    }

    /// Every rule, before the changes that some kinds of declaration make.
    fn rules(&self) -> impl Iterator<Item = &'static Rule> {
        self.base.iter().flat_map(|block| &block.rules).map(|active| active.rule.get())
    }

    /// Whether a rule reports the first line that repeats the value of another above it.
    pub fn unique(&self, code: &str) -> bool {
        self.rules().any(|rule| rule.text.code == code && matches!(rule.test, Test::Unique))
    }

    pub fn describe(&self, field: &str) -> Option<Description> {
        let id = self.id(field)?;
        let (block, spec) = (self.base.get(id.block())?, self.field(id)?);
        let format = spec.format.get();
        let rules = self.rules().filter(|rule| rule.subject.id == id);
        let mut rules: Vec<_> = rules.map(|rule| &rule.text).collect();
        rules.sort_by_key(|rule| rule.code);
        Some(Description {
            norm: self.edition.name(),
            field: id.name(),
            name: spec.name,
            block_name: block.name,
            default_usage: spec.usage,
            nature: format.nature,
            min_length: format.min,
            max_length: format.max,
            pattern: format.pattern.map(|pattern| pattern.get().source),
            allowed_values: &format.values,
            meanings: &format.meanings,
            tables: &format.tables,
            rules,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Id, NORMS, Table, block_of, ids};

    #[test]
    fn every_name_has_its_place() {
        for (at, name) in NORMS.names.iter().enumerate() {
            let id = Id::of(name.text).unwrap();
            assert_eq!(id.index(), at, "{}", name.text);
            assert_eq!(id.block(), Id::of(block_of(name.text)).unwrap(), "{}", name.text);
        }
        assert_eq!(ids::S21_G00_30_001.name(), "S21.G00.30.001");
        for name in ["", "S21.G00.30.999", "S99.G00.00", "S21.G00.30.0011"] {
            assert_eq!(Id::of(name), None, "{name}");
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
