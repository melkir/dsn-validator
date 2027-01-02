//! What the norms say. tools/rules compiles this file too: it writes these types, and the
//! engine reads them as they are.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{marker::PhantomData, sync::OnceLock};

type Text = &'static str;

/// A yearly version of the norm, from the oldest.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Edition {
    P26V01,
    P27V01,
}

impl Edition {
    pub const ALL: [Self; 2] = [Self::P26V01, Self::P27V01];

    pub const fn name(self) -> Text {
        match self {
            Self::P26V01 => "P26V01",
            Self::P27V01 => "P27V01",
        }
    }

    /// The release of DSN-Val that the engine reproduces for this norm.
    pub const fn release(self) -> Text {
        match self {
            Self::P26V01 => "2026.1.0.20",
            Self::P27V01 => "2027.1.0.7",
        }
    }
}

/// What several items share is stored once: this is its place in the list of its type.
#[derive(Deserialize, Serialize)]
pub struct Ref<T>(pub u16, pub PhantomData<T>);

impl<T> Copy for Ref<T> {}

impl<T> Clone for Ref<T> {
    fn clone(&self) -> Self {
        *self
    }
}

/// The place of a field or block in `Norms::names`. Numbers are faster to compare and to look
/// up than identifiers.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Id(pub u16);

#[derive(Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Name {
    pub text: Text,
    /// The block of a field, or the block itself.
    pub block: Id,
}

/// 1210030001 for S21.G00.30.001, and nothing for what is not a field or a block. Names are in
/// this order, which puts blocks first.
pub fn digits(name: &str) -> Option<u32> {
    let shape = b"S00.G00.00.000";
    let mut pairs = name.bytes().zip(shape).filter(|_| matches!(name.len(), 10 | 14)).peekable();
    pairs.peek()?;
    pairs.try_fold(1, |number, (byte, shape)| match shape {
        b'0' => byte.is_ascii_digit().then(|| number * 10 + u32::from(byte - b'0')),
        _ => (byte == *shape).then_some(number),
    })
}

#[derive(Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Norms {
    /// Every block of both norms, then every field.
    pub names: Vec<Name>,
    pub patterns: Vec<Pattern>,
    pub tables: Vec<Table>,
    pub formats: Vec<Format>,
    pub rules: Vec<Rule>,
    pub blocks: Vec<Block>,
    pub editions: [Norm; 2],
}

/// A regular expression, prepared on first use.
#[derive(Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Pattern {
    pub source: Text,
    #[serde(skip)]
    pub regex: OnceLock<Option<Regex>>,
}

/// The values of a reference table, sorted, one per line.
#[derive(Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Table(pub Text);

#[derive(Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Norm {
    pub edition: Edition,
    /// The characters allowed in every value.
    pub allowed: Ref<Pattern>,
    /// The tables of this year, as the rules number them.
    pub tables: Vec<Ref<Table>>,
    /// The blocks before the changes that each kind of declaration makes.
    pub base: Blocks,
    /// Whether it has the field of each number.
    pub known: Vec<bool>,
    pub profiles: Vec<Profile>,
}

/// Blocks by number. Nothing for those that the norm does not have.
#[derive(Deserialize, Serialize)]
pub struct Blocks(pub Vec<Option<Ref<Block>>>);

/// The norm for one kind of declaration.
#[derive(Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Profile {
    /// The values that select it, by field.
    pub keys: Vec<(Id, Vec<Text>)>,
    pub blocks: Blocks,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Block {
    pub id: Id,
    pub name: Text,
    /// Nothing at the top of the file.
    pub parent: Option<Id>,
    pub children: Vec<Id>,
    pub order: usize,
    pub min: usize,
    pub max: Option<usize>,
    pub forbidden: bool,
    /// In the order of their identifiers.
    pub fields: Vec<Spec>,
    pub rules: Vec<Active>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Spec {
    pub id: Id,
    pub name: Text,
    pub usage: Usage,
    pub format: Ref<Format>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Usage {
    Mandatory,
    Conditional,
    Optional,
    Forbidden,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Nature {
    Text,
    Numeric,
    Date,
    Enumeration,
    ExternalReferential,
}

/// What a value may look like.
#[derive(Clone, Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Format {
    pub nature: Nature,
    pub pattern: Option<Ref<Pattern>>,
    pub min: usize,
    pub max: usize,
    pub values: Vec<Text>,
    /// What each of the values means.
    pub meanings: Vec<Text>,
    pub tables: Vec<Text>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// DSN-Val rejects the declaration.
    Error,
    Warning,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct Rule {
    pub text: RuleText,
    pub subject: Path,
    /// Where to report the absence of the subject.
    pub fallback: Path,
    pub test: Test,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub struct RuleText {
    pub code: Text,
    pub severity: Severity,
    pub message: Text,
    /// The fields that it names, or none when they are unknown.
    pub fields: Vec<Text>,
}

/// Fields or blocks: climb from the block that runs the rule, then search below.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Path {
    pub up: usize,
    pub id: Id,
}

#[derive(Clone, Deserialize, Serialize)]
pub enum Test {
    /// Written in the language of the norm.
    Compiled {
        /// Its place in the functions that the build writes.
        function: usize,
        /// Fields whose unusable values silence the rule.
        operands: Vec<Operand>,
    },
    /// The subject never repeats inside the block that runs the rule.
    Unique,
    /// Written in Java by DSN-Val, and in src/java.rs here.
    Native(Native),
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum Native {
    Activity,
    AttachmentPeriod,
    Base(Period, Fund),
    ChangeDepth,
    DeclarationTotal,
    FieldTotal,
    PayKinds,
    PaymentMonth,
    SingleChange,
}

/// The declarations whose contribution bases a rule is about.
#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
pub enum Period {
    Monthly,
    Termination,
}

/// The pension funds that such a rule is about.
#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
pub enum Fund {
    General,
    Special,
}

/// A field that a rule names.
#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum Operand {
    Single(Path),
    /// Repeats, so only the occurrence next to the subject counts.
    BesideSubject(Id),
}

/// A rule of one profile.
#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct Active {
    pub rule: Ref<Rule>,
    /// The subject is forbidden, which already covers its presence.
    pub if_absent: bool,
}

/// How a rule compares two values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Text,
    Number,
    Date,
    /// Numbers cut from a text. Unusable ones make the comparison false
    /// instead of skipping the rule.
    Digits,
    /// The same for the months MMYYYY.
    Month,
}
