//! The blocks of a file, to browse it.
use crate::{
    input,
    norm::{Norm, block_of},
    tree::{At, Tree},
};
use std::ops::RangeInclusive;

/// An occurrence of a block. Its lines leave out those of the blocks below.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// Such as S21.G00.30, or nothing if the file starts with unknown fields.
    pub block: &'static str,
    pub name: &'static str,
    pub lines: RangeInclusive<usize>,
    /// The position of the section above.
    pub parent: Option<usize>,
}

/// A line of a declaration, without the quotes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub field: String,
    pub value: String,
}

impl Line {
    /// Read one line in Latin-1, if it is well formed.
    pub fn read(record: &[u8]) -> Option<Self> {
        let file = input::parse(record).ok()?;
        let field = file.fields.first()?;
        Some(Self { field: file.texts.id(field).into(), value: file.texts.value(field).into() })
    }
}

impl Norm {
    /// Every block, in file order, even those that a check ignores. A malformed line is with
    /// the block above it, or with the first one.
    pub fn outline(&self, input: &[u8]) -> Vec<Section> {
        let (mut file, count) = input::readable(input);
        self.open(&mut file);
        let tree = Tree::new(self.base, file);
        let starts: Vec<_> = tree.blocks().collect();
        let nexts = starts.iter().skip(1).map(|next| tree.line(*next) - 1).chain([count]);
        let section = |(at, (start, last)): (usize, (&At, usize))| {
            let block = self.base.get(block_of(tree.id(*start)));
            let first = if at == 0 { 1 } else { tree.line(*start) };
            Section {
                block: block.map_or("", |block| block.id),
                name: block.map_or("", |block| block.name),
                lines: first..=last,
                parent: tree.parent(*start).and_then(|above| starts.binary_search(&above).ok()),
            }
        };
        starts.iter().zip(nexts).enumerate().map(section).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::Line;
    use crate::{Edition, Norm};

    #[test]
    fn sections_cover_every_line_once() {
        let input = include_bytes!("../tests/sample.dsn");
        let sections = Norm::get(Edition::P26V01).outline(input);
        let lines: Vec<_> = sections.iter().flat_map(|section| section.lines.clone()).collect();
        let count = input.split(|byte| *byte == b'\n').count() - 1;
        assert_eq!(lines, (1..=count).collect::<Vec<_>>());
        let employee = sections.iter().find(|section| section.block == "S21.G00.30").unwrap();
        assert_eq!(sections[employee.parent.unwrap()].block, "S21.G00.11");
    }

    #[test]
    fn malformed_lines_stay_with_the_block_above() {
        let norm = Norm::get(Edition::P26V01);
        let lines = ["", "S10.G00.00.006,'P26V01'", "S10.G00.00.007", "S20.G00.05.001,'01'", ""];
        let sections = norm.outline(lines.join("\n").as_bytes());
        let found: Vec<_> = sections
            .iter()
            .chain(&norm.outline(b"hello"))
            .map(|s| (s.block, s.lines.clone()))
            .collect();
        assert_eq!(found, [("S10.G00.00", 1..=3), ("S20.G00.05", 4..=4)]);
    }

    #[test]
    fn a_line_is_read_in_latin_1() {
        let line = Line::read(b"S21.G00.30.002,'LEF\xc8VRE'\r").unwrap();
        assert_eq!((&*line.field, &*line.value), ("S21.G00.30.002", "LEFÈVRE"));
        assert_eq!(Line::read(b"S21.G00.30.002"), None);
    }
}
