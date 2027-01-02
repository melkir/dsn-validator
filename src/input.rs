//! Lines of a declaration file, read as DSN-Val does.
use crate::norm::{Id, Norm, block_of, digits};

/// The fields of a file, and the texts that they refer to.
#[derive(Default)]
pub struct File<'a> {
    pub fields: Vec<Field>,
    pub texts: Texts<'a>,
    /// The last field that the norm has.
    last: Option<Id>,
}

/// A line. A large file has nearly a million of them, so they say where the value is
/// instead of holding it.
#[derive(Debug)]
pub struct Field {
    /// The number of the field, if the norm has it.
    pub id: Option<Id>,
    start: u32,
    length: u32,
    line: u32,
    source: Source,
    /// The field opens a new occurrence of its block.
    pub opens: bool,
    /// How many times the line has spaces or characters that DSN-Val ignores.
    pub untidy: u8,
}

/// Where the value of a field is.
#[derive(Clone, Copy, Debug)]
enum Source {
    File,
    /// It has accents or control characters, or the file is not UTF-8.
    Copies,
    /// Nowhere, as it held nothing but control characters.
    Emptied,
}

#[derive(Default)]
pub struct Texts<'a> {
    /// The whole file, if it is UTF-8 as ASCII is. Checking that once makes each value
    /// quick to read.
    input: Option<&'a str>,
    copies: String,
    /// The lines of the fields that the norm does not have, in order.
    unknown: Vec<(u32, &'a str)>,
}

/// The largest file that the positions of its values can describe, even if every
/// character takes two bytes in the copies.
pub const LARGEST: usize = 1 << 31;

impl Field {
    pub fn emptied(&self) -> bool {
        matches!(self.source, Source::Emptied)
    }

    pub fn line(&self) -> usize {
        self.line.try_into().unwrap_or(usize::MAX)
    }
}

impl Texts<'_> {
    pub fn id(&self, field: &Field) -> &str {
        if let Some(id) = field.id {
            return id.name();
        }
        let place = self.unknown.binary_search_by_key(&field.line, |(line, _)| *line).ok();
        place.and_then(|place| self.unknown.get(place)).map_or("", |(_, id)| id)
    }

    /// The number of the block of a field, which a norm can have without the field.
    pub fn block(&self, field: &Field) -> Option<Id> {
        field.id.map(Id::block).or_else(|| Id::of(block_of(self.id(field))))
    }

    pub fn kind(&self, block: &[Field]) -> Option<Id> {
        self.block(block.first()?)
    }

    pub fn value(&self, field: &Field) -> &str {
        let text = match field.source {
            Source::File => self.input.unwrap_or_default(),
            Source::Copies => &self.copies,
            Source::Emptied => "",
        };
        let range = usize::try_from(field.start).ok().zip(usize::try_from(field.length).ok());
        range.and_then(|(start, length)| text.get(start..start + length)).unwrap_or_default()
    }
}

/// The fields of each block.
pub fn blocks(fields: &[Field]) -> impl Iterator<Item = &[Field]> + Clone {
    fields.chunk_by(|_, next| !next.opens)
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
    /// Lines such as S10.G00.00.001,'value', or the number of the first line that
    /// is not.
    pub fn parse(norm: &Norm, input: &'a [u8]) -> Result<Self, usize> {
        // Reserve the exact size, as growing would waste memory on large files. The
        // shortest field has 17 bytes: do not reserve for a file of empty lines.
        let mut file = Self::new(input, lines(input).count().min(input.len() / 17));
        for (line, start, record) in lines(input) {
            file.add(norm, line, start, record).ok_or(line)?;
        }
        Ok(file)
    }

    /// The lines that are well formed, and how many lines there are.
    pub fn readable(norm: &Norm, input: &'a [u8]) -> (Self, usize) {
        let mut file = Self::new(input, 0);
        let read = lines(input).map(|(line, start, record)| file.add(norm, line, start, record));
        let count = read.count();
        (file, count)
    }

    fn new(input: &'a [u8], count: usize) -> Self {
        let texts = Texts { input: str::from_utf8(input).ok(), ..Texts::default() };
        Self { fields: Vec::with_capacity(count), texts, last: None }
    }

    /// Read a line, or nothing if it is malformed.
    fn add(&mut self, norm: &Norm, line: usize, start: usize, record: &'a [u8]) -> Option<()> {
        let record = record.strip_suffix(b"\r").unwrap_or(record);
        let (raw, value) = record.split_at_checked(record.iter().position(|b| *b == b',')?)?;
        let value = value.strip_prefix(b",")?;
        let (tidy_name, tidy_value) = (raw.trim_ascii_end(), value.trim_ascii_start());
        let name = str::from_utf8(tidy_name).ok().filter(|id| id.len() == 14)?;
        let id = norm.id(name);
        if id.is_none() {
            digits(name)?;
        }
        // Nearly every value is printable ASCII.
        let plain = tidy_value.iter().fold(true, |plain, b| plain & (0x20..0x7f).contains(b));
        let controlled = !plain && tidy_value.iter().any(|b| char::from(*b).is_control());
        let untidy = [
            tidy_name != raw || tidy_value != value,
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
            let emptied = bare.is_empty() && controlled;
            (if emptied { Source::Emptied } else { Source::Copies }, start, bare.len())
        };
        let line = line.try_into().ok()?;
        // A block begins when the block changes or the order of its fields resets. Unknown
        // fields do not end one.
        let follows =
            |id: Id| self.last.is_some_and(|last| last < id && last.block() == id.block());
        let opens = id.is_some_and(|id| !follows(id));
        match id {
            Some(_) => self.last = id,
            None => self.texts.unknown.push((line, name)),
        }
        self.fields.push(Field {
            id,
            start: start.try_into().ok()?,
            length: length.try_into().ok()?,
            line,
            source,
            opens,
            untidy: untidy.into_iter().map(u8::from).sum(),
        });
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::File;
    use crate::{Edition, Norm};

    #[test]
    fn values_are_read_in_place_or_copied() {
        let input = b"S10.G00.00.001,'plain'\r\n\
            S10.G00.00.002 , 'spaced' \n\
            S10.G00.00.003,'caf\xe9'\n\
            S99.G00.00.001,'a\x01b'\n\
            S10.G00.00.004,'\x01'\n\
            S10.G00.00.005,''";
        let (file, lines) = File::readable(Norm::get(Edition::P26V01), input);
        let read = file.fields.iter().map(|field| {
            let (id, value) = (file.texts.id(field), file.texts.value(field));
            (field.line(), id, value, field.untidy, field.emptied())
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
        assert_eq!(File::parse(Norm::get(Edition::P26V01), input).err(), Some(2));
    }

    #[test]
    fn values_read_the_same_in_utf8_and_latin1() {
        let values = |input: &[u8]| {
            let (file, _) = File::readable(Norm::get(Edition::P26V01), input);
            file.fields.iter().map(|field| file.texts.value(field).to_string()).collect::<Vec<_>>()
        };
        // Each byte is a character, even in UTF-8.
        let utf8 = "S10.G00.00.001,'a'\nS10.G00.00.002,'é'\nS10.G00.00.003,'b'\n";
        assert_eq!(values(utf8.as_bytes()), ["a", "Ã©", "b"]);
        let latin1 = b"S10.G00.00.001,'a'\nS10.G00.00.002,'\xe9'\nS10.G00.00.003,'b'\n";
        assert_eq!(values(latin1), ["a", "é", "b"]);
    }
}
