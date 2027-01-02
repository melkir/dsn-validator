//! Rules that DSN-Val writes in Java rather than in the language of the norm.
use crate::{
    date,
    eval::numeric,
    input::Field,
    norm::{Fund, Id, Native, Period, ids},
    tree::{At, Tree},
};
use bigdecimal::BigDecimal;
use jiff::civil::Date;
use std::collections::BTreeMap;

pub enum Verdict {
    Pass,
    /// The field or block to report.
    Fail(At),
    /// DSN-Val reports the failure without a field or a line.
    Unplaced,
    /// The rule needs a value that is not usable.
    Skip,
}

impl Native {
    /// Judge one block of the file.
    pub fn test(self, tree: &Tree<'_>, block: At) -> Verdict {
        match self {
            Self::Activity => activity(tree, block),
            Self::AttachmentPeriod => attachment_period(tree, block),
            Self::Base(period, fund) => base(tree, block, period, fund),
            Self::ChangeDepth => change_depth(tree, block),
            Self::DeclarationTotal => declaration_total(tree, block),
            Self::FieldTotal => field_total(tree, block),
            Self::PayKinds => pay_kinds(tree, block),
            Self::PaymentMonth => payment_month(tree, block),
            Self::SingleChange => single_change(tree, block),
        }
    }
}

const HEADER: Id = ids::S10_G00_00;
const DECLARATION: Id = ids::S20_G00_05;
const EMPLOYEE: Id = ids::S21_G00_30;
const CONTRACT: Id = ids::S21_G00_40;
const CONTRACT_ID: Id = ids::S21_G00_40_009;
const CHANGE: Id = ids::S21_G00_41;
const PAYMENT: Id = ids::S21_G00_50;
const PAY: Id = ids::S21_G00_51;
const PAID_CONTRACT: Id = ids::S21_G00_51_010;
const PAY_KIND: Id = ids::S21_G00_51_011;

fn fail_at(found: Option<At>) -> Verdict {
    found.map_or(Verdict::Pass, Verdict::Fail)
}

/// A total that is not a number counts as zero.
fn total(tree: &Tree<'_>, block: At, id: Id, expected: usize) -> Verdict {
    let number = |text: &str| numeric(text).then(|| text.parse::<BigDecimal>().ok()).flatten();
    let expected = u64::try_from(expected).map_or_default(BigDecimal::from);
    match tree.first(block, id) {
        Some(at) if number(tree.text(at)).unwrap_or_default() == expected => Verdict::Pass,
        found => Verdict::Fail(found.unwrap_or(block)),
    }
}

/// Every line counts, up to the end of the block that holds the total.
fn field_total(tree: &Tree<'_>, trailer: At) -> Verdict {
    const TOTAL: Id = ids::S90_G00_90_001;
    match (tree.first(trailer, TOTAL), tree.first(trailer, ids::S90_G00_90_002)) {
        (None, _) => Verdict::Pass,
        (Some(at), None) => Verdict::Fail(at),
        _ => total(tree, trailer, TOTAL, tree.block(trailer).last().map_or(0, Field::line)),
    }
}

/// The declarations of a file without a header are not counted.
fn declaration_total(tree: &Tree<'_>, trailer: At) -> Verdict {
    if tree.all(HEADER).is_empty() {
        return Verdict::Pass;
    }
    total(tree, trailer, ids::S90_G00_90_002, tree.all(DECLARATION).len())
}

/// The month of a date field.
fn month(tree: &Tree<'_>, block: At, id: Id) -> Option<Date> {
    date::parse(tree.value(block, id)?).map(Date::first_of_month)
}

/// The month that the declaration around a block is about.
fn declared_month(tree: &Tree<'_>, block: At) -> Option<Date> {
    month(tree, tree.above(block, DECLARATION)?, ids::S20_G00_05_005)
}

fn declaration_kind<'a>(tree: &'a Tree<'_>, block: At) -> Option<&'a str> {
    tree.value(tree.above(block, DECLARATION)?, ids::S20_G00_05_001)
}

