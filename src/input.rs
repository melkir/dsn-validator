//! Lines of a declaration file, read as DSN-Val does.
use crate::{id::Id, norm::block_of};
use std::borrow::Cow;

#[derive(Debug, PartialEq)]
pub struct Field<'a> {
    pub id: &'a str,
    /// The numbers of the field and of its block, if a norm has them.
    pub number: Option<Id>,
    pub block: Option<Id>,
    /// Part of the file, or a copy if it has accents or control characters.
    pub value: Cow<'a, str>,
    pub line: usize,
    /// The field opens a new occurrence of its block.
    pub opens: bool,
    /// How many times the line has spaces or characters that DSN-Val ignores.
    pub untidy: usize,
    /// The value held nothing but control characters.
    pub emptied: bool,
}

/// The fields of each block, once `opens` is known.
pub fn blocks<'t, 'a>(fields: &'t [Field<'a>]) -> impl Iterator<Item = &'t [Field<'a>]> {
    fields.chunk_by(|_, next| !next.opens)
}

pub fn is_field(id: &str) -> bool {
    let shape = b"S00.G00.00.000";
    id.len() == shape.len()
        && id.bytes().zip(shape).all(|(b, shape)| match shape {
            b'0' => b.is_ascii_digit(),
            _ => b == *shape,
        })
}

/// DSN files are in Latin-1, where each byte is one character.
pub fn decode(bytes: &[u8]) -> String {
    bytes.iter().copied().map(char::from).collect()
}

/// Whether the accents of a file are in UTF-8. The same bytes would hardly make
/// sense in Latin-1.
pub fn is_utf8(bytes: &[u8]) -> bool {
    !bytes.is_ascii() && str::from_utf8(bytes).is_ok()
}

/// Lines such as S10.G00.00.001,'value', or the number of the first line that
/// is not.
pub fn parse(input: &[u8]) -> Result<Vec<Field<'_>>, usize> {
    let input = input.strip_suffix(b"\n").unwrap_or(input);
    let lines = || input.split(|b| *b == b'\n');
    // Reserve the exact size, as growing would waste memory on large files. The
    // shortest field has 17 bytes: do not reserve for a file of empty lines.
    let mut fields = Vec::with_capacity(lines().count().min(input.len() / 17));
    for (line, record) in (1..).zip(lines()) {
        fields.push(field(record, line).ok_or(line)?);
    }
    Ok(fields)
}

/// The lines that are well formed, and how many lines there are.
pub fn readable(input: &[u8]) -> (Vec<Field<'_>>, usize) {
    let input = input.strip_suffix(b"\n").unwrap_or(input);
    let lines = || input.split(|b| *b == b'\n');
    let fields = (1..).zip(lines()).filter_map(|(line, record)| field(record, line));
    (fields.collect(), lines().count())
}

/// The text between the quotes around a value.
fn bare(text: &str) -> Option<&str> {
    text.strip_prefix('\'')?.strip_suffix('\'')
}

fn field(record: &[u8], line: usize) -> Option<Field<'_>> {
    let record = record.strip_suffix(b"\r").unwrap_or(record);
    let (id, value) = record.split_at_checked(record.iter().position(|b| *b == b',')?)?;
    let value = value.strip_prefix(b",")?;
    let (tidy_id, tidy_value) = (id.trim_ascii_end(), value.trim_ascii_start());
    // Nearly every value is printable ASCII.
    let plain = tidy_value.iter().fold(true, |plain, b| plain & (0x20..0x7f).contains(b));
    let text = match str::from_utf8(tidy_value) {
        Ok(text) if text.is_ascii() => Cow::Borrowed(text),
        _ => Cow::Owned(decode(tidy_value)),
    };
    let controlled = !plain && text.contains(char::is_control);
    let untidy = [
        tidy_id != id || tidy_value != value,
        text.starts_with("' ") || text.ends_with(" '"),
        controlled,
    ];
    let clean = if controlled { text.replace(char::is_control, "").into() } else { text };
    let value = match clean {
        Cow::Borrowed(text) => Cow::Borrowed(bare(text)?),
        Cow::Owned(text) => Cow::Owned(bare(&text)?.to_string()),
    };
    let id = str::from_utf8(tidy_id).ok().filter(|id| is_field(id))?;
    let number = Id::of(id);
    Some(Field {
        id,
        number,
        block: number.and_then(Id::block).or_else(|| Id::of(block_of(id))),
        line,
        opens: false,
        untidy: untidy.into_iter().filter(|found| *found).count(),
        emptied: value.is_empty() && controlled,
        value,
    })
}
