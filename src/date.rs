//! Gregorian dates in the DSN formats DDMMYYYY and MMYYYY.
use jiff::{SignedDuration, Span, civil::Date};

pub fn parse(s: &str) -> Option<Date> {
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = |range: std::ops::Range<usize>| s.get(range)?.parse::<i8>().ok();
    let year = s.get(4..8)?.parse().ok()?;
    let date = Date::new(year, part(2..4)?, part(0..2)?).ok()?;
    (year > 0).then_some(date)
}

/// The last day of the month, or of a later one, up to the year 9999.
pub fn month_end(date: Date, offset: u32) -> Date {
    let span = Span::new().try_months(offset);
    span.map_or(Date::MAX, |span| date.saturating_add(span)).last_of_month()
}

pub fn add_days(date: Date, days: i32) -> Date {
    date.saturating_add(SignedDuration::from_hours(24 * i64::from(days)))
}

pub fn days_between(from: Date, to: Date) -> i64 {
    from.duration_until(to).as_hours() / 24
}

/// Derived dates stay after year 1, where they are usable bounds.
pub fn format(date: Date) -> String {
    match date.year() {
        ..1 => "01010001".into(),
        year => format!("{:02}{:02}{year:04}", date.day(), date.month()),
    }
}

/// Up to `limit` characters that hold a number after spaces, and the rest.
fn number(s: &str, limit: usize) -> Option<(i64, &str)> {
    let end = s.char_indices().nth(limit).map_or(s.len(), |(at, _)| at);
    let window = s.get(..end)?.trim_start_matches([' ', '\t']);
    let digits = window.bytes().take_while(u8::is_ascii_digit).count();
    let rest = s.get(end - window.len() + digits..)?;
    Some((window.get(..digits)?.parse().ok()?, rest))
}

/// The year as `DecimalFormat` reads it, with an exponent.
fn year(s: &str) -> Option<i64> {
    let (year, rest) = number(s, usize::MAX)?;
    let Some(power) = rest.strip_prefix('E') else {
        return Some(year);
    };
    let digits = power.strip_prefix('-').unwrap_or(power);
    let digits = digits.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return Some(year);
    }
    let sign = power.len() - power.trim_start_matches('-').len();
    let scale = 10i64.checked_pow(power.get(sign..sign + digits)?.parse().ok()?)?;
    if sign == 0 { year.checked_mul(scale) } else { Some(year / scale) }
}

/// `SimpleDateFormat` reads day and month from windows of two characters, skips
/// leading spaces, and stops at the first nondigit after the year.
pub fn lenient(s: &str, with_day: bool) -> bool {
    let parse = || {
        let (day, rest) = if with_day { number(s, 2)? } else { (1, s) };
        let (month, rest) = number(rest, 2)?;
        // Java narrows the year to an int, and its calendar has a last year.
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "Java truncates here too"
        )]
        let year = year(rest)? as i32;
        // The calendar repeats every 400 years, so any year has a valid equivalent.
        let equivalent = (2000 + year % 400).try_into().ok()?;
        let first = Date::new(equivalent, month.try_into().ok()?, 1).ok()?;
        let days = 1..=first.days_in_month().into();
        Some((1..=292_278_994).contains(&year) && days.contains(&day))
    };
    parse().unwrap_or(false)
}