/// A change modifies one attribute, besides its dates and depth.
fn attributes<'a>(tree: &'a Tree<'_>, change: At) -> impl Iterator<Item = &'a str> {
    let fields = tree.ids(change);
    fields.filter(|id| {
        let details = ["001", "012", "014", "021", "028", "054"];
        !details.iter().any(|detail| id.ends_with(detail))
    })
}

fn single_change(tree: &Tree<'_>, change: At) -> Verdict {
    match attributes(tree, change).nth(1) {
        None => Verdict::Pass,
        Some(_) => tree.first(change, ids::S21_G00_41_001).map_or(Verdict::Unplaced, Verdict::Fail),
    }
}

/// The earliest change of each attribute states how far back it goes, and the
/// others do not.
fn change_depth(tree: &Tree<'_>, contract: At) -> Verdict {
    let changes = tree.within(contract, CHANGE);
    let attribute = |change: At| attributes(tree, change).next();
    let date = |change| date::parse(tree.value(change, ids::S21_G00_41_001)?);
    let depth = |change| tree.first(change, ids::S21_G00_41_028);
    let rivals = |change| {
        let wanted = attribute(change);
        let same = changes.iter().copied().filter(move |other| attribute(*other) == wanted);
        same.filter(move |_| wanted.is_some())
    };
    if changes.iter().any(|change| date(*change).is_none() && rivals(*change).count() > 1) {
        return Verdict::Skip;
    }
    // Of two changes on the same date, the first with a depth wins, or the last.
    let rank = |change: &At| match depth(*change) {
        Some(_) => (date(*change), 0, change.0),
        None => (date(*change), 1, !change.0),
    };
    let first = |change| rivals(change).min_by_key(rank);
    // Report only the last offending change in file order, regardless of date.
    let wrong = changes.iter().rev().copied();
    let wrong =
        wrong.filter(|change| (first(*change) == Some(*change)) != depth(*change).is_some());
    fail_at(wrong.map(|change| depth(change).unwrap_or(change)).next())
}

/// A payment is in the declared month, unless its net amount was already paid.
fn payment_month(tree: &Tree<'_>, employee: At) -> Verdict {
    const DATE: Id = ids::S21_G00_50_001;
    let establishment = tree.above(employee, ids::S21_G00_11);
    let postal = establishment.and_then(|at| tree.value(at, ids::S21_G00_11_004));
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
        let kinds = tree.within(payment, ids::S21_G00_58_003).iter();
        kinds.map(|at| tree.text(*at)).any(|kind| kind == "03")
    };
    let mut dated = payments.iter().zip(months);
    let wrong = dated.find(|(payment, month)| {
        !settled(***payment) && (*month > declared || !later && *month == declared)
    });
    fail_at(wrong.and_then(|(payment, _)| tree.first(**payment, DATE)))
}

