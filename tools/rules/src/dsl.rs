//! Turns the language in which the norm writes its rules into Rust that calls the functions of
//! src/eval.rs. The engine does not build if one of them is missing there.
use crate::{
    Output,
    model::{Block, Id, Kind, Nature, Operand, Path, Ref},
};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    iter::successors,
    sync::LazyLock,
    vec,
};

/// The table of values that share a row of the IVO table.
pub const PAIRS: &str = "IVO_PAIR";

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = concat!(
        r"S[0-9]{2}\.G[0-9]{2}\.[0-9]{2}(?:\.[0-9]{3})?|[0-9]+(?:\.[0-9]+)?|@[A-Za-z0-9_.-]+",
        r"|[$]?[A-Za-z0-9_]+|'[^']*'|<=>|=>|!=|<=|>=|[^ \t\r\n]"
    );
    Regex::new(pattern).expect("a constant pattern")
});

/// What the rules can refer to.
pub struct Language<'a> {
    pub blocks: &'a BTreeMap<Id, Block>,
    pub aliases: HashMap<&'a str, &'a str>,
    pub sets: HashMap<&'a str, Vec<&'a str>>,
    pub tables: &'a HashMap<&'a str, BTreeSet<String>>,
}

/// A path from a block that a quantifier visits, by its depth, or from the one that runs the
/// rule.
#[derive(Clone, PartialEq)]
struct Place {
    from: Option<usize>,
    path: Path,
}

/// Anything that the language can write between two operators, in Rust.
#[derive(Clone)]
enum Term {
    Bool(String),
    Value(Value),
    Block(Place),
}

#[derive(Clone)]
struct Value {
    code: String,
    kind: Kind,
    origin: Origin,
}

#[derive(Clone)]
enum Origin {
    Literal(String),
    Field(Place),
    DayOffset,
    Computed,
}

/// A rule, with the fields that it names.
pub struct Parsed<'a> {
    pub code: String,
    pub operands: Vec<Operand>,
    pub fields: BTreeSet<&'a str>,
}

struct Parser<'a, 'o> {
    language: &'a Language<'a>,
    output: &'o mut Output,
    /// The block that runs the rule.
    owner: Id,
    subject: &'a str,
    tokens: vec::IntoIter<&'a str>,
    names: Vec<(&'a str, Term)>,
    /// How many quantifiers enclose the current token.
    depth: usize,
}

impl Language<'_> {
    /// A block and its ancestors, nearest first. Nothing stands for the whole file.
    fn ancestors(&self, block: Id) -> impl Iterator<Item = Option<Id>> {
        successors(Some(Some(block)), |block| Some(self.blocks.get(&(*block)?)?.parent))
    }

    /// The way from a block to the nearest place that contains another, and this place.
    fn climb(&self, from: Id, target: Id) -> Result<(usize, Option<Id>)> {
        let mut open = self.ancestors(from).enumerate();
        open.find(|(_, open)| self.ancestors(target).any(|block| block == *open))
            .context("unrelated block")
    }

    /// The way from a block to a field or block.
    pub fn path(&self, output: &Output, from: Id, id: Id) -> Result<Path> {
        Ok(Path { up: self.climb(from, output.block_of(id))?.0, id })
    }

    /// Whether a block occurs at most once below another.
    fn single(&self, root: Option<Id>, block: Id) -> bool {
        let mut below = self.ancestors(block).take_while(|block| *block != root).flatten();
        below.all(|block| self.blocks.get(&block).is_some_and(|b| b.max == Some(1)))
    }

    /// Where to look for an unusable value of a field, if that place is unique.
    fn operand(
        &self,
        output: &Output,
        owner: Id,
        subject: &str,
        id: Id,
    ) -> Result<Option<Operand>> {
        let block = output.block_of(id);
        let (mut up, root) = self.climb(owner, block)?;
        // DSN-Val finds the first occurrence of a block that should not repeat,
        // even when the rule runs on another one.
        let own = self.blocks.get(&owner).filter(|_| block == owner);
        up += usize::from(own.is_some_and(|own| own.max == Some(1) && own.parent.is_some()));
        Ok(if self.single(root, block) {
            Some(Operand::Single(Path { up, id }))
        } else {
            (block == output.block_of(output.id(subject)?)).then_some(Operand::BesideSubject(id))
        })
    }

