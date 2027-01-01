//! Rules that DSN-Val writes in Java rather than in the language of the norm.
use crate::{
    check, date,
    id::{Id, id},
    norm::{self, numeric},
    tree::Tree,
};
use bigdecimal::BigDecimal;
use jiff::civil::Date;
use std::collections::BTreeMap;

pub enum Verdict {
    Pass,
    /// The field or block to report.
    Fail(usize),
    /// DSN-Val reports the failure without a field or a line.
    Unplaced,
    /// The rule needs a value that is not usable.
    Skip,
}

/// Judges one block of the file.
pub type Rule = fn(&Tree<'_>, usize) -> Verdict;

const HEADER: Id = id!(check::HEADER);
const DECLARATION: Id = id!(norm::DECLARATION);
const EMPLOYEE: Id = id!("S21.G00.30");
const CONTRACT: Id = id!("S21.G00.40");
const CONTRACT_ID: Id = id!("S21.G00.40.009");
const CHANGE: Id = id!("S21.G00.41");
const PAYMENT: Id = id!("S21.G00.50");
const PAY: Id = id!("S21.G00.51");
const PAID_CONTRACT: Id = id!("S21.G00.51.010");
const PAY_KIND: Id = id!("S21.G00.51.011");

fn fail_at(found: Option<usize>) -> Verdict {
    found.map_or(Verdict::Pass, Verdict::Fail)
}

/// A total that is not a number counts as zero.
fn total(tree: &Tree<'_>, block: usize, id: Id, expected: usize) -> Verdict {
    let number = |text: &str| numeric(text).then(|| text.parse::<BigDecimal>().ok()).flatten();
    let expected = u64::try_from(expected).map_or_default(BigDecimal::from);
    match tree.first(block, id) {
        Some(at) if number(tree.text(at)).unwrap_or_default() == expected => Verdict::Pass,
        found => Verdict::Fail(found.unwrap_or(block)),
    }
}

/// Every line counts, up to the end of the block that holds the total.
pub fn field_total(tree: &Tree<'_>, trailer: usize) -> Verdict {
    const TOTAL: Id = id!("S90.G00.90.001");
    match (tree.first(trailer, TOTAL), tree.first(trailer, id!("S90.G00.90.002"))) {
        (None, _) => Verdict::Pass,
        (Some(at), None) => Verdict::Fail(at),
        _ => total(tree, trailer, TOTAL, tree.block(trailer).last().map_or(0, |field| field.line)),
    }
}

/// The declarations of a file without a header are not counted.
pub fn declaration_total(tree: &Tree<'_>, trailer: usize) -> Verdict {
    if tree.all(HEADER).is_empty() {
        return Verdict::Pass;
    }
    total(tree, trailer, id!("S90.G00.90.002"), tree.all(DECLARATION).len())
}

/// The month of a date field.
fn month(tree: &Tree<'_>, block: usize, id: Id) -> Option<Date> {
    date::parse(tree.value(block, id)?).map(Date::first_of_month)
}

/// The month that the declaration around a block is about.
fn declared_month(tree: &Tree<'_>, block: usize) -> Option<Date> {
    month(tree, tree.above(block, DECLARATION)?, id!("S20.G00.05.005"))
}

fn declaration_kind<'a>(tree: &'a Tree<'_>, block: usize) -> Option<&'a str> {
    tree.value(tree.above(block, DECLARATION)?, id!("S20.G00.05.001"))
}

/// A change modifies one attribute, besides its dates and depth.
fn attributes<'a>(tree: &'a Tree<'_>, change: usize) -> impl Iterator<Item = &'a str> {
    let fields = tree.block(change).iter().map(|field| field.id);
    fields.filter(|id| {
        let details = ["001", "012", "014", "021", "028", "054"];
        !details.iter().any(|detail| id.ends_with(detail))
    })
}

pub fn single_change(tree: &Tree<'_>, change: usize) -> Verdict {
    match attributes(tree, change).nth(1) {
        None => Verdict::Pass,
        Some(_) => {
            tree.first(change, id!("S21.G00.41.001")).map_or(Verdict::Unplaced, Verdict::Fail)
        }
    }
}

/// The earliest change of each attribute states how far back it goes, and the
/// others do not.
pub fn change_depth(tree: &Tree<'_>, contract: usize) -> Verdict {
    let changes = tree.within(contract, CHANGE);
    let attribute = |change: usize| attributes(tree, change).next();
    let date = |change| date::parse(tree.value(change, id!("S21.G00.41.001"))?);
    let depth = |change| tree.first(change, id!("S21.G00.41.028"));
    let rivals = |change| {
        let wanted = attribute(change);
        let same = changes.iter().copied().filter(move |other| attribute(*other) == wanted);
        same.filter(move |_| wanted.is_some())
    };
    if changes.iter().any(|change| date(*change).is_none() && rivals(*change).count() > 1) {
        return Verdict::Skip;
    }
    // Of two changes on the same date, the first with a depth wins, or the last.
    let rank = |change: &usize| match depth(*change) {
        Some(_) => (date(*change), 0, *change),
        None => (date(*change), 1, usize::MAX - change),
    };
    let first = |change| rivals(change).min_by_key(rank);
    // Report only the last offending change in file order, regardless of date.
    let wrong = changes.iter().rev().copied();
    let wrong =
        wrong.filter(|change| (first(*change) == Some(*change)) != depth(*change).is_some());
    fail_at(wrong.map(|change| depth(change).unwrap_or(change)).next())
}

/// A payment is in the declared month, unless its net amount was already paid.
pub fn payment_month(tree: &Tree<'_>, employee: usize) -> Verdict {
    const DATE: Id = id!("S21.G00.50.001");
    let establishment = tree.above(employee, id!("S21.G00.11"));
    let postal = establishment.and_then(|at| tree.value(at, id!("S21.G00.11.004")));
    // One without a date is only reported as such.
    let payments = tree.within(employee, PAYMENT).iter();
    let payments: Vec<_> = payments.filter(|at| tree.first(**at, DATE).is_some()).collect();
    match postal {
        _ if payments.is_empty() => return Verdict::Pass,
        Some(postal) if postal.starts_with("98") => return Verdict::Pass,
        // Skip the check for an empty or one-character postal code. If absent, continue.
        Some(postal) if postal.chars().nth(1).is_none() => return Verdict::Skip,
        Some(_) | None => (),
    }
    let months: Option<Vec<_>> = payments.iter().map(|at| month(tree, **at, DATE)).collect();
    let Some((declared, months)) = declared_month(tree, employee).zip(months) else {
        return Verdict::Skip;
    };
    let later = months.iter().any(|month| *month > declared);
    let settled = |payment| {
        let kinds = tree.within(payment, id!("S21.G00.58.003")).iter();
        kinds.map(|at| tree.text(*at)).any(|kind| kind == "03")
    };
    let mut dated = payments.iter().zip(months);
    let wrong = dated.find(|(payment, month)| {
        !settled(***payment) && (*month > declared || !later && *month == declared)
    });
    fail_at(wrong.and_then(|(payment, _)| tree.first(**payment, DATE)))
}

/// Each contract paid in a monthly declaration has every main kind of pay.
pub fn pay_kinds(tree: &Tree<'_>, declaration: usize) -> Verdict {
    const REQUIRED: [&str; 4] = ["001", "002", "003", "010"];
    const ADDITIONAL: [&str; 10] =
        ["012", "013", "016", "017", "018", "019", "020", "021", "022", "023"];
    if !matches!(declaration_kind(tree, declaration), Some("01" | "09")) {
        return Verdict::Pass;
    }
    let kind = |pay| tree.value(pay, PAY_KIND).unwrap_or_default();
    let concerned = |pay: usize, key: &str| {
        let employee = tree.above(pay, EMPLOYEE).unwrap_or(declaration);
        let mut contracts = tree.within(employee, CONTRACT).iter();
        contracts.any(|contract| {
            tree.value(*contract, CONTRACT_ID) == Some(key)
                && tree.value(*contract, id!("S21.G00.40.007")) != Some("93")
        })
    };
    let mut pays = tree.within(declaration, PAY).iter().copied();
    let wrong = pays.find(|pay| {
        let (Some(payment), Some(key)) = (tree.parent(*pay), tree.value(*pay, PAID_CONTRACT))
        else {
            return false;
        };
        let known = REQUIRED.contains(&kind(*pay)) || ADDITIONAL.contains(&kind(*pay));
        let same = tree.within(payment, PAY).iter().copied();
        let same = same.filter(|pay| tree.value(*pay, PAID_CONTRACT) == Some(key));
        let kinds: Vec<_> = same.map(kind).collect();
        known && !REQUIRED.iter().all(|kind| kinds.contains(kind)) && concerned(*pay, key)
    });
    fail_at(wrong.and_then(|pay| tree.first(pay, PAY_KIND)))
}

/// A paid contract measured in hours or days states an activity, unless it
/// ended before the declared month.
pub fn activity(tree: &Tree<'_>, employee: usize) -> Verdict {
    const UNIT: Id = id!("S21.G00.40.011");
    let declared = declared_month(tree, employee);
    let mut concerned = BTreeMap::new();
    for contract in tree.within(employee, CONTRACT) {
        let Some(key) = tree.value(*contract, CONTRACT_ID) else {
            continue;
        };
        if matches!(tree.value(*contract, UNIT), Some("10" | "12")) {
            concerned.insert(key, tree.first(*contract, UNIT));
        }
        let mut ends = tree.within(*contract, id!("S21.G00.62")).iter();
        // A missing or invalid end date counts as an earlier end for this check.
        let ended = ends.any(|end| {
            let month = month(tree, *end, id!("S21.G00.62.001"));
            tree.value(*end, id!("S21.G00.62.002")) != Some("099")
                && declared.is_some_and(|declared| month.is_none_or(|month| month < declared))
        });
        if ended {
            concerned.remove(key);
        }
    }
    let pays = tree.within(employee, PAY);
    let paid = |key| pays.iter().filter(move |pay| tree.value(**pay, PAID_CONTRACT) == Some(key));
    let active = |pay: &usize| !tree.within(*pay, id!("S21.G00.53")).is_empty();
    concerned.retain(|key, _| paid(key).next().is_some() && !paid(key).any(active));
    fail_at(concerned.into_values().flatten().min())
}

/// A contribution base relies on a contract that declares a pension fund.
fn base(tree: &Tree<'_>, employee: usize, termination: bool, general: bool) -> Verdict {
    const KIND: Id = id!("S21.G00.78.001");
    if (declaration_kind(tree, employee) == Some("07")) != termination {
        return Verdict::Pass;
    }
    let funded = |contract: usize| {
        let codes = |id| tree.within(contract, id).iter().map(|at| tree.text(*at));
        let former = codes(id!("S21.G00.41.023")).filter(|_| !termination);
        let special = |code: &str| code.len() == 2 && ("01"..="37").contains(&code);
        let digits = |code: &str| code.bytes().all(|b| b.is_ascii_digit());
        let accepted = |code: &str| general || special(code) && digits(code);
        codes(id!("S21.G00.40.022")).any(accepted)
            || former.into_iter().any(|c| c == "99" || accepted(c))
    };
    let wrong = tree.within(employee, KIND).iter().copied().find(|at| {
        let concerned = match tree.text(*at) {
            "20" => general,
            "21" | "34" | "35" | "36" | "39" | "40" => !general,
            _ => false,
        };
        let block = tree.start(*at);
        let pay = tree.parent(block).and_then(|payment| tree.first(payment, PAY));
        let Some(pay) = pay.filter(|_| concerned) else {
            return false;
        };
        let direct = tree.value(block, id!("S21.G00.78.006")).filter(|_| !termination);
        let key = direct.or_else(|| tree.value(pay, PAID_CONTRACT));
        let contracts = tree.within(employee, CONTRACT).iter().copied();
        let mut contracts =
            contracts.filter(|at| key.is_some() && tree.value(*at, CONTRACT_ID) == key).peekable();
        contracts.peek().is_some() && !contracts.any(funded)
    });
    fail_at(wrong)
}

pub fn monthly_special_base(tree: &Tree<'_>, employee: usize) -> Verdict {
    base(tree, employee, false, false)
}

pub fn monthly_general_base(tree: &Tree<'_>, employee: usize) -> Verdict {
    base(tree, employee, false, true)
}

pub fn termination_special_base(tree: &Tree<'_>, employee: usize) -> Verdict {
    base(tree, employee, true, false)
}

pub fn termination_general_base(tree: &Tree<'_>, employee: usize) -> Verdict {
    base(tree, employee, true, true)
}

/// Use month end for an ongoing contract or reason 099. Missing required
/// fields skip the check. An invalid boundary matches no period.
fn contract_period(tree: &Tree<'_>, contract: usize) -> Option<[Option<Date>; 2]> {
    let start = tree.value(contract, id!("S21.G00.40.001")).filter(|start| !start.is_empty())?;
    let month_end = || declared_month(tree, contract).map(Date::last_of_month);
    let end = match tree.first(contract, id!("S21.G00.62")) {
        None => Some(month_end()?),
        Some(end) => {
            let date = tree.value(end, id!("S21.G00.62.001"))?;
            match tree.value(end, id!("S21.G00.62.002"))? {
                "099" => Some(month_end()?),
                _ => date::parse(date),
            }
        }
    };
    Some([date::parse(start), end])
}

/// A contribution period falls within every contract of the employee that has
/// its affiliation, unless this affiliation covers several contracts.
/// Declarations of kind 07 may not name an affiliation here.
pub fn attachment_period(tree: &Tree<'_>, base: usize) -> Verdict {
    const END: Id = id!("S21.G00.78.003");
    let value = |id| tree.value(base, id);
    let (Some("31"), Some(from), Some(to), Some(key), Some(employee)) = (
        value(id!("S21.G00.78.001")),
        value(id!("S21.G00.78.002")),
        tree.first(base, END),
        value(id!("S21.G00.78.005")).filter(|key| !key.is_empty()),
        tree.above(base, EMPLOYEE),
    ) else {
        return Verdict::Pass;
    };
    let same = |at: &&usize| {
        let id = tree.value(**at, id!("S21.G00.70.012"));
        id.is_some_and(|id| id.to_lowercase() == key.to_lowercase())
    };
    let affiliations: Vec<_> =
        tree.within(employee, id!("S21.G00.70")).iter().filter(same).copied().collect();
    let shared = affiliations.iter().any(|at| tree.first(*at, id!("S21.G00.70.016")).is_some());
    if shared || declaration_kind(tree, base) == Some("07") {
        return Verdict::Pass;
    }
    let [from, until] = [from, tree.text(to)].map(date::parse);
    for affiliation in &affiliations {
        let contract = tree.parent(*affiliation);
        let Some([start, end]) = contract.and_then(|contract| contract_period(tree, contract))
        else {
            return Verdict::Skip;
        };
        let after = start.zip(from).is_some_and(|(start, from)| start <= from);
        let before = until.zip(end).is_some_and(|(until, end)| until <= end);
        if !after || !before {
            return Verdict::Fail(to);
        }
    }
    // Contrary to its description, the rule also rejects an unknown affiliation.
    if affiliations.is_empty() { Verdict::Fail(to) } else { Verdict::Pass }
}
