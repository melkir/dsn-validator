//! The norms as the build stores them for the engine. tools/rules writes them and
//! src/data.rs reads them, so both always agree on their form.
//!
//! What several items share is stored once, and they refer to it by its place. Fields and
//! blocks are numbers, which are places in the names of the engine.
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
pub struct Norms<'a> {
    /// The values of each reference table, sorted, one per line.
    #[serde(borrow)]
    pub tables: Vec<&'a str>,
    pub formats: Vec<Format<'a>>,
    pub specs: Vec<Spec<'a>>,
    pub rules: Vec<Rule<'a>>,
    pub blocks: Vec<Block<'a>>,
    /// From the oldest.
    pub editions: [Edition<'a>; 2],
}

#[derive(Deserialize, Serialize)]
pub struct Edition<'a> {
    pub name: &'a str,
    pub release: &'a str,
    /// The pattern of the characters allowed in every value.
    pub allowed: usize,
    /// The blocks before the changes that each kind of declaration makes.
    pub base: Vec<usize>,
    #[serde(borrow)]
    pub profiles: Vec<Profile<'a>>,
    pub tables: Vec<usize>,
}

/// The norm for one kind of declaration.
#[derive(Deserialize, Serialize)]
pub struct Profile<'a> {
    /// The values that select it, by field.
    #[serde(borrow)]
    pub keys: Vec<(u16, Vec<&'a str>)>,
    pub blocks: Vec<usize>,
}

#[derive(Clone, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Block<'a> {
    pub number: u16,
    pub name: &'a str,
    /// Nothing at the top of the file.
    pub parent: Option<u16>,
    pub children: Vec<u16>,
    pub order: usize,
    pub min: usize,
    pub max: Option<usize>,
    pub forbidden: bool,
    pub fields: Vec<usize>,
    pub rules: Vec<Active>,
}

#[derive(Clone, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Spec<'a> {
    pub number: u16,
    pub name: &'a str,
    pub usage: Usage,
    pub format: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Usage {
    Mandatory,
    Conditional,
    Optional,
    Forbidden,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Nature {
    Text,
    Numeric,
    Date,
    Enumeration,
    ExternalReferential,
}

/// What a value may look like.
#[derive(Clone, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Format<'a> {
    pub nature: Nature,
    pub pattern: Option<usize>,
    pub min: usize,
    pub max: usize,
    #[serde(borrow)]
    pub values: Vec<&'a str>,
    /// What each of the values means.
    pub meanings: Vec<&'a str>,
    pub tables: Vec<&'a str>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// DSN-Val rejects the declaration.
    Error,
    Warning,
}

#[derive(Clone, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Rule<'a> {
    pub code: &'a str,
    pub severity: Severity,
    pub message: &'a str,
    pub subject: Path,
    /// Where to report the absence of the subject.
    pub fallback: Path,
    /// The fields that it names, if the norm says so.
    #[serde(borrow)]
    pub fields: Vec<&'a str>,
    pub test: Test,
}

/// Fields or blocks: climb from the block that runs the rule, then search below.
#[derive(Clone, Copy, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Path {
    pub up: usize,
    pub number: u16,
}

#[derive(Clone, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Test {
    /// A function that the build writes.
    Compiled {
        function: usize,
        /// Fields whose unusable values silence the rule.
        operands: Vec<Operand>,
    },
    /// The subject never repeats inside the block that runs the rule.
    Unique,
    /// A function of src/java.rs.
    Native(usize),
}

/// A field that a rule names.
#[derive(Clone, Copy, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Operand {
    Single(Path),
    /// Repeats, so only the occurrence next to the subject counts.
    BesideSubject(u16),
}

/// A rule of one profile.
#[derive(Clone, Copy, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Active {
    pub rule: usize,
    /// The subject is forbidden, which already covers its presence.
    pub if_absent: bool,
}

impl<'a> Norms<'a> {
    pub fn write(&self) -> Result<Vec<u8>> {
        Ok(postcard::to_vec(self)?)
    }

    /// The texts stay where they are in the data.
    pub fn read(data: &'a [u8]) -> Result<Self> {
        Ok(postcard::from_bytes(data)?)
    }
}
