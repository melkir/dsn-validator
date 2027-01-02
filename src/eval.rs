//! What the compiled rules call. tools/rules/src/dsl.rs writes the calls.
use crate::{
    date,
    norm::{Id, Kind, Pattern, Ref, Table, ids},
    tree::{At, Tree},
    values::Predicate,
};
use bigdecimal::BigDecimal;
use jiff::{ToSpan, civil::Date};
use std::{borrow::Cow, cmp::Ordering, marker::PhantomData};

/// The rule cannot produce a verdict for this input.
pub struct Skipped;

pub type Result<T> = std::result::Result<T, Skipped>;
/// A value, or none when it is absent.
pub type Text<'a> = Option<Cow<'a, str>>;

pub struct Scope<'a> {
    pub tree: &'a Tree<'a>,
    pub tables: &'a [Ref<Table>],
    /// The block that runs the rule.
    pub root: At,
    pub year: i32,
}

/// What a rule written in the language of the norm becomes.
pub type Condition = fn(&Scope<'_>) -> Result<bool>;

#[derive(Clone, Copy)]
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

/// The order of two numbers from their digits, or nothing if one is not a number.
pub fn compare_numbers(left: &str, right: &str) -> Option<Ordering> {
    /// The sign, and the digits without the zeros around them.
    fn parts(text: &str) -> Option<(bool, &str, &str)> {
        let digits = text.strip_prefix('-').unwrap_or(text);
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let (whole, fraction) = (whole.trim_start_matches('0'), fraction.trim_end_matches('0'));
        let negative = digits.len() != text.len() && !(whole.is_empty() && fraction.is_empty());
        numeric(text).then_some((negative, whole, fraction))
    }
    let (minus, a, b) = parts(left)?;
    let (other, x, y) = parts(right)?;
    let order = (a.len(), a, b).cmp(&(x.len(), x, y));
    Some(match (minus, other) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, true) => order.reverse(),
        (false, false) => order,
    })
}

pub fn numeric(text: &str) -> bool {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    digits(whole.strip_prefix('-').unwrap_or(whole)) && digits(fraction)
}

fn decimal(text: &str) -> Result<BigDecimal> {
    let number = numeric(text).then(|| text.parse().ok()).flatten();
    number.ok_or(Skipped)
}

/// A number as `BigDecimal` and then double read it.
fn double(text: &str) -> Option<f64> {
    let known = |b: u8| b.is_ascii_digit() || b"+-.eE".contains(&b);
    text.bytes().all(known).then(|| text.parse().ok())?
}

impl Kind {
    fn compare(self, left: &str, right: &str) -> Result<Option<Ordering>> {
        let date = |text| date::parse(text).ok_or(Skipped);
        let month = |text| date::parse(&format!("01{text}"));
        Ok(match self {
            // Java compares units of UTF-16. Bytes of UTF-8 have the same order here, as
            // a declaration is in Latin-1.
            Self::Text => Some(left.cmp(right)),
            Self::Number => Some(compare_numbers(left, right).ok_or(Skipped)?),
            Self::Date => Some(date(left)?.cmp(&date(right)?)),
            Self::Month => month(left).zip(month(right)).map(|(a, b)| a.cmp(&b)),
            Self::Digits => double(left).zip(double(right)).and_then(|(a, b)| a.partial_cmp(&b)),
        })
    }
}

impl Function {
    /// `None` when the text has no such part.
    fn apply(self, text: &str) -> Option<String> {
        let part = |start: usize, length: Option<usize>| {
            let mut ends = text.char_indices().map(|(at, _)| at).chain([text.len()]);
            let from = ends.nth(start)?;
            match length {
                None => text.get(from..),
                Some(length) => text.get(from..ends.nth(length.checked_sub(1)?)?),
            }
        };
        let date = date::parse(text);
        let derived = |date: Option<_>| Some(date.map_or_else(|| text.into(), date::format));
        match self {
            Self::Lower => Some(text.to_lowercase()),
            Self::Length => Some(text.chars().count().to_string()),
            Self::Slice(start, length) => part(start.checked_sub(1)?, length).map(Into::into),
            Self::Month => date.map(|date| format!("{:02}", date.month())),
            Self::MonthYear => date.map(|date| format!("{:02}{:04}", date.month(), date.year())),
            Self::Year => date.map(|date| date.year().to_string()),
            Self::MonthStart => derived(date.map(Date::first_of_month)),
            Self::MonthEnd(months) => derived(date.map(|date| date::month_end(date, months))),
            Self::AddDays(days) => derived(date.map(|date| date::add_days(date, days))),
        }
    }
}

