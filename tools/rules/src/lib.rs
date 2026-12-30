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
    collections::HashMap,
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

    fn write(&self, name: &str, kind: &str) -> String {
        let count = self.items.len();
        format!("static {name}: [{kind}; {count}] = [\n{},\n];\n", self.items.join(",\n"))
    }
}

#[derive(Default)]
struct Output {
    /// The names of the tables that the rules look values up in.
    tables: Pool,
    patterns: Pool,
    formats: Pool,
    specs: Pool,
    functions: Pool,
    rules: Pool,
    blocks: Pool,
}

impl rust::Names for Output {
    fn table(&mut self, name: &str) -> usize {
        self.tables.add(name.into())
    }

    fn pattern(&mut self, source: &str) -> usize {
        self.patterns.add(format!("Pattern::new({source:?})"))
    }
}

fn list<T: Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<_> = items.into_iter().map(|item| item.to_string()).collect();
    format!("&[{}]", items.join(", "))
}

fn path(path: &dsl::Path) -> String {
    format!("Path {{ up: {}, id: {:?} }}", path.up, path.id)
}

impl Output {
    fn format(&mut self, format: &Format) -> usize {
        let Format { nature, pattern, min, max, values, meanings, tables } = format;
        let pattern = pattern.as_ref().map(|source| rust::Names::pattern(self, source));
        let pattern = pattern.map_or_else(|| "None".into(), |at| format!("Some(&PATTERNS[{at}])"));
        self.formats.add(format!(
            "Format {{ nature: Nature::{nature:?}, pattern: {pattern}, min: {min}, max: {max}, \
             values: &{values:?}, meanings: &{meanings:?}, tables: &{tables:?} }}"
        ))
    }

    fn spec(&mut self, id: &str, Spec { name, usage, format }: &Spec) -> usize {
        let format = self.format(format);
        self.specs.add(format!(
            "Spec {{ id: {id:?}, name: {name:?}, usage: Usage::{usage:?}, \
             format: &FORMATS[{format}] }}"
        ))
    }

    fn test(&mut self, test: &Test) -> Result<String> {
        let (expr, operands) = match test {
            Test::Unique => return Ok("Test::Unique".into()),
            Test::Java(function) => return Ok(format!("Test::Native(java::{function})")),
            Test::Dsl { expr, operands } => (expr, operands),
        };
        let source = cel::condition(expr, 0);
        let body = rust::compile(&source, self).with_context(|| source.clone())?;
        let function = self.functions.add(format!(
            "// {source}\nfn rule_NUMBER(s: &Scope<'_>) -> Result<bool> {{\n    {body}\n}}\n"
        ));
        let operands = operands.iter().map(|operand| match operand {
            Operand::Single(at) => format!("Operand::Single({})", path(at)),
            Operand::BesideSubject(id) => format!("Operand::BesideSubject({id:?})"),
        });
        Ok(format!("Test::Cel {{ run: rule_{function}, operands: {} }}", list(operands)))
    }

    fn rule(&mut self, rule: &Rule) -> Result<usize> {
        let Rule { code, severity, message, subject, fallback, fields, test } = rule;
        let test = self.test(test).with_context(|| code.clone())?;
        let fields: Vec<_> = fields.iter().collect();
        Ok(self.rules.add(format!(
            "Rule {{ code: {code:?}, severity: Severity::{severity:?}, message: {message:?}, \
             subject: {}, fallback: {}, fields: &{fields:?}, test: {test} }}",
            path(subject),
            path(fallback)
        )))
    }

    fn block(&mut self, id: &str, block: &Block) -> Result<usize> {
        let Block { name, parent, children, order, min, max, forbidden, fields, rules } = block;
        let fields: Vec<_> = fields.iter().map(|(id, spec)| self.spec(id, spec)).collect();
        let fields = list(fields.iter().map(|at| format!("&SPECS[{at}]")));
        let rules = rules.iter().map(|Active { rule, if_absent }| {
            let rule = self.rule(rule)?;
            Ok(format!("Active {{ rule: &RULES[{rule}], if_absent: {if_absent} }}"))
        });
        let rules = list(rules.collect::<Result<Vec<_>>>()?);
        Ok(self.blocks.add(format!(
            "Block {{ id: {id:?}, name: {name:?}, parent: {parent:?}, children: &{children:?}, \
             order: {order}, min: {min}, max: {max:?}, forbidden: {forbidden}, \
             fields: Fields({fields}), rules: {rules} }}"
        )))
    }

    fn blocks(&mut self, blocks: &Blocks) -> Result<String> {
        let blocks = blocks.iter().map(|(id, block)| self.block(id, block));
        let blocks = blocks.collect::<Result<Vec<_>>>()?;
        Ok(format!("Blocks({})", list(blocks.iter().map(|at| format!("&BLOCKS[{at}]")))))
    }

    /// Everything in a norm except its tables.
    fn norm(&mut self, norm: &Norm) -> Result<String> {
        let allowed = rust::Names::pattern(self, &norm.allowed);
        let base = self.blocks(&norm.base)?;
        let mut profiles = Vec::new();
        for profile in &norm.profiles {
            let keys = profile.keys.iter().map(|(id, values)| format!("({id:?}, &{values:?})"));
            let blocks = self.blocks(&profile.blocks)?;
            profiles.push(format!("Profile {{ keys: {}, blocks: {blocks} }}", list(keys)));
        }
        Ok(format!(
            "edition: Edition::{}, release: {:?}, allowed: &PATTERNS[{allowed}], base: {base}, profiles: {}",
            norm.edition.name,
            norm.edition.release,
            list(profiles)
        ))
    }
}

/// The Rust source of the norms in the DSN-Val archives, in the order of `EDITIONS`.
/// src/norm.rs includes it.
pub fn generate(archives: &[Vec<u8>]) -> Result<String> {
    let norms = EDITIONS.into_iter().zip(archives).map(|(edition, archive)| {
        Norm::load(edition, archive).with_context(|| format!("in DSN-Val {}", edition.release))
    });
    let norms = norms.collect::<Result<Vec<_>>>()?;
    let mut output = Output::default();
    let parts = norms.iter().map(|norm| output.norm(norm)).collect::<Result<Vec<_>>>()?;
    let mut tables = Pool::default();
    let editions = norms.iter().zip(parts).map(|(norm, rest)| {
        let own = output.tables.items.iter().map(|name| {
            let values = norm.tables.get(name).into_iter().flatten();
            let values: Vec<_> = values.map(String::as_str).collect();
            format!("&TABLES[{}]", tables.add(format!("Table({:?})", values.join("\n"))))
        });
        format!("Norm {{ {rest}, tables: {} }}", list(own))
    });
    let editions: Vec<_> = editions.collect();
    let mut text =
        String::from("// Generated from the official norms. Never commit or publish it.\n");
    text += &tables.write("TABLES", "Table");
    for (pool, name, kind) in [
        (&output.patterns, "PATTERNS", "Pattern"),
        (&output.formats, "FORMATS", "Format"),
        (&output.specs, "SPECS", "Spec"),
        (&output.rules, "RULES", "Rule"),
        (&output.blocks, "BLOCKS", "Block"),
    ] {
        text += &pool.write(name, kind);
    }
    for (number, function) in output.functions.items.iter().enumerate() {
        text += &function.replacen("NUMBER", &number.to_string(), 1);
    }
    writeln!(text, "static NORMS: [Norm; {}] = [{}];", editions.len(), editions.join(",\n"))?;
    Ok(text)
}
