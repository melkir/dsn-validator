//! The rules of the norm, written in CEL.
//!
//! `root` is the block that runs the rule, and `x.up(1)` the block above. `find`
//! gives the blocks or fields below a block. `value` is the text of the only one,
//! and `first` that of the first one.
//!
//! Two things differ from standard CEL, to reproduce DSN-Val: a comparison with an
//! absent value is false, even `!=`, and an unusable value skips the whole rule.
use crate::dsl::{Expr, Function, Kind, Path, Quantifier, Value};

/// A text that CEL reads back unchanged.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn list(items: &[String]) -> String {
    let items: Vec<_> = items.iter().map(|item| quoted(item)).collect();
    format!("[{}]", items.join(", "))
}

/// A method called at the end of a path.
fn at(path: &Path, method: &str) -> String {
    let from = path.from.map_or("root".into(), |depth| format!("x{depth}"));
    let up = if path.up == 0 { String::new() } else { format!(".up({})", path.up) };
    format!("{from}{up}.{method}({})", quoted(&path.id))
}

fn pair([left, right]: &[Value; 2]) -> [String; 2] {
    [value(left), value(right)]
}

fn value(from: &Value) -> String {
    match from {
        Value::Literal(text) => quoted(text),
        Value::Field(path) => at(path, "value"),
        Value::First(path) => at(path, "first"),
        Value::Sum(path) => at(path, "sum"),
        Value::Required(inner) => format!("required({})", value(inner)),
        Value::Apply(function, inner) => {
            let inner = value(inner);
            match function {
                Function::Lower => format!("lower({inner})"),
                Function::Length => format!("length({inner})"),
                Function::Slice(start, None) => format!("slice({inner}, {start})"),
                Function::Slice(start, Some(length)) => {
                    format!("slice({inner}, {start}, {length})")
                }
                Function::Month => format!("month({inner})"),
                Function::MonthYear => format!("monthYear({inner})"),
                Function::Year => format!("year({inner})"),
                Function::MonthStart => format!("monthStart({inner})"),
                Function::MonthEnd(months) => format!("monthEnd({inner}, {months})"),
                Function::AddDays(days) => format!("addDays({inner}, {days})"),
            }
        }
        Value::Concat(parts) => format!("concat({})", pair(parts).join(", ")),
        Value::DaysBetween(dates) => format!("days({})", pair(dates).join(", ")),
        Value::Math(operator, parts) => {
            let [left, right] = pair(parts);
            format!("({left} {operator} {right})")
        }
    }
}

/// A value read as a number, a date or a month before it is compared.
fn typed(kind: Kind, from: &Value) -> String {
    let text = value(from);
    match kind {
        Kind::Text => text,
        Kind::Number => format!("number({text})"),
        Kind::Date => format!("date({text})"),
        Kind::Digits => format!("digits({text})"),
        Kind::Month => format!("period({text})"),
    }
}

/// The condition of a rule. Blocks that quantifiers visit are named after their depth.
pub fn condition(expr: &Expr, depth: usize) -> String {
    let inner = |expr| condition(expr, depth);
    match expr {
        Expr::Compare(kind, operator, [left, right]) => {
            format!("{} {operator} {}", typed(*kind, left), typed(*kind, right))
        }
        Expr::In(kind, from, items) => format!("{} in {}", typed(*kind, from), list(items)),
        Expr::Lookup(table, from) => format!("{} in table({})", value(from), quoted(table)),
        Expr::Check(name, from) => format!("{name}({})", value(from)),
        Expr::Matches(pattern, from) => format!("{}.matches({})", value(from), quoted(pattern)),
        Expr::Present(path) => at(path, "present"),
        Expr::SameBlock(left, right) => format!("{} == {}", at(left, "find"), at(right, "find")),
        Expr::Not(expr) => format!("!({})", inner(expr)),
        Expr::Logic(mode, terms) => {
            let join = match mode {
                Quantifier::All => ") && (",
                Quantifier::Any => ") || (",
            };
            let terms: Vec<_> = terms.iter().map(inner).collect();
            format!("({})", terms.join(join))
        }
        Expr::Implies(sides) => {
            let [condition, result] = &**sides;
            format!("!({}) || ({})", inner(condition), inner(result))
        }
        Expr::Iff(sides) => {
            let [left, right] = &**sides;
            format!("({}) == ({})", inner(left), inner(right))
        }
        Expr::Quantified(mode, path, body) => {
            let quantifier = match mode {
                Quantifier::All => "all",
                Quantifier::Any => "exists",
            };
            format!("{}.{quantifier}(x{depth}, {})", at(path, "find"), condition(body, depth + 1))
        }
        Expr::OtherField(known) => format!("root.other({})", list(known)),
        Expr::AllocationPeriod(parts) => {
            format!("isAllocationPeriod({})", pair(parts).join(", "))
        }
        Expr::Replacement(left, right) => {
            format!("replaces({}, {})", at(left, "find"), at(right, "find"))
        }
    }
}
