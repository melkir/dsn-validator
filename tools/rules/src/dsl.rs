//! Parser for the language in which the norm writes its rules.
use crate::norm::{Blocks, Nature, Operand, Tables, block_of, full_pattern};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use std::{
    collections::{BTreeSet, HashMap},
    sync::LazyLock,
    vec,
};

/// The table of values that share a row of the IVO table.
pub const PAIRS: &str = "IVO_PAIR";

/// Fields or blocks: climb from a block, then search everything below.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    /// A quantified occurrence, or the block that runs the rule.
    pub from: Option<usize>,
    pub up: usize,
    pub id: String,
}

/// How to compare two values.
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

#[derive(Clone, Debug)]
pub enum Value {
    Literal(String),
    Field(Path),
    /// The first occurrence, where `Field` rejects repeats.
    First(Path),
    /// Skips the rule when absent.
    Required(Box<Value>),
    Apply(Function, Box<Value>),
    Concat(Box<[Value; 2]>),
    /// The same for a function that ignores an incomplete pair.
    ConcatBoth(Box<[Value; 2]>),
    /// The function of Rust for an operator.
    Math(&'static str, Box<[Value; 2]>),
    Sum(Path),
    DaysBetween(Box<[Value; 2]>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Function {
    Lower,
    Length,
    /// The start and length of a part, or everything that remains.
    Slice(usize, Option<usize>),
    /// Parts of a date, absent when it is unusable.
    Month,
    MonthYear,
    Year,
    /// Dates derived from another. An unusable date stays as it is, so that
    /// comparing it still skips the rule.
    MonthStart,
    MonthEnd(u32),
    AddDays(i32),
}

#[derive(Clone, Copy)]
pub enum Quantifier {
    All,
    Any,
}

#[derive(Clone)]
pub enum Expr {
    /// The test of `Ordering` to make. False when a value is absent, even for inequality.
    Compare(Kind, &'static str, [Value; 2]),
    In(Kind, Value, Vec<String>),
    Lookup(String, Value),
    /// A function on one value, by its name in the norm.
    Check(String, Value),
    Matches(String, Value),
    Present(Path),
    SameBlock(Path, Path),
    Not(Box<Expr>),
    Logic(Quantifier, Vec<Expr>),
    Implies(Box<[Expr; 2]>),
    Iff(Box<[Expr; 2]>),
    Quantified(Quantifier, Path, Box<Expr>),
    /// The block of the rule holds a field other than these.
    OtherField([String; 2]),
    /// A period code and the month that bounds it.
    AllocationPeriod([Value; 2]),
    /// Whether one of two declarations replaces the other.
    Replacement(Path, Path),
}

/// Anything that the language can write between two operators.
#[derive(Clone)]
enum Term {
    Bool(Expr),
    Value(Value, Kind),
    Block(Path),
}

/// What the rules can refer to.
pub struct Language<'a> {
    pub blocks: &'a Blocks,
    pub aliases: &'a HashMap<&'a str, &'a str>,
    pub sets: &'a HashMap<&'a str, Vec<String>>,
    pub tables: &'a Tables,
}

struct Parser<'a> {
    language: &'a Language<'a>,
    /// The block that runs the rule.
    owner: Path,
    subject: &'a str,
    tokens: vec::IntoIter<&'a str>,
    names: Vec<(&'a str, Term)>,
    /// How many quantifiers enclose the current token.
    depth: usize,
}

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = concat!(
        r"S[0-9]{2}\.G[0-9]{2}\.[0-9]{2}(?:\.[0-9]{3})?|[0-9]+(?:\.[0-9]+)?|@[A-Za-z0-9_.-]+",
        r"|[$]?[A-Za-z0-9_]+|'[^']*'|<=>|=>|!=|<=|>=|[^ \t\r\n]"
    );
    Regex::new(pattern).expect("a constant pattern")
});

/// A rule, with the fields that it names.
pub struct Parsed {
    pub expr: Expr,
    pub operands: Vec<Operand>,
    pub fields: BTreeSet<String>,
}

impl Language<'_> {
    /// A block and its ancestors, nearest first.
    fn ancestors<'a>(&'a self, block: &'a str) -> impl Iterator<Item = &'a str> {
        std::iter::successors(Some(block), |block| Some(&self.blocks.get(*block)?.parent))
    }

