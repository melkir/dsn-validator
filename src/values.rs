//! Tests that DSN-Val writes in Java, on a single value.
use crate::date;

/// A check on one value, with a separate verdict for an absent field.
#[derive(Clone, Copy)]
pub struct Predicate {
    pub if_absent: bool,
    /// Receives the current year too.
    pub test: Test,
}

/// Test a value against the current year. Return `None` to skip the rule.
type Test = fn(&str, i32) -> Option<bool>;

// The rules call these by the name that the norm gives them, such as isAddress.
pub const IS_ADDRESS: Predicate = Predicate { if_absent: true, test: |s, _| Some(words(s, false)) };
pub const IS_POSTAL_CODE: Predicate = Predicate { if_absent: true, test: |s, _| Some(postal(s)) };
pub const IS_CONTACT: Predicate = Predicate { if_absent: true, test: |s, _| Some(words(s, true)) };
pub const IS_SURNAME: Predicate =
    Predicate { if_absent: true, test: |s, _| Some(words(s, true) && s.matches("--").count() < 2) };
pub const IS_GIVEN_NAME: Predicate =
    Predicate { if_absent: true, test: |s, _| Some(words(s, true) && !s.contains("--")) };
pub const IS_EMAIL: Predicate = Predicate { if_absent: true, test: |s, _| Some(email(s)) };
pub const IS_EMPLOY_LABEL: Predicate =
    Predicate { if_absent: true, test: |s, _| Some(job_title(s)) };
pub const IS_SIREN: Predicate = Predicate { if_absent: true, test: |s, _| Some(identifier(s, 9)) };
pub const IS_SIRET: Predicate =
    Predicate { if_absent: true, test: |s, _| Some(postal_siret(s) || identifier(s, 14)) };
pub const IS_IBAN: Predicate = Predicate { if_absent: true, test: |s, _| iban(s) };
pub const IS_BBAN: Predicate = Predicate { if_absent: true, test: |s, _| bban(s) };
pub const IS_DATE: Predicate =
    Predicate { if_absent: true, test: |s, _| Some(date::lenient(s, true)) };
pub const IS_DATE_MMYYYY: Predicate =
    Predicate { if_absent: true, test: |s, _| Some(s.len() == 6 && date::lenient(s, false)) };
pub const NOT_EMPTY_DATE: Predicate =
    Predicate { if_absent: false, test: |s, _| Some(date::parse(s).is_some()) };
pub const IS_DSN_BIRTHDAY_DATE: Predicate = Predicate {
    if_absent: false,
    test: |s, year| Some(date::parse(s).is_some() && recent(s.get(4..), year)),
};
pub const IS_DSN_BIRTHDAY: Predicate =
    Predicate { if_absent: false, test: |s, year| Some(recent(s.get(4..), year)) };
pub const IS_CODE_ORGANISME_NON_FEDERE: Predicate = Predicate {
    if_absent: false,
    test: |s, _| {
        let digits = s.bytes().all(|b| b.is_ascii_digit());
        Some(s.len() == 9 && s.bytes().all(|b| b.is_ascii_alphanumeric()) && !digits)
    },
};

/// DSN-Val compares calendar years only.
fn recent(birth: Option<&str>, year: i32) -> bool {
    let birth = birth.and_then(|birth| birth.parse::<u16>().ok());
    birth.is_some_and(|birth| (0..120).contains(&(year - i32::from(birth))))
}

/// The alphabet observed for address lines and names.
fn letter(c: char) -> bool {
    matches!(c, 'A'..='Z' | 'a'..='z' | 'À'..='Å' | 'Ç'..='Ï' | 'Ñ'..='Ö'
        | 'Ù'..='Ý' | 'à'..='å' | 'ç'..='ï' | 'ñ'..='ö' | 'ù'..='ý' | 'ÿ')
}

fn postal(value: &str) -> bool {
    value.chars().all(|c| letter(c) || c.is_ascii_digit() || " -.'".contains(c))
}

/// Words with one separator between them. Names accept a double hyphen and a
/// first apostrophe, and addresses accept digits and a period.
fn words(value: &str, name: bool) -> bool {
    if value.is_empty() {
        return true;
    }
    let value = if name { value.strip_prefix('\'').unwrap_or(value) } else { value };
    let (double, single) = if name { ("--", " -'") } else { (". ", " -'.") };
    let value = value.replace(double, " ");
    let mut words = value.split(|c| single.contains(c));
    words.all(|word| {
        !word.is_empty() && word.chars().all(|c| letter(c) || !name && c.is_ascii_digit())
    })
}