fn within_allocation(code: &str, date: &str) -> Option<bool> {
    let next = date::parse(date)?.checked_add(1.month()).ok()?;
    let kind = code.get(4..5).filter(|_| code.is_ascii() && code.len() == 7)?;
    let month = next.month().unsigned_abs();
    let period = match kind {
        "A" | "E" => 0,
        "M" => month,
        "S" => month.div_ceil(6),
        "T" => month.div_ceil(3),
        _ => return None,
    };
    let last = format!("{}{kind}{period:02}", next.year());
    Some(last.len() == 7 && code <= last.as_str())
}

/// A constant of a rule.
#[expect(clippy::unnecessary_wraps, reason = "every value of a rule may be absent")]
pub fn literal(text: &str) -> Text<'_> {
    Some(text.into())
}

/// Skip the rule if this operand is absent.
pub fn required(value: Text<'_>) -> Result<Text<'_>> {
    value.map(Some).ok_or(Skipped)
}

pub fn apply<'a>(function: Function, value: Text<'_>) -> Text<'a> {
    value.and_then(|text| function.apply(&text)).map(Cow::Owned)
}

/// One text after another. An absent one counts as empty, unless both are.
pub fn concat<'a>(left: Text<'a>, right: Text<'a>) -> Text<'a> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left + right),
        (left, right) => left.or(right),
    }
}

/// One text after another, or none if either is absent.
pub fn concat_both<'a>(left: Text<'a>, right: Text<'a>) -> Text<'a> {
    left.zip(right).map(|(left, right)| left + right)
}

pub fn math<'a>(
    operator: fn(BigDecimal, BigDecimal) -> BigDecimal,
    left: Text<'_>,
    right: Text<'_>,
) -> Result<Text<'a>> {
    let Some((left, right)) = left.zip(right) else { return Ok(None) };
    Ok(Some(operator(decimal(&left)?, decimal(&right)?).to_plain_string().into()))
}

/// Use one day if either date is missing or invalid.
#[expect(clippy::unnecessary_wraps, reason = "every value of a rule may be absent")]
pub fn days<'a>(from: Text<'_>, to: Text<'_>) -> Text<'a> {
    let dates = from.zip(to).and_then(|(a, b)| date::parse(&a).zip(date::parse(&b)));
    Some(dates.map_or(1, |(a, b)| date::days_between(a, b)).to_string().into())
}

/// False when a value is absent, even for inequality.
pub fn compare(
    kind: Kind,
    holds: fn(Ordering) -> bool,
    left: Text<'_>,
    right: Text<'_>,
) -> Result<bool> {
    let Some((left, right)) = left.zip(right) else { return Ok(false) };
    Ok(kind.compare(&left, &right)?.is_some_and(holds))
}

pub fn member(kind: Kind, value: Text<'_>, items: &[&str]) -> Result<bool> {
    let Some(value) = value else { return Ok(false) };
    // A later invalid item still skips the rule after a match.
    items.iter().try_fold(false, |found, item| {
        Ok(found | (kind.compare(&value, item)? == Some(Ordering::Equal)))
    })
}

/// The build writes the place of the pattern in the norms.
pub fn matches(pattern: u16, value: Text<'_>) -> bool {
    let pattern = Ref::<Pattern>(pattern, PhantomData);
    value.is_some_and(|value| pattern.get().is_match(&value))
}

/// The month after the declaration bounds the period code.
pub fn allocation_period(code: Text<'_>, date: Text<'_>) -> bool {
    code.zip(date).and_then(|(code, date)| within_allocation(&code, &date)) == Some(true)
}

/// Stop at the first failure so a later unusable value cannot change the verdict.
pub fn every(rows: &[At], test: &mut dyn FnMut(At) -> Result<bool>) -> Result<bool> {
    Ok(!some(rows, &mut |at| Ok(!test(at)?))?)
}

