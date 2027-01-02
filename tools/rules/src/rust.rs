//! Writes a rule as Rust that calls the functions of src/eval.rs. The build stops if one of
//! them is missing there.
use crate::{
    Output,
    dsl::{Expr, Path, Quantifier, Value},
};
use anyhow::Result;

/// How tightly a condition binds in Rust, from the loosest.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Level {
    Or,
    And,
    Equal,
    Atom,
}

/// A condition in Rust.
struct Code(Level, String);

/// The constant of src/values.rs that holds a function of the norm.
fn constant(name: &str) -> String {
    let mut constant = String::new();
    let mut lower = false;
    for c in name.chars() {
        if lower && c.is_uppercase() {
            constant.push('_');
        }
        lower = c.is_lowercase();
        constant.push(c.to_ascii_uppercase());
    }
    constant
}

impl Code {
    /// The condition as a part of another one.
    fn within(self, minimum: Level) -> String {
        let Self(level, code) = self;
        if level < minimum { format!("({code})") } else { code }
    }

    /// The body of a function that returns the condition.
    fn result(self) -> String {
        let Self(level, code) = self;
        let call = code.strip_suffix('?').filter(|_| level == Level::Atom);
        let call = call.filter(|call| !call.starts_with('!'));
        call.map_or_else(|| format!("Ok({code})"), Into::into)
    }
}