/// DSN contact rules have their own syntax, independent of real mailboxes.
fn email(address: &str) -> bool {
    let part = |part: &str| {
        let marks = |c| ".-_".contains(c);
        let doubled = ["..", "--", "__"].iter().any(|pair| part.contains(pair));
        let known = |c: char| c.is_ascii_alphanumeric() || ".-_()".contains(c);
        let edges = part.starts_with(marks) || part.ends_with(marks);
        !part.is_empty() && !edges && !doubled && part.chars().all(known)
    };
    address.split_once('@').is_some_and(|(local, domain)| {
        part(local) && part(domain) && domain.contains('.') && !domain.contains('_')
    })
}

fn job_title(value: &str) -> bool {
    let letters: Vec<_> = value.chars().map(|c| if c == 'i' { 'I' } else { c }).collect();
    let mut repeats = letters.chunk_by(|a, b| a == b);
    letters.first().is_none_or(|c| c.is_alphanumeric())
        && repeats.all(|repeat| match repeat.first() {
            Some('I') => repeat.len() <= 3,
            Some(c) => c.is_ascii_digit() || repeat.len() <= 2,
            None => true,
        })
}

/// The alternative La Poste checksum uses the entire SIRET regardless of
/// length. Each nondigit contributes minus one.
fn postal_siret(s: &str) -> bool {
    let digit = |c: char| c.to_digit(10).map_or(-1, i64::from);
    s.starts_with("356000000") && s.chars().map(digit).sum::<i64>() % 5 == 0
}

/// The Luhn check on the first characters.
fn identifier(s: &str, length: usize) -> bool {
    let digits = s.get(..length).map(|s| s.chars().map(|c| c.to_digit(10)));
    let Some(digits) = digits.and_then(Iterator::collect::<Option<Vec<_>>>) else {
        return false;
    };
    let doubled = |(i, d): (usize, &u32)| {
        if i % 2 == 0 { *d } else { 2 * d % 10 + 2 * d / 10 }
    };
    let sum: u32 = digits.iter().rev().enumerate().map(doubled).sum();
    sum > 0 && sum.is_multiple_of(10)
}

/// Total lengths by country.
const IBAN_LENGTHS: [(usize, &str); 15] = [
    (15, "NO"),
    (16, "BE"),
    (18, "DK FI FO NL"),
    (19, "MK SI"),
    (20, "AT BA EE LT LU XK"),
    (21, "CH HR LI LV"),
    (22, "BG DE GB GE IE ME RS VA"),
    (23, "GI"),
    (24, "AD CZ ES MD RO SE SK VG"),
    (25, "PT"),
    (26, "IS TR"),
    (27, "FR GF GP GR IT MC MQ NC PF PM RE SM TF WF YT"),
    (28, "AL AZ CY HU PL"),
    (29, "UA"),
    (31, "MT"),
];

fn iban(s: &str) -> Option<bool> {
    let country: String = s.chars().take(2).collect();
    if country.chars().count() < 2 {
        return None;
    }
    let mut lengths = IBAN_LENGTHS.iter();
    let known = lengths.find(|(_, codes)| codes.split(' ').any(|code| code == country));
    if known.is_none_or(|(length, _)| s.chars().count() != *length) {
        return Some(false);
    }
    if !s.chars().take(4).all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // Move the country and key to the end, and read each letter as two digits.
    let Some((head, body)) = s.split_at_checked(4).filter(|_| s.is_ascii()) else {
        return Some(false);
    };
    let digits = body.chars().chain(head.chars()).filter_map(|c| c.to_digit(36));
    let append = |key: u32, n| (key * if n < 10 { 10 } else { 100 } + n) % 97;
    Some(digits.fold(0, append) == 1)
}

fn bban(s: &str) -> Option<bool> {
    if s.chars().count() <= 4 {
        return Some(false);
    }
    if !s.starts_with("FR") {
        return Some(true);
    }
    let digits = s.chars().skip(4).filter_map(|c| c.to_digit(36));
    let digits = digits.map(|n| match n {
        0..=9 => n,
        10..=27 => (n - 10) % 9 + 1,
        _ => n - 26, // S through Z map to 2 through 9.
    });
    Some(digits.reduce(|key, n| (key * 10 + n) % 97)? == 0)
}