/// Stop at the first block or field that passes.
pub fn some(rows: &[At], test: &mut dyn FnMut(At) -> Result<bool>) -> Result<bool> {
    for at in rows {
        if test(*at)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The functions that look at the declaration. `up` counts the blocks to climb from
/// `from` before the search.
impl<'a> Scope<'a> {
    pub fn find(&self, from: At, up: usize, id: Id) -> &'a [At] {
        self.tree.find(from, up, id)
    }

    pub fn present(&self, from: At, up: usize, id: Id) -> bool {
        let mut found = self.find(from, up, id).iter();
        found.any(|at| id == id.block() || !self.tree.text(*at).is_empty())
    }

    /// A repeated field has no single value.
    pub fn value(&self, from: At, up: usize, id: Id) -> Result<Text<'a>> {
        match self.find(from, up, id) {
            [] => Ok(None),
            [at] => Ok(Some(self.tree.text(*at).into())),
            _ => Err(Skipped),
        }
    }

    pub fn first(&self, from: At, up: usize, id: Id) -> Text<'a> {
        self.find(from, up, id).first().map(|at| self.tree.text(*at).into())
    }

    /// Sum in file order using binary floating point, then compare the decimal text.
    pub fn sum(&self, from: At, up: usize, id: Id) -> Result<Text<'a>> {
        let amounts = self.find(from, up, id).iter().map(|at| self.tree.text(*at));
        let amounts = amounts.map(|text| double(text).filter(|_| numeric(text)).ok_or(Skipped));
        Ok(Some(amounts.sum::<Result<f64>>()?.to_string().into()))
    }

    #[expect(clippy::needless_pass_by_value, reason = "the build writes every call alike")]
    pub fn check(&self, predicate: Predicate, value: Text<'_>) -> Result<bool> {
        predicate.test(value.as_deref(), self.year).ok_or(Skipped)
    }

    pub fn listed(&self, table: usize, value: Text<'_>) -> bool {
        self.tables.get(table).zip(value).is_some_and(|(table, value)| table.get().contains(&value))
    }

    /// Whether the block of the rule holds a field other than these.
    pub fn other(&self, known: &[&str]) -> bool {
        self.tree.ids(self.root).any(|id| !known.contains(&id))
    }

    /// Whether one of two declarations replaces the other. The rule that calls this
    /// already compares the two establishments.
    pub fn replaces(&self, left: &[At], right: &[At]) -> bool {
        left.first().zip(right.first()).is_some_and(|(a, b)| self.replaced(*a, *b))
    }

    fn replaced(&self, left: At, right: At) -> bool {
        let tree = self.tree;
        let replaces = |declaration| {
            let kind = tree.value(declaration, ids::S20_G00_05_002);
            matches!(kind, Some("03" | "04" | "05"))
        };
        let contracts = |employee| -> Vec<_> {
            let contracts = tree.within(employee, ids::S21_G00_40).iter();
            contracts.map(|at| tree.value(*at, ids::S21_G00_40_001)).collect()
        };
        let same = |a: &At, b: &At| {
            let identity = |at: At| tree.value(at, ids::S21_G00_30_001).map(str::to_lowercase);
            let (x, y) = (contracts(*a), contracts(*b));
            let shared = x.iter().any(|start| start.is_some() && y.contains(start));
            identity(*a) == identity(*b) && x.len() == y.len() && (x.is_empty() || shared)
        };
        // With equal employee counts, one matching pair suffices.
        let [a, b] = [left, right].map(|at| tree.within(at, ids::S21_G00_30));
        replaces(left) != replaces(right)
            && a.len() == b.len()
            && (a.is_empty() || a.iter().any(|a| b.iter().any(|b| same(a, b))))
    }
}

#[cfg(test)]
mod tests {
    use super::{At, Skipped, compare_numbers, days, every, required};
    use std::cmp::Ordering;

    #[test]
    fn numbers_compare_by_value() {
        for (left, right, order) in [
            ("1", "1.00", Ordering::Equal),
            ("007", "7", Ordering::Equal),
            ("-0.00", "0", Ordering::Equal),
            ("9", "10", Ordering::Less),
            ("0.5", "0.45", Ordering::Greater),
            ("0.05", "0.5", Ordering::Less),
            ("-2", "-1.99", Ordering::Less),
            ("-1", "0.01", Ordering::Less),
            ("99999999999999999999.99", "99999999999999999999.98", Ordering::Greater),
        ] {
            assert_eq!(compare_numbers(left, right), Some(order), "{left} {right}");
            assert_eq!(compare_numbers(right, left), Some(order.reverse()), "{right} {left}");
        }
        for text in ["", "-", ".5", "1.", "+1", "1e5", "1,5"] {
            assert_eq!(compare_numbers(text, "1"), None, "{text}");
            assert_eq!(compare_numbers("1", text), None, "{text}");
        }
    }

    #[test]
    fn required_distinguishes_absent_from_empty() {
        assert!(matches!(required(None), Err(Skipped)));
        assert!(matches!(required(Some("".into())), Ok(Some(value)) if value.is_empty()));
    }

    #[test]
    fn day_count_defaults_to_one_for_missing_or_invalid_dates() {
        let start = Some("01012026".into());
        let end = Some("03012026".into());
        assert_eq!(days(start.clone(), end.clone()).as_deref(), Some("2"));
        assert_eq!(days(None, end).as_deref(), Some("1"));
        assert_eq!(days(start.clone(), None).as_deref(), Some("1"));
        assert_eq!(days(start, Some("31022026".into())).as_deref(), Some("1"));
    }

    #[test]
    fn every_stops_before_a_later_unusable_value() {
        let result =
            every(&[At(1), At(2)], &mut |at| if at == At(1) { Ok(false) } else { Err(Skipped) });
        assert!(matches!(result, Ok(false)));
    }
}