/// Each contract paid in a monthly declaration has every main kind of pay.
fn pay_kinds(tree: &Tree<'_>, declaration: At) -> Verdict {
    const REQUIRED: [&str; 4] = ["001", "002", "003", "010"];
    const ADDITIONAL: [&str; 10] =
        ["012", "013", "016", "017", "018", "019", "020", "021", "022", "023"];
    if !matches!(declaration_kind(tree, declaration), Some("01" | "09")) {
        return Verdict::Pass;
    }
    let kind = |pay| tree.value(pay, PAY_KIND).unwrap_or_default();
    let concerned = |pay: At, key: &str| {
        let employee = tree.above(pay, EMPLOYEE).unwrap_or(declaration);
        let mut contracts = tree.within(employee, CONTRACT).iter();
        contracts.any(|contract| {
            tree.value(*contract, CONTRACT_ID) == Some(key)
                && tree.value(*contract, ids::S21_G00_40_007) != Some("93")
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
fn activity(tree: &Tree<'_>, employee: At) -> Verdict {
    const UNIT: Id = ids::S21_G00_40_011;
    let declared = declared_month(tree, employee);
    let mut concerned = BTreeMap::new();
    for contract in tree.within(employee, CONTRACT) {
        let Some(key) = tree.value(*contract, CONTRACT_ID) else {
            continue;
        };
        if matches!(tree.value(*contract, UNIT), Some("10" | "12")) {
            concerned.insert(key, tree.first(*contract, UNIT));
        }
        let mut ends = tree.within(*contract, ids::S21_G00_62).iter();
        // A missing or invalid end date counts as an earlier end for this check.
        let ended = ends.any(|end| {
            let month = month(tree, *end, ids::S21_G00_62_001);
            tree.value(*end, ids::S21_G00_62_002) != Some("099")
                && declared.is_some_and(|declared| month.is_none_or(|month| month < declared))
        });
        if ended {
            concerned.remove(key);
        }
    }
    let pays = tree.within(employee, PAY);
    let paid = |key| pays.iter().filter(move |pay| tree.value(**pay, PAID_CONTRACT) == Some(key));
    let active = |pay: &At| !tree.within(*pay, ids::S21_G00_53).is_empty();
    concerned.retain(|key, _| paid(key).next().is_some() && !paid(key).any(active));
    fail_at(concerned.into_values().flatten().min())
}

/// A contribution base relies on a contract that declares a pension fund.
fn base(tree: &Tree<'_>, employee: At, period: Period, fund: Fund) -> Verdict {
    const KIND: Id = ids::S21_G00_78_001;
    let (monthly, general) = (period == Period::Monthly, fund == Fund::General);
    if monthly == (declaration_kind(tree, employee) == Some("07")) {
        return Verdict::Pass;
    }
    let funded = |contract: At| {
        let codes = |id| tree.within(contract, id).iter().map(|at| tree.text(*at));
        let former = codes(ids::S21_G00_41_023).filter(|_| monthly);
        let special = |code: &str| code.len() == 2 && ("01"..="37").contains(&code);
        let digits = |code: &str| code.bytes().all(|b| b.is_ascii_digit());
        let accepted = |code: &str| general || special(code) && digits(code);
        codes(ids::S21_G00_40_022).any(accepted)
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
        let direct = tree.value(block, ids::S21_G00_78_006).filter(|_| monthly);
        let key = direct.or_else(|| tree.value(pay, PAID_CONTRACT));
        let contracts = tree.within(employee, CONTRACT).iter().copied();
        let mut contracts =
            contracts.filter(|at| key.is_some() && tree.value(*at, CONTRACT_ID) == key).peekable();
        contracts.peek().is_some() && !contracts.any(funded)
    });
    fail_at(wrong)
}

/// Use month end for an ongoing contract or reason 099. Missing required
/// fields skip the check. An invalid boundary matches no period.
fn contract_period(tree: &Tree<'_>, contract: At) -> Option<[Option<Date>; 2]> {
    let start = tree.value(contract, ids::S21_G00_40_001).filter(|start| !start.is_empty())?;
    let month_end = || declared_month(tree, contract).map(Date::last_of_month);
    let end = match tree.first(contract, ids::S21_G00_62) {
        None => Some(month_end()?),
        Some(end) => {
            let date = tree.value(end, ids::S21_G00_62_001)?;
            match tree.value(end, ids::S21_G00_62_002)? {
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
fn attachment_period(tree: &Tree<'_>, base: At) -> Verdict {
    const END: Id = ids::S21_G00_78_003;
    let value = |id| tree.value(base, id);
    let (Some("31"), Some(from), Some(to), Some(key), Some(employee)) = (
        value(ids::S21_G00_78_001),
        value(ids::S21_G00_78_002),
        tree.first(base, END),
        value(ids::S21_G00_78_005).filter(|key| !key.is_empty()),
        tree.above(base, EMPLOYEE),
    ) else {
        return Verdict::Pass;
    };
    let same = |at: &&At| {
        let id = tree.value(**at, ids::S21_G00_70_012);
        id.is_some_and(|id| id.to_lowercase() == key.to_lowercase())
    };
    let affiliations: Vec<_> =
        tree.within(employee, ids::S21_G00_70).iter().filter(same).copied().collect();
    let shared = affiliations.iter().any(|at| tree.first(*at, ids::S21_G00_70_016).is_some());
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
