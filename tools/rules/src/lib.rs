//! Turns the norms of DSN-Val into Rust when the engine is built.
//!
//! Each rule goes from the language of the norm to CEL, then to Rust. Everything that
//! two editions or two kinds of declaration share is written once. The result holds
//! data of the norm, so it must stay out of Git.
mod cel;
mod dsl;
mod emf;
mod java;
mod norm;
mod rust;

pub use norm::{EDITIONS, Edition};

use anyhow::{Context, Result};
use norm::{Active, Block, Blocks, Format, Norm, Operand, Rule, Spec, Test};
use std::{
    collections::{BTreeSet, HashMap},
    fmt::{Display, Write},
};

/// Different items of one type, each written once.
#[derive(Default)]
struct Pool {
    items: Vec<String>,
    known: HashMap<String, usize>,
}

impl Pool {
    fn add(&mut self, item: String) -> usize {
        let next = self.items.len();
        *self.known.entry(item).or_insert_with_key(|item| {
            self.items.push(item.clone());
            next
        })
    }

    /// The items of a list of the data: how many there are, then each of them.
    fn data(&self) -> String {
        list(&self.items)
    }

    /// The items as the constants of an array.
    fn array(&self, name: &str, kind: &str) -> String {
        let count = self.items.len();
        format!("pub static {name}: [{kind}; {count}] = [\n{},\n];\n", self.items.join(",\n"))
    }
}

/// The norms for the engine. Both hold data of DSN-Val, so they must stay out of Git.
pub struct Generated {
    /// The rules in Rust, for src/norm.rs.
    pub code: String,
    /// Everything else, for src/data.rs. The compiler takes seconds to check as many
    /// constants, and no time to embed a text.
    pub data: String,
}

/// Values in the order in which src/data.rs reads them. A zero separates them, as the norm
/// never uses it.
macro_rules! record {
    ($($value:expr),+ $(,)?) => {
        [$($value.to_string()),+].join("\0")
    };
}

#[derive(Default)]
struct Output {
    /// The names of the tables that the rules look values up in.
    tables: Pool,
    patterns: Pool,
    formats: Pool,
    specs: Pool,
    functions: Pool,
    /// The functions of src/java.rs that the rules call.
    natives: Pool,
    rules: Pool,
    blocks: Pool,
    /// Every field, then every block. Their places are their numbers.
    ids: Vec<String>,
}

impl rust::Names for Output {
    fn table(&mut self, name: &str) -> usize {
        self.tables.add(name.into())
    }

    fn pattern(&mut self, source: &str) -> usize {
        self.patterns.add(format!("Pattern::new({source:?})"))
    }

    fn id(&self, id: &str) -> Result<usize> {
        self.ids.iter().position(|known| known == id).with_context(|| format!("unknown {id}"))
    }
}

fn list<T: Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<_> = items.into_iter().map(|item| item.to_string()).collect();
    [items.len().to_string()].into_iter().chain(items).collect::<Vec<_>>().join("\0")
}

/// An empty value stands for nothing.
fn maybe<T: Display>(value: Option<T>) -> String {
    value.map_or_else(String::new, |value| value.to_string())
}

/// The fields of the norms, then their blocks.
fn identifiers(norms: &[Norm]) -> Vec<String> {
    let (mut fields, mut blocks) = (BTreeSet::new(), BTreeSet::new());
    for norm in norms {
        let profiles = norm.profiles.iter().map(|profile| &profile.blocks);
        for (id, block) in profiles.chain([&norm.base]).flatten() {
            blocks.insert(id.clone());
            fields.extend(block.fields.keys().cloned());
        }
    }
    fields.into_iter().chain(blocks).collect()
}

impl Output {
    fn path(&self, path: &dsl::Path) -> Result<String> {
        Ok(record![path.up, rust::Names::id(self, &path.id)?])
    }

    fn format(&mut self, format: &Format) -> usize {
        let Format { nature, pattern, min, max, values, meanings, tables } = format;
        let pattern = pattern.as_ref().map(|source| rust::Names::pattern(self, source));
        let [values, meanings, tables] = [values, meanings, tables].map(list);
        let nature = format!("{nature:?}");
        self.formats.add(record![nature, maybe(pattern), min, max, values, meanings, tables])
    }

    fn spec(&mut self, id: &str, Spec { name, usage, format }: &Spec) -> Result<usize> {
        let format = self.format(format);
        let number = rust::Names::id(self, id)?;
        Ok(self.specs.add(record![number, name, format!("{usage:?}"), format]))
    }

    fn test(&mut self, test: &Test) -> Result<String> {
        let (expr, operands) = match test {
            Test::Unique => return Ok("Unique".into()),
            Test::Java(function) => {
                return Ok(record!["Native", self.natives.add(format!("java::{function}"))]);
            }
            Test::Dsl { expr, operands } => (expr, operands),
        };
        let source = cel::condition(expr, 0);
        let body = rust::compile(&source, self).with_context(|| source.clone())?;
        let function = self.functions.add(format!(
            "// {source}\nfn rule_NUMBER(s: &Scope<'_>) -> Result<bool> {{\n    {body}\n}}\n"
        ));
        let operands = operands.iter().map(|operand| {
            Ok(match operand {
                Operand::Single(at) => record!["Single", self.path(at)?],
                Operand::BesideSubject(id) => {
                    record!["BesideSubject", rust::Names::id(self, id)?]
                }
            })
        });
        Ok(record!["Cel", function, list(operands.collect::<Result<Vec<_>>>()?)])
    }

