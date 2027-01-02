//! The block hierarchy of a declaration file.
use crate::{
    input::{self, Field, File, Texts},
    norm::{Id, Norm},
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
    /// By number.
    places: Vec<Places>,
}

/// Where a field is, or where each occurrence of a block starts.
#[derive(Clone, Default)]
struct Places {
    all: Vec<At>,
    /// Where the last search ended. Checks go through the file in order, so the next result
    /// is nearly always there.
    cursor: Cell<usize>,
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

/// The place of the first row from `limit` on, when all those before `from` are below it. The
/// steps get longer, as the place is nearly always close.
fn advance(rows: &[At], from: usize, limit: At) -> usize {
    let below = |at: usize| rows.get(at).is_some_and(|row| *row < limit);
    if !below(from) {
        return from;
    }
    let mut step = 1;
    while below(from + step - 1) {
        step *= 2;
    }
    let (low, high) = (from + step / 2, (from + step).min(rows.len()));
    low + rows.get(low..high).unwrap_or_default().partition_point(|row| *row < limit)
}

impl Places {
    /// The occurrences from `start` and before `end`.
    fn between(&self, start: At, end: At) -> &[At] {
        let (near, far) = (self.cursor.get(), self.cursor.get().saturating_sub(16));
        let passed = |at: usize| at == 0 || self.all.get(at - 1).is_some_and(|row| *row < start);
        let known = if passed(near) {
            near
        } else if passed(far) {
            far
        } else {
            0
        };
        let from = advance(&self.all, known, start);
        self.cursor.set(from);
        self.all.get(from..advance(&self.all, from, end)).unwrap_or_default()
    }
}

impl<'a> Tree<'a> {
    pub fn new(norm: &Norm, file: File<'a>) -> Self {
        let blocks = input::blocks(&file.fields).map(|block| (file.texts.kind(block), block));
        // Count the places first, as lists that grow would waste memory.
        let (mut count, mut counts) = (0, vec![0; Id::COUNT]);
        for (kind, block) in blocks.clone() {
            count += 1;
            for id in block.iter().map(|field| field.id).chain([kind]).flatten() {
                if let Some(count) = counts.get_mut(id.index()) {
                    *count += 1;
                }
            }
        }
        let places = counts
            .into_iter()
            .map(|count| Places { all: Vec::with_capacity(count), ..Places::default() });
        let mut places: Vec<_> = places.collect();
        let mut add = |id: Option<Id>, at| {
            if let Some(places) = id.and_then(|id| places.get_mut(id.index())) {
                places.all.push(at);
            }
        };
        let mut nodes: Vec<Node> = Vec::with_capacity(count);
        let mut homes = Vec::with_capacity(file.fields.len());
        // The nodes of the blocks above, which end with the last block below.
        let mut open: Vec<usize> = Vec::new();
        for (kind, block) in blocks {
            let (start, home) = (At::new(homes.len()), nodes.len());
            add(kind, start);
            for field in block {
                add(field.id, At::new(homes.len()));
                homes.push(At::new(home).0);
            }
            let end = At::new(homes.len());
            let above = kind.and_then(|id| norm.base.get(id)?.parent);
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
        Self { file, nodes, homes, places }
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
    pub fn all(&self, id: Id) -> &[At] {
        self.places.get(id.index()).map_or(&[], |places| &places.all)
    }

    /// The occurrences of a block or field in a block and everything below.
    pub fn within(&self, block: At, id: Id) -> &[At] {
        // Any other field than the first stands for itself.
        let end = self.node(block).map_or(At(block.0.saturating_add(1)), |node| node.end);
        self.places.get(id.index()).map_or(&[], |places| places.between(block, end))
    }

    pub fn first(&self, block: At, id: Id) -> Option<At> {
        self.within(block, id).first().copied()
    }

    /// The value of a field of a block.
    pub fn value(&self, block: At, id: Id) -> Option<&str> {
        self.first(block, id).map(|at| self.text(at))
    }

    /// The nearest block of this kind above another.
    pub fn above(&self, block: At, id: Id) -> Option<At> {
        let mut blocks = successors(Some(block), |block| self.parent(*block));
        blocks.find(|block| self.kind(*block) == Some(id))
    }

    /// The occurrences below the block that is `up` levels above another.
    pub fn find(&self, from: At, up: usize, id: Id) -> &[At] {
        let block = (0..up).try_fold(from, |block, _| self.parent(block));
        block.map_or(&[], |block| self.within(block, id))
    }
}

#[cfg(test)]
mod tests {
    use super::{At, Places};

    #[test]
    fn a_search_finds_the_same_places_from_everywhere() {
        let places = Places { all: (0..40).map(|at| At(at * 3)).collect(), ..Places::default() };
        for (start, end) in (0..125).flat_map(|start| (start..125).map(move |end| (start, end))) {
            let expected: Vec<_> =
                places.all.iter().copied().filter(|at| (start..end).contains(&at.0)).collect();
            for from in 0..=40 {
                places.cursor.set(from);
                assert_eq!(places.between(At(start), At(end)), expected, "{start} {end} {from}");
            }
        }
    }
}
