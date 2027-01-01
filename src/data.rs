//! Reads the norms that tools/rules prepares. They are values in a fixed order, separated
//! by zeros. A list starts with its length.
use crate::{
    check::ROOT,
    id::Id,
    norm::{
        Active, Block, Blocks, Edition, FUNCTIONS, Fields, Format, NAMES, NATIVES, Nature, Norm,
        Operand, PATTERNS, Path, Pattern, Profile, Rule, Spec, Table, Test, Usage,
    },
    report::Severity,
};
use std::{
    str::{FromStr, Split},
    sync::OnceLock,
};

const DATA: &str = include_str!(concat!(env!("OUT_DIR"), "/norms.txt"));

/// The norms, read on first use and then kept.
pub(crate) fn norms() -> &'static [Norm; 2] {
    static NORMS: OnceLock<[Norm; 2]> = OnceLock::new();
    NORMS.get_or_init(|| Reader(DATA.split('\0')).norms().expect("the build wrote every value"))
}

struct Reader(Split<'static, char>);

impl Reader {
    fn text(&mut self) -> Option<&'static str> {
        self.0.next()
    }

    fn value<T: FromStr>(&mut self) -> Option<T> {
        self.text()?.parse().ok()
    }

    fn id(&mut self) -> Option<Id> {
        self.value().map(Id)
    }

    fn list<T>(&mut self, mut read: impl FnMut(&mut Self) -> Option<T>) -> Option<&'static [T]> {
        let count = self.value()?;
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            items.push(read(self)?);
        }
        Some(items.leak())
    }

    fn texts(&mut self) -> Option<&'static [&'static str]> {
        self.list(Self::text)
    }

    /// An item of a list, from its position.
    fn of<T>(&mut self, list: &'static [T]) -> Option<&'static T> {
        list.get(self.value::<usize>()?)
    }

    fn norms(&mut self) -> Option<[Norm; 2]> {
        let tables = self.list(|reader| reader.text().map(Table))?;
        let formats = self.list(Self::format)?;
        let specs = self.list(|reader| reader.spec(formats))?;
        let rules = self.list(Self::rule)?;
        let blocks = self.list(|reader| reader.block(specs, rules))?;
        let norms = [self.norm(tables, blocks)?, self.norm(tables, blocks)?];
        self.0.next().is_none().then_some(norms)
    }

    fn format(&mut self) -> Option<Format> {
        Some(Format {
            nature: match self.text()? {
                "Text" => Nature::Text,
                "Numeric" => Nature::Numeric,
                "Date" => Nature::Date,
                "Enumeration" => Nature::Enumeration,
                "ExternalReferential" => Nature::ExternalReferential,
                _ => return None,
            },
            pattern: self.of(&PATTERNS),
            min: self.value()?,
            max: self.value()?,
            values: self.texts()?,
            meanings: self.texts()?,
            tables: self.texts()?,
        })
    }

    fn spec(&mut self, formats: &'static [Format]) -> Option<Spec> {
        let number = self.id()?;
        Some(Spec {
            id: number.name()?,
            number,
            name: self.text()?,
            usage: match self.text()? {
                "Mandatory" => Usage::Mandatory,
                "Conditional" => Usage::Conditional,
                "Optional" => Usage::Optional,
                "Forbidden" => Usage::Forbidden,
                _ => return None,
            },
            format: self.of(formats)?,
        })
    }

    fn path(&mut self) -> Option<Path> {
        Some(Path { up: self.value()?, number: self.id()? })
    }

    fn rule(&mut self) -> Option<Rule> {
        Some(Rule {
            code: self.text()?,
            severity: match self.text()? {
                "Error" => Severity::Error,
                "Warning" => Severity::Warning,
                _ => return None,
            },
            message: self.text()?,
            subject: self.path()?,
            fallback: self.path()?,
            fields: self.texts()?,
            test: match self.text()? {
                "Cel" => {
                    Test::Cel { run: *self.of(&FUNCTIONS)?, operands: self.list(Self::operand)? }
                }
                "Unique" => Test::Unique,
                "Native" => Test::Native(*self.of(&NATIVES)?),
                _ => return None,
            },
        })
    }

    fn operand(&mut self) -> Option<Operand> {
        match self.text()? {
            "Single" => self.path().map(Operand::Single),
            "BesideSubject" => self.id().map(Operand::BesideSubject),
            _ => None,
        }
    }

    fn block(&mut self, specs: &'static [Spec], rules: &'static [Rule]) -> Option<Block> {
        let (number, name) = (self.id()?, self.text()?);
        // An empty value stands for nothing.
        let above = self.value().map(Id);
        Some(Block {
            id: number.name()?,
            number,
            name,
            parent: above.map_or(Some(ROOT), Id::name)?,
            above,
            children: self.list(Self::id)?,
            order: self.value()?,
            min: self.value()?,
            max: self.value(),
            forbidden: self.value()?,
            fields: Fields(self.list(|reader| reader.of(specs))?),
            rules: self.list(|reader| {
                let number = reader.value()?;
                Some(Active { rule: rules.get(number)?, number, if_absent: reader.value()? })
            })?,
        })
    }

    fn blocks(&mut self, blocks: &'static [Block]) -> Option<Blocks> {
        let list = self.list(|reader| reader.of(blocks))?;
        Some(Blocks { list, places: places(list, |block| block.number)? })
    }

    fn norm(&mut self, tables: &'static [Table], blocks: &'static [Block]) -> Option<Norm> {
        let edition = self.text()?;
        let edition = Edition::ALL.into_iter().find(|known| known.name() == edition)?;
        let (release, allowed) = (self.text()?, self.of::<Pattern>(&PATTERNS)?);
        let base = self.blocks(blocks)?;
        let specs: Vec<_> = base.iter().flat_map(|block| block.fields.iter()).collect();
        Some(Norm {
            edition,
            release,
            allowed,
            base,
            specs: places(&specs, |spec| spec.number)?,
            profiles: self.list(|reader| {
                let keys = reader.list(|reader| Some((reader.id()?, reader.texts()?)))?;
                Some(Profile { keys, blocks: reader.blocks(blocks)? })
            })?,
            tables: self.list(|reader| reader.of(tables))?,
        })
    }
}

/// The same items by number.
fn places<T>(items: &[&'static T], number: fn(&T) -> Id) -> Option<&'static [Option<&'static T>]> {
    let mut places = vec![None; NAMES.len()];
    for item in items {
        *places.get_mut(number(item).index())? = Some(*item);
    }
    Some(places.leak())
}