    fn rule(&mut self, rule: &Rule) -> Result<usize> {
        let Rule { code, severity, message, subject, fallback, fields, test } = rule;
        let test = self.test(test).with_context(|| code.clone())?;
        let (subject, fallback) = (self.path(subject)?, self.path(fallback)?);
        let severity = format!("{severity:?}");
        let fields = list(fields);
        Ok(self.rules.add(record![code, severity, message, subject, fallback, fields, test]))
    }

    fn block(&mut self, id: &str, block: &Block) -> Result<usize> {
        let Block { name, parent, children, order, min, max, forbidden, fields, rules } = block;
        let fields = fields.iter().map(|(id, spec)| self.spec(id, spec));
        let fields = list(fields.collect::<Result<Vec<_>>>()?);
        let rules =
            rules.iter().map(|Active { rule, if_absent }| Ok(record![self.rule(rule)?, if_absent]));
        let rules = list(rules.collect::<Result<Vec<_>>>()?);
        let number = rust::Names::id(self, id)?;
        let parent = maybe(self.ids.iter().position(|id| id == parent));
        let children = children.iter().map(|id| rust::Names::id(self, id));
        let children = list(children.collect::<Result<Vec<_>>>()?);
        let max = maybe(*max);
        Ok(self.blocks.add(record![
            number, name, parent, children, order, min, max, forbidden, fields, rules
        ]))
    }

    fn blocks(&mut self, blocks: &Blocks) -> Result<String> {
        let found = blocks.iter().map(|(id, block)| self.block(id, block));
        Ok(list(found.collect::<Result<Vec<_>>>()?))
    }

    /// Everything in a norm except its tables.
    fn norm(&mut self, norm: &Norm) -> Result<String> {
        let allowed = rust::Names::pattern(self, &norm.allowed);
        let base = self.blocks(&norm.base)?;
        let profiles = norm.profiles.iter().map(|profile| {
            let keys = profile.keys.iter();
            let keys =
                keys.map(|(id, values)| Ok(record![rust::Names::id(self, id)?, list(values)]));
            let keys = list(keys.collect::<Result<Vec<_>>>()?);
            Ok(record![keys, self.blocks(&profile.blocks)?])
        });
        let profiles = list(profiles.collect::<Result<Vec<_>>>()?);
        let Edition { name, release, .. } = norm.edition;
        Ok(record![name, release, allowed, base, profiles])
    }
}

impl Output {
    fn code(&self) -> Result<String> {
        let mut text =
            String::from("// Generated from the official norms. Never commit or publish it.\n");
        let count = self.ids.len();
        let fields = self.ids.iter().filter(|id| id.len() > 10).count();
        writeln!(text, "pub const FIELDS: usize = {fields};")?;
        writeln!(text, "pub const NAMES: [&str; {count}] = {:?};", self.ids)?;
        let blocks = self.ids.iter().map(|id| rust::Names::id(self, norm::block_of(id)));
        let blocks = blocks.collect::<Result<Vec<_>>>()?;
        writeln!(text, "pub static BLOCK_OF: [u16; {count}] = {blocks:?};")?;
        writeln!(text, "pub const RULE_COUNT: usize = {};", self.rules.items.len())?;
        text += &self.patterns.array("PATTERNS", "Pattern");
        text += &self.natives.array("NATIVES", "java::Rule");
        let functions = (0..self.functions.items.len()).map(|number| format!("rule_{number}"));
        let functions = Pool { items: functions.collect(), ..Pool::default() };
        text += &functions.array("FUNCTIONS", "Condition");
        for (number, function) in self.functions.items.iter().enumerate() {
            text += &function.replacen("NUMBER", &number.to_string(), 1);
        }
        Ok(text)
    }
}

/// The norms in the DSN-Val archives, in the order of `EDITIONS`.
pub fn generate(archives: &[Vec<u8>]) -> Result<Generated> {
    let norms = EDITIONS.into_iter().zip(archives).map(|(edition, archive)| {
        Norm::load(edition, archive).with_context(|| format!("in DSN-Val {}", edition.release))
    });
    let norms = norms.collect::<Result<Vec<_>>>()?;
    let mut output = Output { ids: identifiers(&norms), ..Output::default() };
    let parts = norms.iter().map(|norm| output.norm(norm)).collect::<Result<Vec<_>>>()?;
    let mut tables = Pool::default();
    let editions = norms.iter().zip(parts).map(|(norm, rest)| {
        let own = output.tables.items.iter().map(|name| {
            let values = norm.tables.get(name).into_iter().flatten();
            let values: Vec<_> = values.map(String::as_str).collect();
            tables.add(values.join("\n"))
        });
        record![rest, list(own)]
    });
    let editions: Vec<_> = editions.collect();
    let pools = [&tables, &output.formats, &output.specs, &output.rules, &output.blocks];
    let pools = pools.into_iter().map(Pool::data);
    let data: Vec<_> = pools.chain(editions).collect();
    Ok(Generated { code: output.code()?, data: data.join("\0") })
}
