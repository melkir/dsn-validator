//! Links the norms that tools/rules stores: places become references, and the rules
//! find their functions.
use crate::{
    check::ROOT,
    id::Id,
    norm::{
        Active, Block, Blocks, Edition, FUNCTIONS, Fields, Format, NAMES, NATIVES, Norm, Operand,
        PATTERNS, Path, Profile, Rule, Spec, Table, Test,
    },
};
use dsn_norms as stored;
use std::sync::OnceLock;

const DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/norms.bin"));

/// The norms, read on first use and then kept.
pub(crate) fn norms() -> &'static [Norm; 2] {
    static NORMS: OnceLock<[Norm; 2]> = OnceLock::new();
    NORMS.get_or_init(|| read().expect("the build wrote every value"))
}

fn read() -> Option<[Norm; 2]> {
    let stored::Norms { tables, formats, specs, rules, blocks, editions } =
        stored::Norms::read(DATA).ok()?;
    let tables = list(tables, |values| Some(Table(values)))?;
    let formats = list(formats, format)?;
    let specs = list(specs, |spec| {
        let number = Id(spec.number);
        let format = formats.get(spec.format)?;
        Some(Spec { id: number.name()?, number, name: spec.name, usage: spec.usage, format })
    })?;
    let rules = list(rules, rule)?;
    let blocks = list(blocks, |found| block(found, specs, rules))?;
    let [first, last] = editions.map(|edition| norm(edition, tables, blocks));
    Some([first?, last?])
}

/// Kept until the program ends, like the norms.
fn list<T, U>(items: Vec<T>, link: impl FnMut(T) -> Option<U>) -> Option<&'static [U]> {
    Some(items.into_iter().map(link).collect::<Option<Vec<_>>>()?.leak())
}

/// The items at these places of a list.
fn pick<T>(places: Vec<usize>, items: &'static [T]) -> Option<&'static [&'static T]> {
    list(places, |place| items.get(place))
}

fn format(format: stored::Format<'static>) -> Option<Format> {
    let pattern = match format.pattern {
        Some(place) => Some(PATTERNS.get(place)?),
        None => None,
    };
    Some(Format {
        nature: format.nature,
        pattern,
        min: format.min,
        max: format.max,
        values: format.values.leak(),
        meanings: format.meanings.leak(),
        tables: format.tables.leak(),
    })
}

fn path(path: stored::Path) -> Path {
    Path { up: path.up, number: Id(path.number) }
}

fn rule(rule: stored::Rule<'static>) -> Option<Rule> {
    let operand = |operand| {
        Some(match operand {
            stored::Operand::Single(at) => Operand::Single(path(at)),
            stored::Operand::BesideSubject(number) => Operand::BesideSubject(Id(number)),
        })
    };
    Some(Rule {
        code: rule.code,
        severity: rule.severity,
        message: rule.message,
        subject: path(rule.subject),
        fallback: path(rule.fallback),
        fields: rule.fields.leak(),
        test: match rule.test {
            stored::Test::Compiled { function, operands } => Test::Compiled {
                run: *FUNCTIONS.get(function)?,
                operands: list(operands, operand)?,
            },
            stored::Test::Unique => Test::Unique,
            stored::Test::Native(function) => Test::Native(*NATIVES.get(function)?),
        },
    })
}

fn block(
    block: stored::Block<'static>,
    specs: &'static [Spec],
    rules: &'static [Rule],
) -> Option<Block> {
    let (number, above) = (Id(block.number), block.parent.map(Id));
    Some(Block {
        id: number.name()?,
        number,
        name: block.name,
        parent: above.map_or(Some(ROOT), Id::name)?,
        above,
        children: list(block.children, |number| Some(Id(number)))?,
        order: block.order,
        min: block.min,
        max: block.max,
        forbidden: block.forbidden,
        fields: Fields(pick(block.fields, specs)?),
        rules: list(block.rules, |stored::Active { rule: number, if_absent }| {
            Some(Active { rule: rules.get(number)?, number, if_absent })
        })?,
    })
}

fn norm(
    norm: stored::Edition<'static>,
    tables: &'static [Table],
    blocks: &'static [Block],
) -> Option<Norm> {
    let edition = Edition::ALL.into_iter().find(|known| known.name() == norm.name)?;
    let linked = |places| {
        let list = pick(places, blocks)?;
        Some(Blocks { list, places: places_of(list, |block| block.number)? })
    };
    let base = linked(norm.base)?;
    let specs: Vec<_> = base.iter().flat_map(|block| block.fields.iter()).collect();
    Some(Norm {
        edition,
        release: norm.release,
        allowed: PATTERNS.get(norm.allowed)?,
        base,
        specs: places_of(&specs, |spec| spec.number)?,
        profiles: list(norm.profiles, |profile| {
            let keys = list(profile.keys, |(id, values)| Some((Id(id), &*values.leak())))?;
            Some(Profile { keys, blocks: linked(profile.blocks)? })
        })?,
        tables: pick(norm.tables, tables)?,
    })
}

/// The same items by number.
fn places_of<T>(
    items: &[&'static T],
    number: fn(&T) -> Id,
) -> Option<&'static [Option<&'static T>]> {
    let mut places = vec![None; NAMES.len()];
    for item in items {
        *places.get_mut(number(item).index())? = Some(*item);
    }
    Some(places.leak())
}