    /// The way from a block to the nearest place that contains a field or block.
    pub fn climb(&self, from: &Path, id: &str) -> Result<Path> {
        let target = block_of(id);
        let mut open = self.ancestors(&from.id);
        let up = open.position(|open| self.ancestors(target).any(|block| block == open));
        ensure!(self.blocks.contains_key(target), "unknown block {id}");
        Ok(Path { from: from.from, up: from.up + up.context("unrelated block")?, id: id.into() })
    }

    /// What an identifier stands for after another block. DSN-Val reads the first
    /// occurrence of a block that should not repeat, even if it does.
    fn follow(&self, from: &Path, id: &str) -> Result<Term> {
        let path = self.climb(from, id)?;
        let root = self.ancestors(&from.id).nth(path.up - from.up).unwrap_or_default();
        let single = root != block_of(id) && self.single(root, block_of(id));
        Ok(match self.term(path)? {
            Term::Value(Value::Field(path), kind) if single => {
                Term::Value(Value::First(path), kind)
            }
            term @ (Term::Bool(_) | Term::Value(..) | Term::Block(_)) => term,
        })
    }

    /// Whether a block occurs at most once below another.
    fn single(&self, root: &str, block: &str) -> bool {
        let mut below = self.ancestors(block).take_while(|block| *block != root);
        below.all(|block| self.blocks.get(block).is_some_and(|b| b.max == Some(1)))
    }

    /// Where to look for an unusable value of a field, if that place is unique.
    fn operand(&self, owner: &Path, subject: &str, id: &str) -> Result<Option<Operand>> {
        let mut path = self.climb(owner, id)?;
        let root = self.ancestors(&owner.id).nth(path.up).unwrap_or_default();
        // DSN-Val finds the first occurrence of a block that should not repeat,
        // even when the rule runs on another one.
        let own = self.blocks.get(&owner.id).filter(|_| block_of(id) == owner.id);
        if own.is_some_and(|own| own.max == Some(1) && self.blocks.contains_key(&own.parent)) {
            path.up += 1;
        }
        Ok(if self.single(root, block_of(id)) {
            Some(Operand::Single(path))
        } else if block_of(id) == block_of(subject) {
            Some(Operand::BesideSubject(id.into()))
        } else {
            None
        })
    }

    /// Where to report a missing field: its block if that is unique, or the
    /// block that holds both the field and the owner.
    pub fn fallback(&self, owner: &Path, subject: &str) -> Result<Path> {
        let block = block_of(subject);
        let path = self.climb(owner, block)?;
        let root = self.ancestors(&owner.id).nth(path.up).unwrap_or_default();
        Ok(if path.up == 0 && self.single(root, block) {
            path
        } else if root == block {
            owner.clone()
        } else {
            self.climb(owner, root)?
        })
    }

    pub fn parse(&self, owner: &str, subject: &str, text: &str) -> Result<Parsed> {
        let owner = Path { from: None, up: 0, id: owner.into() };
        let resolve = |token: &'_ str| match token.strip_prefix('@') {
            Some(alias) => self.aliases.get(alias).copied(),
            None => (token == "$rub").then_some(subject),
        };
        let tokens = TOKEN.find_iter(text).map(|token| token.as_str());
        let tokens: Vec<_> = tokens.map(|t| resolve(t).unwrap_or(t)).collect();
        let fields = tokens.iter().filter(|token| token.len() == 14 && token.starts_with('S'));
        let fields: BTreeSet<_> = fields.map(|id| String::from(*id)).collect();
        let operands = fields.iter().map(|id| self.operand(&owner, subject, id));
        let operands = operands.filter_map(Result::transpose).collect::<Result<_>>()?;
        let mut parser = Parser {
            language: self,
            owner,
            subject,
            tokens: tokens.into_iter(),
            names: Vec::new(),
            depth: 0,
        };
        let expr = parser.boolean(0)?;
        ensure!(parser.peek().is_empty(), "unexpected {}", parser.peek());
        Ok(Parsed { expr, operands, fields })
    }

    /// What an identifier stands for at the end of a path.
    fn term(&self, path: Path) -> Result<Term> {
        let block = self.blocks.get(block_of(&path.id)).context("unknown block")?;
        if path.id.len() == 10 {
            return Ok(Term::Block(path));
        }
        let field = block.fields.get(&path.id);
        let kind = match field.context("unknown field")?.format.nature {
            Nature::Numeric => Kind::Number,
            Nature::Date => Kind::Date,
            Nature::Text | Nature::Enumeration | Nature::ExternalReferential => Kind::Text,
        };
        Ok(Term::Value(Value::Field(path), kind))
    }
}

