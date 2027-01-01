//! Compiles the CEL of a rule into a call of the functions in src/eval.rs.
//! Anything that they do not cover is an error of the build.
use anyhow::{Context, Result, bail, ensure};
use cel::{
    common::ast::{CallExpr, ComprehensionExpr, Expr, IdedExpr, LiteralValue, operators as op},
    parser::PrattParser,
};

/// What the generated code refers to by position.
pub trait Names {
    fn table(&mut self, name: &str) -> usize;
    fn pattern(&mut self, source: &str) -> usize;
    /// The number of a field or block.
    fn id(&self, id: &str) -> Result<usize>;
}

/// How tightly a condition binds in Rust, from the loosest.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Level {
    Or,
    And,
    Equal,
    Atom,
}

/// A piece of Rust, and what it evaluates to.
enum Term {
    Bool(Level, String),
    /// A text that may be absent.
    Text(String),
    /// A text read as this variant of `Kind`.
    Typed(&'static str, String),
    Literal(String),
    /// A block, and how far above it to look.
    Block(String, usize),
    /// The arguments of `Scope::find`, and the slice that it returns.
    Rows(String),
    List(Vec<String>),
    Integer(i64),
}

/// The body of a function that takes a `Scope` named `s`.
pub fn compile(source: &str, names: &mut impl Names) -> Result<String> {
    let parsed = PrattParser::default().parse(source);
    let parsed = parsed.map_err(|error| anyhow::anyhow!("{error}"))?;
    Compiler { names }.result(&parsed)
}

struct Compiler<'a, N> {
    names: &'a mut N,
}

fn wrap(level: Level, code: String, minimum: Level) -> String {
    if level < minimum { format!("({code})") } else { code }
}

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

fn call(code: String) -> Term {
    Term::Bool(Level::Atom, code)
}

impl Term {
    fn text(self) -> Result<String> {
        if let Self::Text(code) = self {
            return Ok(code);
        }
        Ok(format!("literal({:?})", self.literal().context("expected a text")?))
    }

    /// A text and the variant of `Kind` that compares it.
    fn typed(self) -> Result<(&'static str, String)> {
        if let Self::Typed(kind, code) = self {
            return Ok((kind, code));
        }
        Ok(("Text", self.text()?))
    }

    fn rows(self) -> Result<String> {
        let Self::Rows(arguments) = self else { bail!("expected blocks") };
        Ok(format!("s.find({arguments})"))
    }

    fn literal(self) -> Result<String> {
        let Self::Literal(text) = self else { bail!("expected a constant") };
        Ok(text)
    }

    fn integer(self) -> Result<i64> {
        let Self::Integer(number) = self else { bail!("expected an integer") };
        Ok(number)
    }
}

