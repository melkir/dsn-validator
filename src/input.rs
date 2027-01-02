//! Lines of a declaration file, read as DSN-Val does.
use crate::{id::Id, norm::block_of};

/// The fields of a file, and the texts that they refer to.
#[derive(Default)]
pub struct File<'a> {
    pub fields: Vec<Field>,
    pub texts: Texts<'a>,
}

/// A line. A large file has nearly a million of them, so they say where the value is
/// instead of holding it.
#[derive(Debug)]
pub struct Field {
    /// The number of the field, if a norm has it.
    pub number: Option<Id>,
    start: u32,
    length: u32,
    line: u32,
    source: Source,
    /// The field opens a new occurrence of its block.
    pub opens: bool,
    /// How many times the line has spaces or characters that DSN-Val ignores.
    pub untidy: u8,
    /// The value held nothing but control characters.
    pub emptied: bool,
}

/// Where the value of a field is.
#[derive(Clone, Copy, Debug)]
enum Source {
    File,
    /// It has accents or control characters, or the file is not UTF-8.
    Copies,
}

#[derive(Default)]
pub struct Texts<'a> {
    /// The whole file, if it is UTF-8 as ASCII is. Checking that once makes each value
    /// quick to read.
    input: Option<&'a str>,
    copies: String,
    /// The lines of the fields that no norm has, in order.
    unknown: Vec<(u32, &'a str)>,
}

/// The largest file that the positions of its values can describe, even if every
/// character takes two bytes in the copies.
pub const LARGEST: usize = 1 << 31;

impl Field {
    pub fn line(&self) -> usize {
        self.line.try_into().unwrap_or(usize::MAX)
    }
}

impl Texts<'_> {
    pub fn id(&self, field: &Field) -> &str {
        if let Some(name) = field.number.and_then(Id::name) {
            return name;
        }
        let place = self.unknown.binary_search_by_key(&field.line, |(line, _)| *line).ok();
        place.and_then(|place| self.unknown.get(place)).map_or("", |(_, id)| id)
    }

    /// The number of the block of a field, which a norm can have without the field.
    pub fn block(&self, field: &Field) -> Option<Id> {
        field.number.map_or_else(|| Id::of(block_of(self.id(field))), Id::block)
    }

    pub fn value(&self, field: &Field) -> &str {
        let text = match field.source {
            Source::File => self.input.unwrap_or_default(),
            Source::Copies => &self.copies,
        };
        let range = usize::try_from(field.start).ok().zip(usize::try_from(field.length).ok());
        range.and_then(|(start, length)| text.get(start..start + length)).unwrap_or_default()
    }
}

/// The fields of each block, once `opens` is known.
pub fn blocks(fields: &[Field]) -> impl Iterator<Item = &[Field]> {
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
pub fn parse(input: &[u8]) -> Result<File<'_>, usize> {
    // Reserve the exact size, as growing would waste memory on large files. The
    // shortest field has 17 bytes: do not reserve for a file of empty lines.
    let count = lines(input).count().min(input.len() / 17);
    let mut file = File::new(input, count);
    for (line, start, record) in lines(input) {
        file.add(line, start, record).ok_or(line)?;
    }
    Ok(file)
}

/// The lines that are well formed, and how many lines there are.
pub fn readable(input: &[u8]) -> (File<'_>, usize) {
    let mut file = File::new(input, 0);
    let read = lines(input).map(|(line, start, record)| file.add(line, start, record));
    let count = read.count();
    (file, count)
}

/// The number, position and text of each line.
fn lines(input: &[u8]) -> impl Iterator<Item = (usize, usize, &[u8])> {
    let lines = input.strip_suffix(b"\n").unwrap_or(input).split(|b| *b == b'\n');
    (1..).zip(lines).scan(0, |next, (line, record)| {
        let start = *next;
        *next += record.len() + 1;
        Some((line, start, record))
    })
}

impl<'a> File<'a> {
    fn new(input: &'a [u8], count: usize) -> Self {
        let texts = Texts { input: str::from_utf8(input).ok(), ..Texts::default() };
        Self { fields: Vec::with_capacity(count), texts }
    }

