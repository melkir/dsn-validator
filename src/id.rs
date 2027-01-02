//! Numbers for the fields and blocks, which are faster to compare and to look up than
//! their identifiers.
use crate::norm::{BLOCK_OF, FIELDS, NAMES};

/// The place of a field or block in `NAMES`: every field of both norms in order, then
/// every block.
#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd)]
pub struct Id(pub(crate) u16);

/// The number of a field or block that a norm has. The build fails if none does.
macro_rules! id {
    ($name:expr) => {
        const { $crate::id::known($name).expect("a norm has this identifier") }
    };
}
pub(crate) use id;

impl Id {
    pub(crate) fn of(name: &str) -> Option<Self> {
        let (fields, blocks) = KEYS.split_at_checked(FIELDS)?;
        let (keys, before) = if name.len() == 10 { (blocks, FIELDS) } else { (fields, 0) };
        let at = before + keys.binary_search(&digits(name)).ok()?;
        let id = at.try_into().ok().map(Self)?;
        (id.name() == Some(name)).then_some(id)
    }

    pub(crate) fn index(self) -> usize {
        self.0.into()
    }

    pub(crate) fn name(self) -> Option<&'static str> {
        NAMES.get(self.index()).copied()
    }

    pub(crate) fn is_block(self) -> bool {
        self.index() >= FIELDS
    }

    /// The block of a field, or the block itself.
    pub(crate) fn block(self) -> Option<Self> {
        BLOCK_OF.get(self.index()).copied().map(Self)
    }
}

/// The digits of every name. Comparing them is faster than comparing texts, and every
/// line of a file looks for its field here.
static KEYS: [u32; NAMES.len()] = {
    let mut keys = [0; NAMES.len()];
    let (mut left, mut names): (&mut [u32], &[&str]) = (&mut keys, &NAMES);
    while let ([key, others @ ..], [name, rest @ ..]) = (left, names) {
        *key = digits(name);
        (left, names) = (others, rest);
    }
    keys
};

/// 210030001 for S21.G00.30.001.
const fn digits(name: &str) -> u32 {
    let (mut bytes, mut number) = (name.as_bytes(), 0u32);
    while let [byte, rest @ ..] = bytes {
        if byte.is_ascii_digit() {
            number = number.wrapping_mul(10).wrapping_add((*byte - b'0') as u32);
        }
        bytes = rest;
    }
    number
}

/// What `id!` calls. It reads the names one by one, as nothing else can run in a build.
pub(crate) const fn known(name: &str) -> Option<Id> {
    let mut names: &[&str] = &NAMES;
    let mut number = 0;
    while let [first, rest @ ..] = names {
        if same(first.as_bytes(), name.as_bytes()) {
            return Some(Id(number));
        }
        (names, number) = (rest, number + 1);
    }
    None
}

const fn same(mut left: &[u8], mut right: &[u8]) -> bool {
    while let ([a, rest @ ..], [b, others @ ..]) = (left, right) {
        if *a != *b {
            return false;
        }
        (left, right) = (rest, others);
    }
    left.is_empty() && right.is_empty()
}

/// What names a field or block: its number, or its identifier to look up.
pub(crate) trait Key: Copy {
    fn id(self) -> Option<Id>;
}

impl Key for Id {
    fn id(self) -> Option<Id> {
        Some(self)
    }
}

impl Key for Option<Id> {
    fn id(self) -> Option<Id> {
        self
    }
}

impl Key for &str {
    fn id(self) -> Option<Id> {
        Id::of(self)
    }
}

#[cfg(test)]
mod tests {
    use super::{Id, NAMES};
    use crate::norm::block_of;

    #[test]
    fn every_name_has_its_place() {
        for (at, name) in NAMES.iter().enumerate() {
            let id = Id::of(name).unwrap();
            assert_eq!(id.index(), at, "{name}");
            assert_eq!(id.is_block(), name.len() == 10, "{name}");
            assert_eq!(id.block(), Id::of(block_of(name)), "{name}");
        }
        assert_eq!(id!("S21.G00.30.001"), Id::of("S21.G00.30.001").unwrap());
        for name in ["", "S21.G00.30.999", "S99.G00.00", "S21.G00.30.0011"] {
            assert_eq!(Id::of(name), None, "{name}");
        }
    }
}