impl<N: Names> Compiler<'_, N> {
    /// The body of a function that returns the condition.
    fn result(&mut self, node: &IdedExpr) -> Result<String> {
        let Term::Bool(level, code) = self.term(node)? else { bail!("expected a condition") };
        let call = code.strip_suffix('?').filter(|_| level == Level::Atom);
        let call = call.filter(|call| !call.starts_with('!'));
        Ok(call.map_or_else(|| format!("Ok({code})"), Into::into))
    }

    fn condition(&mut self, node: &IdedExpr, minimum: Level) -> Result<String> {
        let Term::Bool(level, code) = self.term(node)? else { bail!("expected a condition") };
        Ok(wrap(level, code, minimum))
    }

    fn text(&mut self, node: &IdedExpr) -> Result<String> {
        self.term(node)?.text()
    }

    fn term(&mut self, node: &IdedExpr) -> Result<Term> {
        match &node.expr {
            Expr::Ident(name) => Ok(Term::Block(self.variable(name)?, 0)),
            Expr::Literal(LiteralValue::Int(number)) => Ok(Term::Integer(*number.inner())),
            Expr::Literal(LiteralValue::String(text)) => Ok(Term::Literal(text.inner().into())),
            Expr::List(list) => {
                let items = list.elements.iter().map(|item| self.term(item)?.literal());
                Ok(Term::List(items.collect::<Result<_>>()?))
            }
            Expr::Comprehension(comprehension) => self.quantified(comprehension),
            Expr::Call(called) => {
                self.call(called).with_context(|| format!("in {}", called.func_name))
            }
            Expr::Unspecified
            | Expr::Literal(_)
            | Expr::Map(_)
            | Expr::Select(_)
            | Expr::Struct(_) => bail!("unsupported CEL"),
        }
    }

    #[expect(clippy::unused_self, reason = "it belongs with the other parts")]
    fn variable(&self, name: &str) -> Result<String> {
        match name.strip_prefix('x') {
            _ if name == "root" => Ok("s.root".into()),
            Some(depth) if depth.parse::<usize>().is_ok() => Ok(name.into()),
            _ => bail!("unknown name {name}"),
        }
    }

    /// CEL expands `all` and `exists` into a loop over an accumulator.
    fn quantified(&mut self, comprehension: &ComprehensionExpr) -> Result<Term> {
        let Expr::Call(step) = &comprehension.loop_step.expr else { bail!("unsupported loop") };
        let [accumulator, body] = step.args.as_slice() else { bail!("unsupported loop") };
        ensure!(
            accumulator.expr == Expr::Ident(comprehension.accu_var.clone()),
            "unsupported loop"
        );
        let method = match step.func_name.as_str() {
            op::LOGICAL_AND => "every",
            op::LOGICAL_OR => "some",
            _ => bail!("unsupported loop"),
        };
        let rows = self.term(&comprehension.iter_range)?.rows()?;
        let variable = self.variable(&comprehension.iter_var)?;
        let body = self.result(body)?;
        Ok(call(format!("{method}({rows}, &mut |{variable}| {body})?")))
    }

    fn call(&mut self, CallExpr { func_name, target, args }: &CallExpr) -> Result<Term> {
        match target {
            Some(target) => {
                let target = self.term(target)?;
                self.method(target, func_name, args)
            }
            None => match args.as_slice() {
                [left, right] if !func_name.starts_with(char::is_alphabetic) => {
                    self.operator(func_name, left, right)
                }
                _ => self.function(func_name, args),
            },
        }
    }

    fn method(&mut self, target: Term, name: &str, args: &[IdedExpr]) -> Result<Term> {
        let [argument] = args else { bail!("expected one argument") };
        let argument = self.term(argument)?;
        if name == "matches" {
            let pattern = self.names.pattern(&argument.literal()?);
            return Ok(call(format!("matches(&PATTERNS[{pattern}], {})", target.text()?)));
        }
        let Term::Block(from, up) = target else { bail!("expected a block") };
        if name == "other" {
            let Term::List(known) = argument else { bail!("expected a list") };
            ensure!(from == "s.root" && up == 0, "expected root");
            return Ok(call(format!("s.other(&{known:?})")));
        }
        if name == "up" {
            return Ok(Term::Block(from, up + usize::try_from(argument.integer()?)?));
        }
        let arguments = format!("{from}, {up}, Id({})", self.names.id(&argument.literal()?)?);
        Ok(match name {
            "find" => Term::Rows(arguments),
            "present" => call(format!("s.present({arguments})")),
            "value" => Term::Text(format!("s.value({arguments})?")),
            "first" => Term::Text(format!("s.first({arguments})")),
            "sum" => Term::Text(format!("s.sum({arguments})?")),
            _ => bail!("unknown method"),
        })
    }

    fn operator(&mut self, name: &str, left: &IdedExpr, right: &IdedExpr) -> Result<Term> {
        let logic = match name {
            op::LOGICAL_AND => Some((Level::And, "&&")),
            op::LOGICAL_OR => Some((Level::Or, "||")),
            _ => None,
        };
        if let Some((level, symbol)) = logic {
            let (left, right) = (self.condition(left, level)?, self.condition(right, level)?);
            return Ok(Term::Bool(level, format!("{left} {symbol} {right}")));
        }
        let left = self.term(left)?;
        if name == op::IN {
            return self.member(left, right);
        }
        let right = self.term(right)?;
        let arithmetic = match name {
            op::ADD => Some("Add::add"),
            op::SUBSTRACT => Some("Sub::sub"),
            op::MULTIPLY => Some("Mul::mul"),
            op::DIVIDE => Some("Div::div"),
            _ => None,
        };
        if let Some(function) = arithmetic {
            let (left, right) = (left.text()?, right.text()?);
            return Ok(Term::Text(format!("math({function}, {left}, {right})?")));
        }
        let test = match name {
            op::EQUALS => "is_eq",
            op::NOT_EQUALS => "is_ne",
            op::LESS => "is_lt",
            op::LESS_EQUALS => "is_le",
            op::GREATER => "is_gt",
            op::GREATER_EQUALS => "is_ge",
            _ => bail!("unknown operator"),
        };
        match (left, right) {
            (Term::Bool(x, left), Term::Bool(y, right)) if test == "is_eq" => {
                let (left, right) = (wrap(x, left, Level::Atom), wrap(y, right, Level::Atom));
                Ok(Term::Bool(Level::Equal, format!("{left} == {right}")))
            }
            (left @ Term::Rows(_), right @ Term::Rows(_)) if test == "is_eq" => {
                Ok(Term::Bool(Level::Equal, format!("{} == {}", left.rows()?, right.rows()?)))
            }
            (left, right) => {
                let ((kind, left), (other, right)) = (left.typed()?, right.typed()?);
                ensure!(kind == other, "cannot compare {kind} with {other}");
                Ok(call(format!("compare(Kind::{kind}, Ordering::{test}, {left}, {right})?")))
            }
        }
    }

    /// A table of the norm, or a list.
    fn member(&mut self, left: Term, right: &IdedExpr) -> Result<Term> {
        let (kind, left) = left.typed()?;
        if let Expr::Call(CallExpr { func_name, target: None, args }) = &right.expr
            && let ("table", [name]) = (func_name.as_str(), args.as_slice())
        {
            ensure!(kind == "Text", "a table holds texts");
            let name = self.term(name)?.literal()?;
            let table = self.names.table(&name);
            return Ok(call(format!("s.listed({table}, {left})")));
        }
        let Term::List(items) = self.term(right)? else { bail!("expected a list") };
        Ok(call(format!("member(Kind::{kind}, {left}, &{items:?})?")))
    }

    fn function(&mut self, name: &str, args: &[IdedExpr]) -> Result<Term> {
        let kind = match name {
            "number" => Some("Number"),
            "date" => Some("Date"),
            "digits" => Some("Digits"),
            "period" => Some("Month"),
            _ => None,
        };
        Ok(match args {
            [negated] if name == op::LOGICAL_NOT => {
                call(format!("!{}", self.condition(negated, Level::Atom)?))
            }
            [text] if kind.is_some() => Term::Typed(kind.unwrap_or_default(), self.text(text)?),
            [text] if name == "required" => Term::Text(format!("required({})?", self.text(text)?)),
            [left, right] if matches!(name, "concat" | "days") => {
                Term::Text(format!("{name}({}, {})", self.text(left)?, self.text(right)?))
            }
            [code, date] if name == "isAllocationPeriod" => {
                call(format!("allocation_period({}, {})", self.text(code)?, self.text(date)?))
            }
            [left, right] if name == "replaces" => {
                let (left, right) = (self.term(left)?.rows()?, self.term(right)?.rows()?);
                call(format!("s.replaces({left}, {right})"))
            }
            [text, numbers @ ..] => {
                let text = self.text(text)?;
                let numbers = numbers.iter().map(|number| self.term(number)?.integer());
                let numbers = numbers.collect::<Result<Vec<_>>>()?;
                match derived(name, &numbers) {
                    Some(function) => Term::Text(format!("apply(Function::{function}, {text})")),
                    None if numbers.is_empty() => {
                        call(format!("s.check(values::{}, {text})?", constant(name)))
                    }
                    None => bail!("unknown function"),
                }
            }
            [] => bail!("expected an argument"),
        })
    }
}