    /// Read a line, or nothing if it is malformed.
    fn add(&mut self, line: usize, start: usize, record: &'a [u8]) -> Option<()> {
        let record = record.strip_suffix(b"\r").unwrap_or(record);
        let (id, value) = record.split_at_checked(record.iter().position(|b| *b == b',')?)?;
        let value = value.strip_prefix(b",")?;
        let (tidy_id, tidy_value) = (id.trim_ascii_end(), value.trim_ascii_start());
        let id_text = str::from_utf8(tidy_id).ok().filter(|id| is_field(id))?;
        // Nearly every value is printable ASCII.
        let plain = tidy_value.iter().fold(true, |plain, b| plain & (0x20..0x7f).contains(b));
        let controlled = !plain && tidy_value.iter().any(|b| char::from(*b).is_control());
        let untidy = [
            tidy_id != id || tidy_value != value,
            tidy_value.starts_with(b"' ") || tidy_value.ends_with(b" '"),
            controlled,
        ];
        let (source, start, length) = if plain && self.texts.input.is_some() {
            let bare = tidy_value.strip_prefix(b"'")?.strip_suffix(b"'")?;
            (Source::File, start + record.len() - tidy_value.len() + 1, bare.len())
        } else {
            let characters = tidy_value.iter().copied().map(char::from);
            let text: String = characters.filter(|c| !c.is_control()).collect();
            let bare = text.strip_prefix('\'')?.strip_suffix('\'')?;
            let start = self.texts.copies.len();
            self.texts.copies.push_str(bare);
            (Source::Copies, start, bare.len())
        };
        let (number, line) = (Id::of(id_text), line.try_into().ok()?);
        if number.is_none() {
            self.texts.unknown.push((line, id_text));
        }
        self.fields.push(Field {
            number,
            start: start.try_into().ok()?,
            length: length.try_into().ok()?,
            line,
            source,
            opens: false,
            untidy: untidy.into_iter().map(u8::from).sum(),
            emptied: length == 0 && controlled,
        });
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, readable};

    #[test]
    fn values_are_read_in_place_or_copied() {
        let input = b"S10.G00.00.001,'plain'\r\n\
            S10.G00.00.002 , 'spaced' \n\
            S10.G00.00.003,'caf\xe9'\n\
            S99.G00.00.001,'a\x01b'\n\
            S10.G00.00.004,'\x01'\n\
            S10.G00.00.005,''";
        let (file, lines) = readable(input);
        let read = file.fields.iter().map(|field| {
            let (id, value) = (file.texts.id(field), file.texts.value(field));
            (field.line(), id, value, field.untidy, field.emptied)
        });
        // The space after the last quote makes the second line malformed.
        let expected = [
            (1, "S10.G00.00.001", "plain", 0, false),
            (3, "S10.G00.00.003", "café", 0, false),
            (4, "S99.G00.00.001", "ab", 1, false),
            (5, "S10.G00.00.004", "", 1, true),
            (6, "S10.G00.00.005", "", 0, false),
        ];
        assert_eq!(read.collect::<Vec<_>>(), expected);
        assert_eq!(lines, 6);
        assert_eq!(parse(input).err(), Some(2));
    }

    #[test]
    fn values_read_the_same_in_utf8_and_latin1() {
        let values = |input: &[u8]| {
            let (file, _) = readable(input);
            file.fields.iter().map(|field| file.texts.value(field).to_string()).collect::<Vec<_>>()
        };
        // Each byte is a character, even in UTF-8.
        let utf8 = "S10.G00.00.001,'a'\nS10.G00.00.002,'é'\nS10.G00.00.003,'b'\n";
        assert_eq!(values(utf8.as_bytes()), ["a", "Ã©", "b"]);
        let latin1 = b"S10.G00.00.001,'a'\nS10.G00.00.002,'\xe9'\nS10.G00.00.003,'b'\n";
        assert_eq!(values(latin1), ["a", "é", "b"]);
    }
}