impl Term {
    fn path(self) -> Result<Path> {
        match self {
            Self::Block(path) | Self::Value(Value::Field(path) | Value::First(path), _) => Ok(path),
            Self::Bool(_) | Self::Value(..) => bail!("expected a field or a block"),
        }
    }

    fn literal(self) -> Result<String> {
        let Self::Value(Value::Literal(text), _) = self else { bail!("expected a constant") };
        Ok(text)
    }
}

fn apply(function: Function, value: Value) -> Value {
    Value::Apply(function, value.into())
}

fn compare(left: (Value, Kind), operator: &str, right: (Value, Kind)) -> Result<Expr> {
    let holds = match operator {
        "=" => "is_eq",
        "!=" => "is_ne",
        "<" => "is_lt",
        "<=" => "is_le",
        ">" => "is_gt",
        ">=" => "is_ge",
        _ => bail!("cannot use {operator} on values"),
    };
    // DSN-Val compares the texts of two fields unless their order matters.
    let plain = |(value, kind): &(Value, Kind)| {
        *kind == Kind::Text || matches!(value, Value::Field(_) | Value::First(_))
    };
    let same = matches!(operator, "=" | "!=") && plain(&left) && plain(&right);
    let kinds = [Kind::Digits, Kind::Date, Kind::Number].into_iter();
    let kind = kinds.filter(|_| !same).find(|kind| [left.1, right.1].contains(kind));
    // A comparison involving a day offset requires both operands.
    let shifted = |value: &Value| matches!(value, Value::Apply(Function::AddDays(_), _));
    let mut parts = [left.0, right.0];
    if parts.iter().any(shifted) {
        parts = parts.map(|value| Value::Required(value.into()));
    }
    Ok(Expr::Compare(kind.unwrap_or(Kind::Text), holds, parts))
}

fn math(left: (Value, Kind), function: &'static str, right: (Value, Kind)) -> Term {
    let parts = [left.0, right.0];
    let (parts, kind) = if [left.1, right.1].contains(&Kind::Digits) {
        (parts, Kind::Digits)
    } else {
        (parts.map(|v| Value::Required(Box::new(v))), Kind::Number)
    };
    Term::Value(Value::Math(function, parts.into()), kind)
}

