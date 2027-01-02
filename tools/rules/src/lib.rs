//! Turns the norms of DSN-Val into Rust when the engine is built.
//!
//! Each rule goes from the language of the norm to Rust. Everything that
//! two editions or two kinds of declaration share is written once. The result holds
//! data of the norm, so it must stay out of Git.
mod dsl;
mod emf;
mod java;
#[path = "../../../src/model.rs"]
pub mod model;
mod norm;

use anyhow::{Context, Result};
use model::{
    Block, Blocks, Edition, Format, Id, Name, Norm, Norms, Pattern, Ref, Rule, Table, digits,
};
use norm::Source;
use regex::Regex;
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write,
    marker::PhantomData,
};

/// The norms for the engine. Both hold data of DSN-Val, so they must stay out of Git.
pub struct Generated {
    /// The rules in Rust, for src/eval.rs.
    pub code: String,
    /// Everything else, for src/norm.rs. The compiler takes seconds to check as many
    /// constants, and no time to embed bytes.
    pub data: Vec<u8>,
}

/// Different items of one type, each kept once.
struct Pool<T> {
    items: Vec<T>,
    known: HashMap<Vec<u8>, Ref<T>>,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self { items: Vec::new(), known: HashMap::new() }
    }
}

impl<T: Serialize> Pool<T> {
    fn add(&mut self, item: T) -> Ref<T> {
        let bytes = postcard::to_vec(&item).expect("plain data");
        *self.known.entry(bytes).or_insert_with(|| {
            self.items.push(item);
            let place = u16::try_from(self.items.len() - 1).expect("the norms have few items");
            Ref(place, PhantomData)
        })
    }

    fn get(&self, Ref(place, _): Ref<T>) -> &T {
        self.items.get(usize::from(place)).expect("only `add` makes places")
    }
}

/// What both norms share.
#[derive(Default)]
struct Output {
    /// Every block, then every field. Their places are their numbers.
    names: Vec<Name>,
    patterns: Pool<Pattern>,
    formats: Pool<Format>,
    /// The names of the tables that the rules look values up in.
    tables: Pool<String>,
    /// The bodies of the functions that rules run.
    functions: Pool<String>,
    rules: Pool<Rule>,
    blocks: Pool<Block>,
}

/// Rewrite a Java pattern that must match a whole text.
fn full_pattern(source: &str) -> Result<String> {
    // Java's default digit and whitespace classes are ASCII-only.
    let source = source.replace(r"\d", "[0-9]").replace(r"\s", r"[\x09-\x0d ]").replace(r"\/", "/");
    let source = format!(r"\A(?:{source})\z");
    Regex::new(&source)?;
    Ok(source)
}

impl Output {
    fn new(sources: &[Source]) -> Result<Self> {
        let names = sources.iter().flat_map(Source::names).map(|name| Some((digits(name)?, name)));
        let names =
            names.collect::<Option<BTreeMap<u32, &'static str>>>().context("a strange name")?;
        let numbers: HashMap<&str, Id> =
            (0..).map(Id).zip(names.values()).map(|(id, name)| (*name, id)).collect();
        let names = names.values().map(|text| {
            let block = numbers.get(text.get(..10)?)?;
            Some(Name { text, block: *block })
        });
        let names = names.collect::<Option<_>>().context("a field without a block")?;
        Ok(Self { names, ..Self::default() })
    }

    /// The number of a field or block.
    fn id(&self, name: &str) -> Result<Id> {
        let place = self.names.iter().position(|known| known.text == name);
        Ok(Id(place.with_context(|| format!("unknown {name}"))?.try_into()?))
    }

    fn name(&self, Id(place): Id) -> &Name {
        self.names.get(usize::from(place)).expect("only `id` makes numbers")
    }

    fn block_of(&self, id: Id) -> Id {
        self.name(id).block
    }

    /// The constant that holds the number of a field or block.
    fn constant(&self, id: Id) -> String {
        self.name(id).text.replace('.', "_")
    }

    fn pattern(&mut self, source: &str) -> Result<Ref<Pattern>> {
        let source = full_pattern(source)?.leak();
        Ok(self.patterns.add(Pattern { source, regex: <_>::default() }))
    }

    /// The blocks by number.
    fn blocks(&mut self, blocks: &BTreeMap<Id, Block>) -> Blocks {
        let last = blocks.keys().last().map_or(0, |id| id.0 + 1);
        let blocks = (0..last).map(|place| blocks.get(&Id(place)).cloned());
        Blocks(blocks.map(|block| Some(self.blocks.add(block?))).collect())
    }

    fn code(&self) -> Result<String> {
        let mut text =
            String::from("// Generated from the official norms. Never commit or publish it.\n");
        let keys: Vec<_> = self.names.iter().filter_map(|name| digits(name.text)).collect();
        writeln!(text, "pub static KEYS: [u32; {}] = {keys:?};", keys.len())?;
        for (place, name) in self.names.iter().enumerate() {
            writeln!(text, "pub const {}: Id = Id({place});", name.text.replace('.', "_"))?;
        }
        let functions = &self.functions.items;
        let names: Vec<_> = (0..functions.len()).map(|place| format!("rule_{place}")).collect();
        let (count, names) = (functions.len(), names.join(", "));
        writeln!(text, "pub static FUNCTIONS: [Condition; {count}] = [{names}];")?;
        for (place, body) in functions.iter().enumerate() {
            writeln!(text, "fn rule_{place}(s: &Scope<'_>) -> Result<bool> {{\n    {body}\n}}")?;
        }
        Ok(text)
    }
}

/// The norms in the DSN-Val archives, in the order of `Edition::ALL`.
pub fn generate(archives: &[Vec<u8>]) -> Result<Generated> {
    let sources = Edition::ALL.into_iter().zip(archives).map(|(edition, archive)| {
        Source::read(edition, archive).with_context(|| format!("in DSN-Val {}", edition.release()))
    });
    let sources = sources.collect::<Result<Vec<_>>>()?;
    let mut output = Output::new(&sources)?;
    let norms =
        sources.iter().map(|source| source.norm(&mut output)).collect::<Result<Vec<_>>>()?;
    let mut tables = Pool::default();
    let editions = norms.into_iter().map(|(norm, values)| {
        let own = output.tables.items.iter().map(|name| {
            let values: Vec<_> = values.get(name.as_str()).into_iter().flatten().cloned().collect();
            tables.add(Table(values.join("\n").leak()))
        });
        Norm { tables: own.collect(), ..norm }
    });
    let editions = editions.collect::<Vec<_>>().try_into().ok().context("not two editions")?;
    let code = output.code()?;
    let Output { names, patterns, formats, rules, blocks, .. } = output;
    let norms = Norms {
        names,
        patterns: patterns.items,
        tables: tables.items,
        formats: formats.items,
        rules: rules.items,
        blocks: blocks.items,
        editions,
    };
    Ok(Generated { code, data: postcard::to_vec(&norms)? })
}