    /// Where to report a missing field: its block if that is unique, or the
    /// block that holds both the field and the owner.
    pub fn fallback(&self, owner: Id, block: Id) -> Result<Path> {
        let (up, root) = self.climb(owner, block)?;
        let here = up == 0 && self.single(root, block);
        Ok(match root {
            _ if here => Path { up, id: block },
            Some(root) if root != block => Path { up, id: root },
            _ => Path { up: 0, id: owner },
        })
    }

    pub fn parse<'a>(
        &'a self,
        output: &mut Output,
        owner: Id,
        subject: &'a str,
        text: &'a str,
    ) -> Result<Parsed<'a>> {
        let resolve = |token: &'a str| match token.strip_prefix('@') {
            Some(alias) => self.aliases.get(alias).copied().unwrap_or(token),
            None if token == "$rub" => subject,
            None => token,
        };
        let tokens: Vec<_> = TOKEN.find_iter(text).map(|token| resolve(token.as_str())).collect();
        let fields = tokens.iter().filter(|token| token.len() == 14 && token.starts_with('S'));
        let fields: BTreeSet<_> = fields.copied().collect();
        let operands = fields.iter().map(|id| self.operand(output, owner, subject, output.id(id)?));
        let operands = operands.filter_map(Result::transpose).collect::<Result<_>>()?;
        let (tokens, names) = (tokens.into_iter(), Vec::new());
        let mut parser = Parser { language: self, output, owner, subject, tokens, names, depth: 0 };
        let code = parser.boolean(0)?;
        ensure!(parser.peek().is_empty(), "unexpected {}", parser.peek());
        Ok(Parsed { code: format!("Ok({code})"), operands, fields })
    }
}

impl Term {
    fn place(self) -> Result<Place> {
        match self {
            Self::Block(place) | Self::Value(Value { origin: Origin::Field(place), .. }) => {
                Ok(place)
            }
            Self::Bool(_) | Self::Value(_) => bail!("expected a field or a block"),
        }
    }

    fn literal(self) -> Result<String> {
        match self {
            Self::Value(Value { origin: Origin::Literal(text), .. }) => Ok(text),
            Self::Bool(_) | Self::Value(_) | Self::Block(_) => bail!("expected a constant"),
        }
    }
}

impl Value {
    fn computed(kind: Kind, code: String) -> Self {
        Self { code, kind, origin: Origin::Computed }
    }

    fn literal(kind: Kind, text: &str) -> Self {
        Self { code: format!("literal({text:?})"), kind, origin: Origin::Literal(text.into()) }
    }

    /// Skips the rule when absent.
    fn required(self) -> Self {
        Self::computed(self.kind, format!("required({})?", self.code))
    }

    fn apply(self, kind: Kind, function: &str) -> Self {
        Self::computed(kind, format!("apply(Function::{function}, {})", self.code))
    }
}

fn compare(kind: Kind, test: &str, [left, right]: [Value; 2]) -> String {
    format!("compare(Kind::{kind:?}, Ordering::{test}, {}, {})?", left.code, right.code)
}

fn comparison(left: Value, operator: &str, right: Value) -> Result<Term> {
    let test = match operator {
        "=" => "is_eq",
        "!=" => "is_ne",
        "<" => "is_lt",
        "<=" => "is_le",
        ">" => "is_gt",
        ">=" => "is_ge",
        _ => bail!("cannot use {operator} on values"),
    };
    // DSN-Val compares the texts of two fields unless their order matters.
    let plain =
        |value: &Value| value.kind == Kind::Text || matches!(value.origin, Origin::Field(_));
    let same = matches!(operator, "=" | "!=") && plain(&left) && plain(&right);
    let kinds = [Kind::Digits, Kind::Date, Kind::Number].into_iter();
    let kind = kinds.filter(|_| !same).find(|kind| [left.kind, right.kind].contains(kind));
    // A comparison involving a day offset requires both operands.
    let mut parts = [left, right];
    if parts.iter().any(|value| matches!(value.origin, Origin::DayOffset)) {
        parts = parts.map(Value::required);
    }
    Ok(Term::Bool(compare(kind.unwrap_or(Kind::Text), test, parts)))
}

fn math(function: &str, mut parts: [Value; 2]) -> Term {
    let kind = if parts.iter().any(|value| value.kind == Kind::Digits) {
        Kind::Digits
    } else {
        parts = parts.map(Value::required);
        Kind::Number
    };
    let [left, right] = parts;
    Term::Value(Value::computed(kind, format!("math({function}, {}, {})?", left.code, right.code)))
}