fn combine(left: Term, operator: &str, right: Term) -> Result<Term> {
    use Term::{Block, Bool, Value};
    Ok(match (left, operator, right) {
        (Bool(left), "=>", Bool(right)) => Bool(Expr::Implies([left, right].into())),
        (Bool(left), "=" | "<=>", Bool(right)) => Bool(Expr::Iff([left, right].into())),
        (Block(left), "=", Block(right)) => Bool(Expr::SameBlock(left, right)),
        (Block(left), "!=", Block(right)) => Bool(Expr::Not(Expr::SameBlock(left, right).into())),
        (Value(a, x), "+", Value(b, y)) => math((a, x), "Add::add", (b, y)),
        (Value(a, x), "-", Value(b, y)) => math((a, x), "Sub::sub", (b, y)),
        (Value(a, x), "*", Value(b, y)) => math((a, x), "Mul::mul", (b, y)),
        (Value(a, x), "/", Value(b, y)) => math((a, x), "Div::div", (b, y)),
        (Value(a, x), _, Value(b, y)) => Bool(compare((a, x), operator, (b, y))?),
        _ => bail!("cannot use {operator} here"),
    })
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &'a str {
        self.tokens.as_slice().first().copied().unwrap_or("")
    }

    fn next(&mut self) -> Result<&'a str> {
        self.tokens.next().context("unexpected end")
    }

    fn accept(&mut self, token: &str) -> bool {
        self.peek() == token && self.tokens.next().is_some()
    }

    fn expect(&mut self, token: &str) -> Result<()> {
        ensure!(self.accept(token), "expected {token} before {}", self.peek());
        Ok(())
    }

    fn boolean(&mut self, minimum: u8) -> Result<Expr> {
        match self.term(minimum)? {
            Term::Bool(expr) => Ok(expr),
            Term::Block(_) | Term::Value(..) => {
                bail!("expected a condition before {}", self.peek())
            }
        }
    }

    /// Everything that binds at least as tightly as `minimum`.
    fn term(&mut self, minimum: u8) -> Result<Term> {
        let mut left = self.operand()?;
        loop {
            let operator = self.peek();
            let level = match operator {
                "<=>" => 1,
                "=>" => 2,
                "or" => 3,
                "and" => 4,
                "=" | "!=" | "<" | "<=" | ">" | ">=" | "in" => 5,
                "+" | "-" => 6,
                "*" | "/" => 7,
                _ => break,
            };
            if level < minimum {
                break;
            }
            self.next()?;
            left = match operator {
                "in" => self.membership(left)?,
                "and" | "or" => {
                    let Term::Bool(first) = left else {
                        bail!("expected condition before {operator}")
                    };
                    let mut terms = vec![first, self.boolean(level + 1)?];
                    while self.accept(operator) {
                        terms.push(self.boolean(level + 1)?);
                    }
                    let mode = if operator == "and" { Quantifier::All } else { Quantifier::Any };
                    Term::Bool(Expr::Logic(mode, terms))
                }
                _ => {
                    // Only implications group from the right.
                    let right = self.term(if level == 2 { level } else { level + 1 })?;
                    combine(left, operator, right)?
                }
            };
        }
        Ok(left)
    }

    /// A named set, or a list such as {'01', '02'}.
    fn membership(&mut self, left: Term) -> Result<Term> {
        let Term::Value(value, kind) = left else {
            bail!("expected a value before in");
        };
        let token = self.next()?;
        let items = if let Some(name) = token.strip_prefix('@') {
            self.language.sets.get(name).context("unknown set")?.clone()
        } else {
            let mut items = Vec::new();
            while !matches!(self.peek(), "}" | "") {
                items.push(self.next()?.trim_matches('\'').to_string());
                self.accept(",");
            }
            self.expect("}")?;
            items
        };
        let kind = if kind == Kind::Digits { kind } else { Kind::Text };
        Ok(Term::Bool(Expr::In(kind, value, items)))
    }

    fn operand(&mut self) -> Result<Term> {
        let token = self.next()?;
        let literal = |text: &str, kind| Ok(Term::Value(Value::Literal(text.into()), kind));
        match token {
            "(" => {
                let term = self.term(0)?;
                self.expect(")")?;
                Ok(term)
            }
            "not" => Ok(Term::Bool(Expr::Not(self.boolean(5)?.into()))),
            "every" => self.quantify(Quantifier::All),
            "some" => self.quantify(Quantifier::Any),
            "let" => self.definitions(),
            "-" => literal(&format!("-{}", self.next()?), Kind::Number),
            _ if token.starts_with('\'') => literal(token.trim_matches('\''), Kind::Text),
            _ if token.starts_with('@') => literal(token.trim_matches('@'), Kind::Text),
            _ if token.starts_with(|c: char| c.is_ascii_digit()) => literal(token, Kind::Number),
            _ if self.accept("(") => self.call(token).with_context(|| format!("in {token}")),
            _ => self.reference(token),
        }
    }

    /// A field, a block, or a name followed by either.
    fn reference(&mut self, token: &'a str) -> Result<Term> {
        let mut term = match token.strip_prefix('$') {
            Some("root") => Term::Block(self.owner.clone()),
            Some(name) => {
                let known = self.names.iter().rev().find(|(known, _)| *known == name);
                known.with_context(|| format!("unknown name {name}"))?.1.clone()
            }
            None => self.language.follow(&self.owner, token)?,
        };
        while let Term::Block(from) = &term
            && self.accept(":")
        {
            term = self.language.follow(from, self.next()?)?;
        }
        Ok(term)
    }

    /// `every x:BLOCK, y:$x:BLOCK satisfies condition`, where x defaults to self.
    fn quantify(&mut self, quantifier: Quantifier) -> Result<Term> {
        let known = self.names.len();
        let mut sources = Vec::new();
        loop {
            let (mut name, mut token) = ("self", self.next()?);
            if !token.starts_with('$') && self.accept(":") {
                (name, token) = (token, self.next()?);
            }
            let source = self.reference(token)?.path()?;
            let variable = Path { from: Some(self.depth), up: 0, id: source.id.clone() };
            self.names.push((name, self.language.term(variable)?));
            self.depth += 1;
            sources.push(source);
            if !self.accept(",") {
                break;
            }
        }
        self.expect("satisfies")?;
        let mut body = self.boolean(4)?;
        if self.accept("=>") {
            body = Expr::Implies([body, self.boolean(2)?].into());
        }
        self.names.truncate(known);
        self.depth -= sources.len();
        let sources = sources.into_iter().rev();
        Ok(Term::Bool(
            sources.fold(body, |body, source| Expr::Quantified(quantifier, source, body.into())),
        ))
    }

    /// `let x := value, y := value inexpr condition`
    fn definitions(&mut self) -> Result<Term> {
        let known = self.names.len();
        loop {
            let name = self.next()?;
            self.expect(":")?;
            self.expect("=")?;
            let value = self.term(6)?;
            self.names.push((name, value));
            if !self.accept(",") {
                break;
            }
        }
        self.expect("inexpr")?;
        let body = self.term(0)?;
        self.names.truncate(known);
        Ok(body)
    }

    fn argument(&mut self) -> Result<Term> {
        let term = self.term(0)?;
        ensure!(self.accept(",") || self.peek() == ")", "expected comma or )");
        Ok(term)
    }

    fn value(&mut self) -> Result<Value> {
        let Term::Value(value, _) = self.argument()? else { bail!("expected a value") };
        Ok(value)
    }

    fn pair(&mut self) -> Result<[Value; 2]> {
        Ok([self.value()?, self.value()?])
    }

    fn call(&mut self, name: &str) -> Result<Term> {
        use Function::{
            AddDays, Length, Lower, Month, MonthEnd, MonthStart, MonthYear, Slice, Year,
        };
        use Term::{Bool, Value as Val};
        let term = match name {
            "isPresent" => Bool(Expr::Present(self.argument()?.path()?)),
            "isAbsent" => Bool(Expr::Not(Expr::Present(self.argument()?.path()?).into())),
            "isInExternalRef" => {
                let name = self.argument()?.literal()?;
                let table = self.table(name)?;
                let mut value = self.value()?;
                // For these payment fields, skip the lookup rule if the organization is absent.
                if table == "REF_PREV"
                    && matches!(self.subject, "S21.G00.20.004" | "S21.G00.20.005")
                    && matches!(&value, Value::Field(path) | Value::First(path) if path.id == "S21.G00.20.001")
                {
                    value = Value::Required(value.into());
                }
                Bool(Expr::Lookup(table, value))
            }
            "isInExternalRefConcat" => {
                let columns = [self.argument()?.literal()?, self.argument()?.literal()?];
                ensure!(columns == ["REF_IVO_COL1", "REF_IVO_COL3"], "unknown pair");
                Bool(Expr::Lookup(self.table(PAIRS.into())?, self.value()?))
            }
            "isSiret_WithSirenNic" => {
                let siret = Value::ConcatBoth(self.pair()?.into());
                Bool(Expr::Check("isSiret".into(), siret))
            }
            "matchesString" => {
                let value = self.value()?;
                Bool(Expr::Matches(full_pattern(&self.argument()?.literal()?)?, value))
            }
            "startsWith" => {
                let (value, prefix) = (self.value()?, self.argument()?.literal()?);
                let start = apply(Slice(1, Some(prefix.chars().count())), value);
                Bool(Expr::In(Kind::Text, start, vec![prefix]))
            }
            "sameMonth" => {
                let months = self.pair()?.map(|date| apply(MonthYear, date));
                Bool(Expr::Compare(Kind::Text, "is_eq", months))
            }
            // Despite its name, this function requires a strictly later month.
            "isDateMMAAAALaterOrEqual" => Bool(Expr::Compare(Kind::Month, "is_gt", self.pair()?)),
            "isValidPeriodeAffectationCode" => Bool(Expr::AllocationPeriod(self.pair()?)),
            "otherFieldinConteneur" => {
                ensure!(self.argument()?.path()? == self.owner, "expected $root");
                Bool(Expr::OtherField([self.argument()?.literal()?, self.argument()?.literal()?]))
            }
            "annuleRemplace" => {
                Bool(Expr::Replacement(self.argument()?.path()?, self.argument()?.path()?))
            }
            "firstAlphaNum" => Val(Value::First(self.argument()?.path()?), Kind::Text),
            "sigma_external" => Val(Value::Sum(self.argument()?.path()?), Kind::Number),
            "concat" => Val(Value::Concat(self.pair()?.into()), Kind::Text),
            "diffDate" => Val(Value::DaysBetween(self.pair()?.into()), Kind::Number),
            "digit" | "digitStr" | "substring" => {
                let (value, start) = (self.value()?, self.argument()?.literal()?.parse()?);
                // The only computed length reaches the end of the text.
                let length = if self.peek() == ")" {
                    None
                } else {
                    self.argument()?.literal().ok().and_then(|n| n.parse().ok())
                };
                let part = apply(Slice(start, length), value);
                match name {
                    "digit" => Val(Value::Required(part.into()), Kind::Number),
                    "digitStr" => Val(part, Kind::Digits),
                    _ => Val(part, Kind::Text),
                }
            }
            "addDays" | "subDays" => {
                let (date, days) = (self.value()?, self.argument()?.literal()?.parse::<i32>()?);
                let days = if name == "subDays" { -days } else { days };
                Val(apply(AddDays(days), date), Kind::Date)
            }
            // Only the last day of the resulting month is ever used.
            "addMonths" => {
                let (date, months) = (self.value()?, self.argument()?.literal()?.parse()?);
                Val(apply(MonthEnd(months), date), Kind::Date)
            }
            "stringToDate" | "dateFromString" | "getValueOfMessageFieldDate" => {
                Val(self.value()?, Kind::Date)
            }
            "doubleFromStr" => Val(self.value()?, Kind::Number),
            "toLowerCase" => Val(apply(Lower, self.value()?), Kind::Text),
            "stringLength" => Val(apply(Length, self.value()?), Kind::Number),
            "month" => Val(apply(Month, self.value()?), Kind::Text),
            "monthAndYear" => Val(apply(MonthYear, self.value()?), Kind::Text),
            "yearFromDate" => Val(apply(Year, self.value()?), Kind::Digits),
            "firstDayOfMonth" => Val(apply(MonthStart, self.value()?), Kind::Date),
            "lastDayOfMonth" => Val(apply(MonthEnd(0), self.value()?), Kind::Date),
            // The compiler of the engine rejects a function that it does not have.
            _ => Bool(Expr::Check(name.into(), self.value()?)),
        };
        self.expect(")")?;
        Ok(term)
    }

    fn table(&self, name: String) -> Result<String> {
        ensure!(self.language.tables.contains_key(&name), "unknown table {name}");
        Ok(name)
    }
}