impl Output<'_> {
    /// The body of a function that takes a `Scope` named `s`.
    pub fn body(&mut self, expr: &Expr) -> Result<String> {
        Ok(self.condition(expr, 0)?.result())
    }

    /// Where a path starts, how far it climbs, and what it looks for. Blocks that quantifiers
    /// visit are named after their depth.
    fn place(&self, path: &Path) -> Result<String> {
        let from = path.from.map_or("s.root".into(), |depth| format!("x{depth}"));
        Ok(format!("{from}, {}, Id({})", path.up, self.number(&path.id)?))
    }

    fn find(&self, path: &Path) -> Result<String> {
        Ok(format!("s.find({})", self.place(path)?))
    }

    fn value(&self, value: &Value) -> Result<String> {
        Ok(match value {
            Value::Literal(text) => format!("literal({text:?})"),
            Value::Field(path) => format!("s.value({})?", self.place(path)?),
            Value::First(path) => format!("s.first({})", self.place(path)?),
            Value::Sum(path) => format!("s.sum({})?", self.place(path)?),
            Value::Required(value) => format!("required({})?", self.value(value)?),
            Value::Apply(function, value) => {
                format!("apply(Function::{function:?}, {})", self.value(value)?)
            }
            Value::Concat(parts) => format!("concat({})", self.pair(parts)?),
            Value::ConcatBoth(parts) => format!("concat_both({})", self.pair(parts)?),
            Value::DaysBetween(dates) => format!("days({})", self.pair(dates)?),
            Value::Math(function, parts) => format!("math({function}, {})?", self.pair(parts)?),
        })
    }

    fn pair(&self, [left, right]: &[Value; 2]) -> Result<String> {
        Ok(format!("{}, {}", self.value(left)?, self.value(right)?))
    }

    fn condition(&mut self, expr: &Expr, depth: usize) -> Result<Code> {
        let call = match expr {
            Expr::Compare(kind, holds, parts) => {
                format!("compare(Kind::{kind:?}, Ordering::{holds}, {})?", self.pair(parts)?)
            }
            Expr::In(kind, value, items) => {
                format!("member(Kind::{kind:?}, {}, &{items:?})?", self.value(value)?)
            }
            Expr::Lookup(table, value) => {
                let table = self.tables.add(table.clone());
                format!("s.listed({table}, {})", self.value(value)?)
            }
            Expr::Check(name, value) => {
                format!("s.check(values::{}, {})?", constant(name), self.value(value)?)
            }
            Expr::Matches(pattern, value) => {
                let pattern = self.pattern(pattern);
                format!("matches(&PATTERNS[{pattern}], {})", self.value(value)?)
            }
            Expr::Present(path) => format!("s.present({})", self.place(path)?),
            Expr::SameBlock(left, right) => {
                let code = format!("{} == {}", self.find(left)?, self.find(right)?);
                return Ok(Code(Level::Equal, code));
            }
            Expr::Not(expr) => format!("!{}", self.part(expr, depth, Level::Atom)?),
            Expr::Logic(mode, terms) => {
                let (level, symbol) = match mode {
                    Quantifier::All => (Level::And, " && "),
                    Quantifier::Any => (Level::Or, " || "),
                };
                let terms = terms.iter().map(|term| self.part(term, depth, level));
                return Ok(Code(level, terms.collect::<Result<Vec<_>>>()?.join(symbol)));
            }
            Expr::Implies(sides) => {
                let [condition, result] = &**sides;
                let condition = self.part(condition, depth, Level::Atom)?;
                let result = self.part(result, depth, Level::Or)?;
                return Ok(Code(Level::Or, format!("!{condition} || {result}")));
            }
            Expr::Iff(sides) => {
                let [left, right] = &**sides;
                let left = self.part(left, depth, Level::Atom)?;
                let right = self.part(right, depth, Level::Atom)?;
                return Ok(Code(Level::Equal, format!("{left} == {right}")));
            }
            Expr::Quantified(mode, path, body) => {
                let function = match mode {
                    Quantifier::All => "every",
                    Quantifier::Any => "some",
                };
                let body = self.condition(body, depth + 1)?.result();
                format!("{function}({}, &mut |x{depth}| {body})?", self.find(path)?)
            }
            Expr::OtherField(known) => format!("s.other(&{known:?})"),
            Expr::AllocationPeriod(parts) => format!("allocation_period({})", self.pair(parts)?),
            Expr::Replacement(left, right) => {
                format!("s.replaces({}, {})", self.find(left)?, self.find(right)?)
            }
        };
        Ok(Code(Level::Atom, call))
    }

    fn part(&mut self, expr: &Expr, depth: usize, minimum: Level) -> Result<String> {
        Ok(self.condition(expr, depth)?.within(minimum))
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        Output,
        dsl::{Expr, Function, Kind, Path, Quantifier, Value},
    };

    fn output() -> Output<'static> {
        Output { ids: ["A", "B", "C"].map(Into::into).into(), ..Output::default() }
    }

    fn path(from: Option<usize>, id: &str) -> Path {
        Path { from, up: 0, id: id.into() }
    }

    fn present(id: &str) -> Expr {
        Expr::Present(path(None, id))
    }

    #[test]
    fn conditions_become_calls() {
        let literal = Value::Literal("1".into());
        let part = Value::Apply(Function::Slice(2, None), Value::First(path(None, "B")).into());
        let siret = Expr::Check("isSiret".into(), Value::First(path(Some(0), "B")));
        for (expr, expected) in [
            (Expr::Present(Path { up: 2, ..path(None, "A") }), "Ok(s.present(s.root, 2, Id(0)))"),
            (
                Expr::Compare(Kind::Number, "is_le", [Value::Field(path(None, "A")), literal]),
                r#"compare(Kind::Number, Ordering::is_le, s.value(s.root, 0, Id(0))?, literal("1"))"#,
            ),
            (
                Expr::Quantified(Quantifier::Any, path(None, "A"), siret.into()),
                "some(s.find(s.root, 0, Id(0)), &mut |x0| s.check(values::IS_SIRET, s.first(x0, 0, Id(1))))",
            ),
            (
                Expr::Lookup("T".into(), part),
                "Ok(s.listed(0, apply(Function::Slice(2, None), s.first(s.root, 0, Id(1)))))",
            ),
        ] {
            assert_eq!(output().body(&expr).unwrap(), expected);
        }
        let error = output().body(&present("D")).unwrap_err();
        assert_eq!(error.to_string(), "unknown D");
    }

    #[test]
    fn parentheses_keep_the_order_of_the_rule() {
        let [a, b, c] = ["A", "B", "C"].map(present);
        let all = |terms: [&Expr; 2]| Expr::Logic(Quantifier::All, terms.map(Clone::clone).into());
        let any = |terms: [&Expr; 2]| Expr::Logic(Quantifier::Any, terms.map(Clone::clone).into());
        let same = |left: &Expr, right: &Expr| Expr::Iff([left.clone(), right.clone()].into());
        for (expr, expected) in [
            (all([&any([&a, &b]), &c]), "Ok((A || B) && C)"),
            (any([&a, &all([&b, &c])]), "Ok(A || B && C)"),
            (Expr::Not(same(&a, &same(&b, &c)).into()), "Ok(!(A == (B == C)))"),
            (Expr::Implies([any([&a, &b]), c.clone()].into()), "Ok(!(A || B) || C)"),
        ] {
            let code = output().body(&expr).unwrap();
            let code = ["A", "B", "C"].iter().enumerate().fold(code, |code, (at, id)| {
                code.replace(&format!("s.present(s.root, 0, Id({at}))"), id)
            });
            assert_eq!(code, expected);
        }
    }
}