/// The functions of one value, and what they give.
fn derived(name: &str) -> Option<(Kind, &'static str)> {
    Some(match name {
        "toLowerCase" => (Kind::Text, "Lower"),
        "stringLength" => (Kind::Number, "Length"),
        "month" => (Kind::Text, "Month"),
        "monthAndYear" => (Kind::Text, "MonthYear"),
        "yearFromDate" => (Kind::Digits, "Year"),
        "firstDayOfMonth" => (Kind::Date, "MonthStart"),
        "lastDayOfMonth" => (Kind::Date, "MonthEnd(0)"),
        _ => return None,
    })
}

impl<'a> Parser<'a, '_> {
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

    fn boolean(&mut self, minimum: u8) -> Result<String> {
        let Term::Bool(code) = self.term(minimum)? else {
            bail!("expected a condition before {}", self.peek())
        };
        Ok(code)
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
                _ => return Ok(left),
            };
            if level < minimum {
                return Ok(left);
            }
            self.next()?;
            left = if operator == "in" {
                self.membership(left)?
            } else {
                // Only implications group from the right.
                let right = self.term(if operator == "=>" { level } else { level + 1 })?;
                self.combine(left, operator, right)?
            };
        }
    }

    fn combine(&self, left: Term, operator: &str, right: Term) -> Result<Term> {
        Ok(match (left, right) {
            (Term::Bool(left), Term::Bool(right)) => Term::Bool(match operator {
                "and" => format!("({left} && {right})"),
                "or" => format!("({left} || {right})"),
                "=>" => format!("(!{left} || {right})"),
                "=" | "<=>" => format!("({left} == {right})"),
                _ => bail!("cannot use {operator} on conditions"),
            }),
            (Term::Block(left), Term::Block(right)) if matches!(operator, "=" | "!=") => {
                let (left, right) = (self.find(&left), self.find(&right));
                let not = if operator == "=" { "" } else { "!" };
                Term::Bool(format!("{not}({left} == {right})"))
            }
            (Term::Value(left), Term::Value(right)) => match operator {
                "+" => math("Add::add", [left, right]),
                "-" => math("Sub::sub", [left, right]),
                "*" => math("Mul::mul", [left, right]),
                "/" => math("Div::div", [left, right]),
                _ => comparison(left, operator, right)?,
            },
            _ => bail!("cannot use {operator} here"),
        })
    }

    /// A named set, or a list such as {'01', '02'}.
    fn membership(&mut self, left: Term) -> Result<Term> {
        let Term::Value(Value { code, kind, .. }) = left else {
            bail!("expected a value before in");
        };
        let items = if let Some(name) = self.next()?.strip_prefix('@') {
            self.language.sets.get(name).context("unknown set")?.clone()
        } else {
            let mut items = Vec::new();
            while !matches!(self.peek(), "}" | "") {
                items.push(self.next()?.trim_matches('\''));
                self.accept(",");
            }
            self.expect("}")?;
            items
        };
        let kind = if kind == Kind::Digits { kind } else { Kind::Text };
        Ok(Term::Bool(format!("member(Kind::{kind:?}, {code}, &{items:?})?")))
    }

    fn operand(&mut self) -> Result<Term> {
        let token = self.next()?;
        let literal = |kind, text: &str| Ok(Term::Value(Value::literal(kind, text)));
        match token {
            "(" => {
                let term = self.term(0)?;
                self.expect(")")?;
                Ok(term)
            }
            "not" => Ok(Term::Bool(format!("!{}", self.boolean(5)?))),
            "every" | "some" => self.quantify(token),
            "let" => self.definitions(),
            "-" => literal(Kind::Number, &format!("-{}", self.next()?)),
            _ if token.starts_with(['\'', '@']) => {
                literal(Kind::Text, token.trim_matches(['\'', '@']))
            }
            _ if token.starts_with(|c: char| c.is_ascii_digit()) => literal(Kind::Number, token),
            _ if self.accept("(") => self.call(token).with_context(|| format!("in {token}")),
            _ => self.reference(token),
        }
    }

    /// Blocks that quantifiers visit are named after their depth.
    fn code(&self, Place { from, path }: &Place) -> String {
        let from = from.map_or("s.root".into(), |depth| format!("x{depth}"));
        format!("{from}, {}, {}", path.up, self.output.constant(path.id))
    }

    fn find(&self, place: &Place) -> String {
        format!("s.find({})", self.code(place))
    }

    /// What a field or a block stands for. DSN-Val reads the first occurrence of a field whose
    /// block should not repeat, even if it does.
    fn found(&self, place: Place, single: bool) -> Result<Term> {
        let id = place.path.id;
        let block = self.output.block_of(id);
        if id == block {
            return Ok(Term::Block(place));
        }
        let block = self.language.blocks.get(&block).context("unknown block")?;
        let spec = block.fields.iter().find(|spec| spec.id == id).context("unknown field")?;
        let kind = match self.output.formats.get(spec.format).nature {
            Nature::Numeric => Kind::Number,
            Nature::Date => Kind::Date,
            Nature::Text | Nature::Enumeration | Nature::ExternalReferential => Kind::Text,
        };
        let code = self.code(&place);
        let code = if single { format!("s.first({code})") } else { format!("s.value({code})?") };
        Ok(Term::Value(Value { code, kind, origin: Origin::Field(place) }))
    }

    /// What an identifier stands for after another block.
    fn follow(&self, from: &Place, id: &str) -> Result<Term> {
        let id = self.output.id(id)?;
        let block = self.output.block_of(id);
        let (up, root) = self.language.climb(from.path.id, block)?;
        let single = root != Some(block) && self.language.single(root, block);
        let path = Path { up: from.path.up + up, id };
        self.found(Place { from: from.from, path }, single)
    }

    fn root(&self) -> Place {
        Place { from: None, path: Path { up: 0, id: self.owner } }
    }

    /// A field, a block, or a name followed by either.
    fn reference(&mut self, token: &'a str) -> Result<Term> {
        let mut term = match token.strip_prefix('$') {
            Some("root") => Term::Block(self.root()),
            Some(name) => {
                let known = self.names.iter().rev().find(|(known, _)| *known == name);
                known.with_context(|| format!("unknown name {name}"))?.1.clone()
            }
            None => self.follow(&self.root(), token)?,
        };
        while let Term::Block(from) = &term
            && self.accept(":")
        {
            let id = self.tokens.next().context("unexpected end")?;
            term = self.follow(from, id)?;
        }
        Ok(term)
    }

    /// `every x:BLOCK, y:$x:BLOCK satisfies condition`, where x defaults to self.
    fn quantify(&mut self, quantifier: &str) -> Result<Term> {
        let (known, outside) = (self.names.len(), self.depth);
        let mut sources = Vec::new();
        loop {
            let (mut name, mut token) = ("self", self.next()?);
            if !token.starts_with('$') && self.accept(":") {
                (name, token) = (token, self.next()?);
            }
            let source = self.reference(token)?.place()?;
            let path = Path { up: 0, id: source.path.id };
            let visited = self.found(Place { from: Some(self.depth), path }, false)?;
            self.names.push((name, visited));
            sources.push((self.depth, self.find(&source)));
            self.depth += 1;
            if !self.accept(",") {
                break;
            }
        }
        self.expect("satisfies")?;
        let mut body = self.boolean(4)?;
        if self.accept("=>") {
            body = format!("(!{body} || {})", self.boolean(2)?);
        }
        self.names.truncate(known);
        self.depth = outside;
        Ok(Term::Bool(sources.into_iter().rev().fold(body, |body, (depth, source)| {
            format!("{quantifier}({source}, &mut |x{depth}| Ok({body}))?")
        })))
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
        let Term::Value(value) = self.argument()? else { bail!("expected a value") };
        Ok(value)
    }

    fn pair(&mut self) -> Result<String> {
        Ok(format!("{}, {}", self.value()?.code, self.value()?.code))
    }

    fn place(&mut self) -> Result<Place> {
        self.argument()?.place()
    }

    fn literal(&mut self) -> Result<String> {
        self.argument()?.literal()
    }

    fn call(&mut self, name: &str) -> Result<Term> {
        let term = match self.computed(name)? {
            Some(value) => Term::Value(value),
            None => Term::Bool(self.condition(name)?),
        };
        self.expect(")")?;
        Ok(term)
    }

    /// A function that gives a condition.
    fn condition(&mut self, name: &str) -> Result<String> {
        Ok(match name {
            "isPresent" | "isAbsent" => {
                let place = self.place()?;
                let not = if name == "isAbsent" { "!" } else { "" };
                format!("{not}s.present({})", self.code(&place))
            }
            "isInExternalRef" => {
                let table = self.literal()?;
                let mut value = self.value()?;
                // For these payment fields, skip the lookup rule if the organization is absent.
                if table == "REF_PREV"
                    && matches!(self.subject, "S21.G00.20.004" | "S21.G00.20.005")
                    && matches!(&value.origin, Origin::Field(place)
                        if self.output.id("S21.G00.20.001")? == place.path.id)
                {
                    value = value.required();
                }
                self.lookup(&table, &value)?
            }
            "isInExternalRefConcat" => {
                let columns = [self.literal()?, self.literal()?];
                ensure!(columns == ["REF_IVO_COL1", "REF_IVO_COL3"], "unknown pair");
                let value = self.value()?;
                self.lookup(PAIRS, &value)?
            }
            "isSiret_WithSirenNic" => {
                format!("s.check(Predicate::IsSiret, concat_both({}))?", self.pair()?)
            }
            "matchesString" => {
                let (value, pattern) = (self.value()?, self.literal()?);
                let Ref(place, _) = self.output.pattern(&pattern)?;
                format!("matches({place}, {})", value.code)
            }
            "startsWith" => {
                let (value, prefix) = (self.value()?, self.literal()?);
                let start =
                    value.apply(Kind::Text, &format!("Slice(1, Some({}))", prefix.chars().count()));
                format!("member(Kind::Text, {}, &[{prefix:?}])?", start.code)
            }
            "sameMonth" => {
                let months = [self.value()?, self.value()?];
                compare(Kind::Text, "is_eq", months.map(|date| date.apply(Kind::Text, "MonthYear")))
            }
            // Despite its name, this function requires a strictly later month.
            "isDateMMAAAALaterOrEqual" => {
                compare(Kind::Month, "is_gt", [self.value()?, self.value()?])
            }
            "isValidPeriodeAffectationCode" => format!("allocation_period({})", self.pair()?),
            "otherFieldinConteneur" => {
                ensure!(self.place()? == self.root(), "expected $root");
                format!("s.other(&{:?})", [self.literal()?, self.literal()?])
            }
            "annuleRemplace" => {
                let (left, right) = (self.place()?, self.place()?);
                format!("s.replaces({}, {})", self.find(&left), self.find(&right))
            }
            // The engine rejects a function that it does not have.
            _ => {
                let (first, rest) = name.split_at_checked(1).context("a strange name")?;
                let name = first.to_uppercase() + rest;
                format!("s.check(Predicate::{name}, {})?", self.value()?.code)
            }
        })
    }

    /// A function that gives a value, if this is one.
    fn computed(&mut self, name: &str) -> Result<Option<Value>> {
        Ok(Some(match name {
            "firstAlphaNum" => {
                let place = self.place()?;
                Value::computed(Kind::Text, format!("s.first({})", self.code(&place)))
            }
            "sigma_external" => {
                let place = self.place()?;
                Value::computed(Kind::Number, format!("s.sum({})?", self.code(&place)))
            }
            "concat" => Value::computed(Kind::Text, format!("concat({})", self.pair()?)),
            "diffDate" => Value::computed(Kind::Number, format!("days({})", self.pair()?)),
            "digit" | "digitStr" | "substring" => self.slice(name)?,
            "addDays" | "subDays" => {
                let (date, days) = (self.value()?, self.literal()?);
                let sign = if name == "subDays" { "-" } else { "" };
                let shifted = date.apply(Kind::Date, &format!("AddDays({sign}{days})"));
                Value { origin: Origin::DayOffset, ..shifted }
            }
            // Only the last day of the resulting month is ever used.
            "addMonths" => {
                let (date, months) = (self.value()?, self.literal()?);
                date.apply(Kind::Date, &format!("MonthEnd({months})"))
            }
            "stringToDate" | "dateFromString" | "getValueOfMessageFieldDate" => {
                Value { kind: Kind::Date, ..self.value()? }
            }
            "doubleFromStr" => Value { kind: Kind::Number, ..self.value()? },
            _ if let Some((kind, function)) = derived(name) => self.value()?.apply(kind, function),
            _ => return Ok(None),
        }))
    }

    /// A part of a text, by the position and number of its characters.
    fn slice(&mut self, name: &str) -> Result<Value> {
        let (value, start) = (self.value()?, self.literal()?);
        // The only computed length reaches the end of the text.
        let length: Option<usize> = match self.peek() {
            ")" => None,
            _ => self.literal().ok().and_then(|length| length.parse().ok()),
        };
        let kind = if name == "digitStr" { Kind::Digits } else { Kind::Text };
        let part = value.apply(kind, &format!("Slice({start}, {length:?})"));
        Ok(match name {
            "digit" => Value { kind: Kind::Number, ..part.required() },
            _ => part,
        })
    }

    fn lookup(&mut self, name: &str, value: &Value) -> Result<String> {
        ensure!(self.language.tables.contains_key(name), "unknown table {name}");
        let place = self.output.tables.add(name.into()).0;
        Ok(format!("s.listed({place}, {})", value.code))
    }
}
