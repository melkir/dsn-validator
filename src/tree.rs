//! The block hierarchy of a declaration file.
use crate::{
    id::{Id, Key},
    input::{self, Field, File, Texts},
    norm::{Blocks, NAMES},
};
use std::{cell::Cell, iter::successors};

/// The position of a field in the file. That of its first field identifies a block.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct At(pub u32);

/// Fields in file order, and their blocks.
pub struct Tree<'a> {
    file: File<'a>,
    nodes: Vec<Node>,
    /// The node of the block of each field.
    homes: Vec<u32>,
    /// The first position of every block, and the position of every field, grouped by number.
    positions: Vec<At>,
    /// Where the group of each number starts, then where the last one ends.
    groups: Vec<usize>,
    /// Where the last search of each kind ended. Checks go through the file in order, so
    /// the next result is nearly always there.
    cursors: Vec<Cell<usize>>,
}

/// A block. Those below follow it, so that they need no list.
struct Node {
    kind: Option<Id>,
    parent: Option<At>,
    start: At,
    /// Before the blocks below, and after them.
    stop: At,
    end: At,
}

impl At {
    /// A file is too small for its positions to exceed 32 bits.
    fn new(at: usize) -> Self {
        Self(at.try_into().unwrap_or(u32::MAX))
    }

    fn index(self) -> usize {
        self.0.try_into().unwrap_or(usize::MAX)
    }
}

/// The place of the first row from `limit` on, looking around the place `from` first.
fn search(rows: &[At], from: usize, limit: At) -> usize {
    let below = |at: usize| rows.get(at).is_some_and(|row| *row < limit);
    let (mut low, mut high, mut step) = (from, from, 1);
    if below(from) {
        while below(high) {
            low = high + 1;
            high += step;
            step *= 2;
        }
    } else {
        while low > 0 && !below(low - 1) {
            high = low - 1;
            low = low.saturating_sub(step);
            step *= 2;
        }
    }
    let high = high.min(rows.len());
    let window = rows.get(low..high).unwrap_or_default();
    low + window.partition_point(|row| *row < limit)
}

impl<'a> Tree<'a> {
    pub fn new(blocks: Blocks, file: File<'a>) -> Self {
        // Count the positions of each number first, to put them all in one list.
        let mut groups = vec![0; NAMES.len() + 1];
        let mut count = |id: Option<Id>| {
            if let Some(count) = id.and_then(|id| groups.get_mut(id.index() + 1)) {
                *count += 1;
            }
        };
        let mut kinds = Vec::new();
        for block in input::blocks(&file.fields) {
            let kind = block.first().and_then(|field| file.texts.block(field));
            kinds.push(kind);
            count(kind);
            for field in block {
                count(field.number);
            }
        }
        let mut total = 0;
        for group in &mut groups {
            total += *group;
            *group = total;
        }
        let mut next = groups.clone();
        let mut positions = vec![At(0); total];
        let mut add = |id: Option<Id>, at| {
            let Some(next) = id.and_then(|id| next.get_mut(id.index())) else { return };
            if let Some(position) = positions.get_mut(*next) {
                *position = at;
            }
            *next += 1;
        };
        let mut nodes: Vec<Node> = Vec::with_capacity(kinds.len());
        let mut homes = Vec::with_capacity(file.fields.len());
        // The nodes of the blocks above, which end with the last block below.
        let mut open: Vec<usize> = Vec::new();
        for (block, kind) in input::blocks(&file.fields).zip(kinds) {
            let (start, home) = (At::new(homes.len()), nodes.len());
            add(kind, start);
            for field in block {
                add(field.number, At::new(homes.len()));
                homes.push(At::new(home).0);
            }
            let end = At::new(homes.len());
            let above = kind.and_then(|id| blocks.get(id)).and_then(|block| block.parent);
            let kind_of = |node: &usize| nodes.get(*node).and_then(|node| node.kind);
            let place = open.iter().rposition(|node| above.is_some() && kind_of(node) == above);
            open.truncate(place.map_or(0, |place| place + 1));
            for above in &open {
                if let Some(node) = nodes.get_mut(*above) {
                    node.end = end;
                }
            }
            let parent = open.last().and_then(|above| nodes.get(*above)).map(|node| node.start);
            nodes.push(Node { kind, parent, start, stop: end, end });
            open.push(home);
        }
        let cursors = vec![Cell::new(0); NAMES.len()];
        Self { file, nodes, homes, positions, groups, cursors }
    }

