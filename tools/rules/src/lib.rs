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
use dsn_norms as stored;
use norm::{Active, Block, Blocks, Format, Norm, Operand, Rule, Spec, Test};
use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write,
    hash::Hash,
};

/// Different items of one type, each kept once.
struct Pool<T> {
    items: Vec<T>,
    known: HashMap<T, usize>,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self { items: Vec::new(), known: HashMap::new() }
    }
}

impl<T: Clone + Eq + Hash> Pool<T> {
    fn add(&mut self, item: T) -> usize {
        let next = self.items.len();
        *self.known.entry(item).or_insert_with_key(|item| {
            self.items.push(item.clone());
            next
        })
    }
}

/// The items as the constants of an array.
fn array(name: &str, kind: &str, items: &[String]) -> String {
    let count = items.len();
    format!("pub static {name}: [{kind}; {count}] = [\n{},\n];\n", items.join(",\n"))
}

/// The norms for the engine. Both hold data of DSN-Val, so they must stay out of Git.
pub struct Generated {
    /// The rules in Rust, for src/norm.rs.
    pub code: String,
    /// Everything else, for src/data.rs. The compiler takes seconds to check as many
    /// constants, and no time to embed bytes.
    pub data: Vec<u8>,
}

#[derive(Default)]
struct Output<'a> {
    /// The names of the tables that the rules look values up in.
    tables: Pool<String>,
    patterns: Pool<String>,
    formats: Pool<stored::Format<'a>>,
    specs: Pool<stored::Spec<'a>>,
    functions: Pool<String>,
    /// The functions of src/java.rs that the rules call.
    natives: Pool<String>,
    rules: Pool<stored::Rule<'a>>,
    blocks: Pool<stored::Block<'a>>,
    /// Every field, then every block. Their places are their numbers.
    ids: Vec<String>,
}

impl rust::Names for Output<'_> {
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

fn texts<'a>(items: impl IntoIterator<Item = &'a String>) -> Vec<&'a str> {
    items.into_iter().map(String::as_str).collect()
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

impl<'a> Output<'a> {
    fn number(&self, id: &str) -> Result<u16> {
        Ok(rust::Names::id(self, id)?.try_into()?)
    }

    fn path(&self, path: &dsl::Path) -> Result<stored::Path> {
        Ok(stored::Path { up: path.up, number: self.number(&path.id)? })
    }

    fn format(&mut self, format: &'a Format) -> usize {
        let Format { nature, pattern, min, max, values, meanings, tables } = format;
        let pattern = pattern.as_ref().map(|source| rust::Names::pattern(self, source));
        let [values, meanings, tables] = [values, meanings, tables].map(texts);
        let (nature, min, max) = (*nature, *min, *max);
        self.formats.add(stored::Format { nature, pattern, min, max, values, meanings, tables })
    }

    fn spec(&mut self, id: &str, Spec { name, usage, format }: &'a Spec) -> Result<usize> {
        let (number, format) = (self.number(id)?, self.format(format));
        Ok(self.specs.add(stored::Spec { number, name, usage: *usage, format }))
    }

    fn test(&mut self, test: &Test) -> Result<stored::Test> {
        let (expr, operands) = match test {
            Test::Unique => return Ok(stored::Test::Unique),
            Test::Java(function) => {
                return Ok(stored::Test::Native(self.natives.add(format!("java::{function}"))));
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
                Operand::Single(at) => stored::Operand::Single(self.path(at)?),
                Operand::BesideSubject(id) => stored::Operand::BesideSubject(self.number(id)?),
            })
        });
        Ok(stored::Test::Cel { function, operands: operands.collect::<Result<_>>()? })
    }

    fn rule(&mut self, rule: &'a Rule) -> Result<usize> {
        let Rule { code, severity, message, subject, fallback, fields, test } = rule;
        let test = self.test(test).with_context(|| code.clone())?;
        let (subject, fallback) = (self.path(subject)?, self.path(fallback)?);
        let (severity, fields) = (*severity, texts(fields));
        Ok(self.rules.add(stored::Rule {
            code,
            severity,
            message,
            subject,
            fallback,
            fields,
            test,
        }))
    }

    fn block(&mut self, id: &str, block: &'a Block) -> Result<usize> {
        let Block { name, parent, children, order, min, max, forbidden, fields, rules } = block;
        let fields = fields.iter().map(|(id, spec)| self.spec(id, spec));
        let fields = fields.collect::<Result<_>>()?;
        let rules = rules.iter().map(|Active { rule, if_absent }| {
            Ok(stored::Active { rule: self.rule(rule)?, if_absent: *if_absent })
        });
        let rules = rules.collect::<Result<_>>()?;
        let children = children.iter().map(|id| self.number(id));
        Ok(self.blocks.add(stored::Block {
            number: self.number(id)?,
            name,
            parent: self.number(parent).ok(),
            children: children.collect::<Result<_>>()?,
            order: *order,
            min: *min,
            max: *max,
            forbidden: *forbidden,
            fields,
            rules,
        }))
    }

    fn blocks(&mut self, blocks: &'a Blocks) -> Result<Vec<usize>> {
        blocks.iter().map(|(id, block)| self.block(id, block)).collect()
    }

    /// Everything in a norm except its tables.
    fn norm(&mut self, norm: &'a Norm) -> Result<stored::Edition<'a>> {
        let allowed = rust::Names::pattern(self, &norm.allowed);
        let base = self.blocks(&norm.base)?;
        let profiles = norm.profiles.iter().map(|profile| {
            let keys = profile.keys.iter();
            let keys = keys.map(|(id, values)| Ok((self.number(id)?, texts(values))));
            let keys = keys.collect::<Result<_>>()?;
            Ok(stored::Profile { keys, blocks: self.blocks(&profile.blocks)? })
        });
        let profiles = profiles.collect::<Result<_>>()?;
        let Edition { name, release, .. } = norm.edition;
        Ok(stored::Edition { name, release, allowed, base, profiles, tables: Vec::new() })
    }
}

impl Output<'_> {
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
        text += &array("PATTERNS", "Pattern", &self.patterns.items);
        text += &array("NATIVES", "java::Rule", &self.natives.items);
        let functions = (0..self.functions.items.len()).map(|number| format!("rule_{number}"));
        text += &array("FUNCTIONS", "Condition", &functions.collect::<Vec<_>>());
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
    let editions = norms.iter().map(|norm| output.norm(norm)).collect::<Result<Vec<_>>>()?;
    let mut tables = Pool::default();
    let editions = norms.iter().zip(editions).map(|(norm, edition)| {
        let own = output.tables.items.iter().map(|name| {
            let values = norm.tables.get(name).into_iter().flatten();
            tables.add(texts(values).join("\n"))
        });
        stored::Edition { tables: own.collect(), ..edition }
    });
    let editions = editions.collect::<Vec<_>>().try_into().ok().context("not two editions")?;
    let code = output.code()?;
    let Output { formats, specs, rules, blocks, .. } = output;
    let norms = stored::Norms {
        tables: texts(&tables.items),
        formats: formats.items,
        specs: specs.items,
        rules: rules.items,
        blocks: blocks.items,
        editions,
    };
    Ok(Generated { code, data: norms.write()? })
}