/// The variant of `Function` that derives a text from another.
fn derived(name: &str, numbers: &[i64]) -> Option<String> {
    Some(match (name, numbers) {
        ("lower", []) => "Lower".into(),
        ("length", []) => "Length".into(),
        ("month", []) => "Month".into(),
        ("monthYear", []) => "MonthYear".into(),
        ("year", []) => "Year".into(),
        ("monthStart", []) => "MonthStart".into(),
        ("slice", [start]) => format!("Slice({start}, None)"),
        ("slice", [start, length]) => format!("Slice({start}, Some({length}))"),
        ("monthEnd", [months]) => format!("MonthEnd({months})"),
        ("addDays", [days]) => format!("AddDays({days})"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Names, compile};
    use anyhow::{Context, Result};

    struct Fixed;

    impl Names for Fixed {
        fn table(&mut self, _: &str) -> usize {
            4
        }

        fn pattern(&mut self, _: &str) -> usize {
            7
        }

        fn id(&self, id: &str) -> Result<usize> {
            "ABC".find(id).context("unknown field")
        }
    }

    #[test]
    fn conditions_become_typed_calls() {
        for (source, expected) in [
            (r#"root.up(2).present("A")"#, r"Ok(s.present(s.root, 2, Id(0)))"),
            (
                r#"number(root.value("A")) <= number("1")"#,
                r#"compare(Kind::Number, Ordering::is_le, s.value(s.root, 0, Id(0))?, literal("1"))"#,
            ),
            (
                r#"root.find("A").exists(x0, isSiret(x0.first("B")))"#,
                r"some(s.find(s.root, 0, Id(0)), &mut |x0| s.check(values::IS_SIRET, s.first(x0, 0, Id(1))))",
            ),
            (r#"root.first("A") in table("T")"#, r"Ok(s.listed(4, s.first(s.root, 0, Id(0))))"),
            (
                r#"root.first("A").matches("[0-9]")"#,
                r"Ok(matches(&PATTERNS[7], s.first(s.root, 0, Id(0))))",
            ),
        ] {
            assert_eq!(compile(source, &mut Fixed).unwrap(), expected);
        }
    }

    #[test]
    fn parentheses_keep_the_order_of_cel() {
        let compiled = |source: &str| {
            let blocks = ["A", "B", "C"];
            let source = blocks.iter().fold(source.to_string(), |source, id| {
                source.replace(id, &format!("root.present('{id}')"))
            });
            let code = compile(&source, &mut Fixed).unwrap();
            blocks.iter().enumerate().fold(code, |code, (at, id)| {
                code.replace(&format!("s.present(s.root, 0, Id({at}))"), id)
            })
        };
        for (source, expected) in [
            ("(A || B) && C", "Ok((A || B) && C)"),
            ("(A) || ((B) && (C))", "Ok(A || B && C)"),
            ("!(A == (B == C))", "Ok(!(A == (B == C)))"),
        ] {
            assert_eq!(compiled(source), expected);
        }
    }

    #[test]
    fn what_the_engine_lacks_stops_the_build() {
        for source in [
            "true",
            r#"root.value("A")"#,
            r#"number(root.value("A")) == date(root.value("B"))"#,
            r#"other.present("A")"#,
            r#"root.find("A").map(x0, x0)"#,
            r#"slice(root.value("A"), 1, 2, 3) == "B""#,
            r#"root.present("A") &&"#,
        ] {
            assert!(compile(source, &mut Fixed).is_err(), "{source}");
        }
    }
}