    fn field(&self, at: At) -> Option<&Field> {
        self.file.fields.get(at.index())
    }

    /// The block that holds a field.
    fn home(&self, at: At) -> Option<&Node> {
        self.nodes.get(At(*self.homes.get(at.index())?).index())
    }

    /// The block that starts at a field.
    fn node(&self, at: At) -> Option<&Node> {
        self.home(at).filter(|node| node.start == at)
    }

    pub fn id(&self, at: At) -> &str {
        self.field(at).map_or("", |field| self.file.texts.id(field))
    }

    /// The number of the block of a field.
    pub fn kind(&self, at: At) -> Option<Id> {
        self.home(at)?.kind
    }

    pub fn text(&self, at: At) -> &str {
        self.field(at).map_or("", |field| self.file.texts.value(field))
    }

    pub fn line(&self, at: At) -> usize {
        self.field(at).map_or(0, Field::line)
    }

    pub fn parent(&self, block: At) -> Option<At> {
        self.node(block)?.parent
    }

    /// The blocks right below another.
    pub fn children(&self, block: At) -> impl Iterator<Item = At> {
        let (first, end) = self.node(block).map_or((block, block), |node| (node.stop, node.end));
        let below = move |at: &At| *at < end;
        let next = move |at: &At| self.node(*at).map(|node| node.end).filter(below);
        successors(Some(first).filter(below), next)
    }

    /// The block that holds a field.
    pub fn start(&self, at: At) -> At {
        self.home(at).map_or(at, |node| node.start)
    }

    /// The fields of a block, without those of the blocks below.
    pub fn block(&self, start: At) -> &[Field] {
        let stop = self.node(start).map_or(start, |node| node.stop);
        self.file.fields.get(start.index()..stop.index()).unwrap_or_default()
    }

    /// The identifiers of these fields.
    pub fn ids(&self, block: At) -> impl Iterator<Item = &str> {
        self.block(block).iter().map(|field| self.file.texts.id(field))
    }

    pub fn texts(&self) -> &Texts<'a> {
        &self.file.texts
    }

    /// Every block, in file order.
    pub fn blocks(&self) -> impl Iterator<Item = At> {
        self.nodes.iter().map(|node| node.start)
    }

    /// The occurrences of a block or field in the whole file.
    pub fn all(&self, id: impl Key) -> &[At] {
        let group = id.id().and_then(|id| self.groups.get(id.index()..)?.first_chunk());
        let positions = group.and_then(|[start, end]| self.positions.get(*start..*end));
        positions.unwrap_or_default()
    }

    /// The occurrences of a block or field in a block and everything below.
    pub fn within(&self, block: At, id: impl Key) -> &[At] {
        let id = id.id();
        // Any other field than the first stands for itself.
        let end = self.node(block).map_or(At(block.0.saturating_add(1)), |node| node.end);
        let all = self.all(id);
        let Some(cursor) = id.and_then(|id| self.cursors.get(id.index())) else { return &[] };
        let from = search(all, cursor.get(), block);
        cursor.set(from);
        all.get(from..search(all, from, end)).unwrap_or_default()
    }

    pub fn first(&self, block: At, id: impl Key) -> Option<At> {
        self.within(block, id).first().copied()
    }

    /// The value of a field of a block.
    pub fn value(&self, block: At, id: impl Key) -> Option<&str> {
        self.first(block, id).map(|at| self.text(at))
    }

    /// The nearest block of this kind above another.
    pub fn above(&self, block: At, id: impl Key) -> Option<At> {
        let id = id.id();
        let mut blocks = successors(Some(block), |block| self.parent(*block));
        blocks.find(|block| self.kind(*block) == id)
    }

    /// The occurrences below the block that is `up` levels above another.
    pub fn find(&self, from: At, up: usize, id: impl Key) -> &[At] {
        let block = (0..up).try_fold(from, |block, _| self.parent(block));
        block.map_or(&[], |block| self.within(block, id))
    }
}

#[cfg(test)]
mod tests {
    use super::{At, search};

    #[test]
    fn a_search_finds_the_same_place_from_everywhere() {
        let rows: Vec<_> = (0..40).map(|at| At(at * 3)).collect();
        for count in [0, 1, 2, 7, 40] {
            let rows = &rows[..count];
            for limit in (0..125).map(At) {
                let expected = rows.partition_point(|row| *row < limit);
                for from in 0..=count {
                    assert_eq!(search(rows, from, limit), expected, "{count} {limit:?} {from}");
                }
            }
        }
    }
}
