//! The block hierarchy of a declaration file.
use crate::{
    id::{Id, Key},
    input::{self, Field},
    norm::{Blocks, NAMES},
};
use std::cell::Cell;

/// Fields in file order. The position of its first field identifies a block.
pub struct Tree<'a> {
    pub fields: Vec<Field<'a>>,
    nodes: Vec<Node>,
    /// The first position of every block, and the position of every field, by number.
    positions: Vec<Vec<usize>>,
    /// Where the last search of each kind ended. Checks go through the file in order, so
    /// the next result is nearly always there.
    cursors: Vec<Cell<usize>>,
}

#[derive(Clone, Default)]
struct Node {
    /// After the blocks below, and before them.
    end: usize,
    stop: usize,
    /// The parent, first field and children of a block.
    parent: Option<usize>,
    start: usize,
    children: Vec<usize>,
}

/// The place of the first row from `limit` on, looking around the place `from` first.
fn search(rows: &[usize], from: usize, limit: usize) -> usize {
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
    pub fn new(blocks: Blocks, fields: Vec<Field<'a>>) -> Self {
        let mut nodes: Vec<Node> = Vec::with_capacity(fields.len());
        let mut positions = vec![Vec::new(); NAMES.len()];
        let mut add = |id: Option<Id>, at| {
            if let Some(list) = id.and_then(|id| positions.get_mut(id.index())) {
                list.push(at);
            }
        };
        let mut open: Vec<(Option<Id>, usize)> = Vec::new();
        for block in input::blocks(&fields) {
            let start = nodes.len();
            for (offset, field) in block.iter().enumerate() {
                let end = start + offset + 1;
                add(field.number, end - 1);
                nodes.push(Node { end, stop: end, start, ..Node::default() });
            }
            let id = block.first().and_then(|field| field.block);
            add(id, start);
            let parent = id.and_then(|id| blocks.get(id)).and_then(|block| block.above);
            let place = open.iter().rposition(|(id, _)| parent.is_some() && *id == parent);
            open.truncate(place.map_or(0, |i| i + 1));
            for (_, above) in &open {
                if let Some(node) = nodes.get_mut(*above) {
                    node.end = start + block.len();
                }
            }
            let parent = open.last().map(|(_, parent)| *parent);
            if let Some(node) = parent.and_then(|parent| nodes.get_mut(parent)) {
                node.children.push(start);
            }
            if let Some(node) = nodes.get_mut(start) {
                node.end = start + block.len();
                (node.stop, node.parent) = (node.end, parent);
            }
            open.push((id, start));
        }
        Self { fields, nodes, positions, cursors: vec![Cell::new(0); NAMES.len()] }
    }

    pub fn id(&self, at: usize) -> &'a str {
        self.fields.get(at).map_or("", |field| field.id)
    }

    /// The number of the block of a field.
    pub fn kind(&self, at: usize) -> Option<Id> {
        self.fields.get(at)?.block
    }

    pub fn text(&self, at: usize) -> &str {
        self.fields.get(at).map_or("", |field| &field.value)
    }

    pub fn line(&self, at: usize) -> usize {
        self.fields.get(at).map_or(0, |field| field.line)
    }

    pub fn parent(&self, block: usize) -> Option<usize> {
        self.nodes.get(block)?.parent
    }

    pub fn children(&self, block: usize) -> &[usize] {
        self.nodes.get(block).map_or(&[], |node| &node.children)
    }

    /// The block that holds a field.
    pub fn start(&self, at: usize) -> usize {
        self.nodes.get(at).map_or(at, |node| node.start)
    }

    /// The fields of a block, without those of the blocks below.
    pub fn block(&self, start: usize) -> &[Field<'a>] {
        let stop = self.nodes.get(start).map_or(start, |node| node.stop);
        self.fields.get(start..stop).unwrap_or_default()
    }

    /// Every block, in file order.
    pub fn blocks(&self) -> impl Iterator<Item = usize> {
        let starts = self.nodes.iter().enumerate();
        starts.filter(|(at, node)| *at == node.start).map(|(at, _)| at)
    }

    /// The occurrences of a block or field in the whole file.
    pub fn all(&self, id: impl Key) -> &[usize] {
        let list = id.id().and_then(|id| self.positions.get(id.index()));
        list.map_or(&[], Vec::as_slice)
    }

    /// The occurrences of a block or field in a block and everything below.
    pub fn within(&self, block: usize, id: impl Key) -> &[usize] {
        let id = id.id();
        let end = self.nodes.get(block).map_or(block, |node| node.end);
        let all = self.all(id);
        let Some(cursor) = id.and_then(|id| self.cursors.get(id.index())) else { return &[] };
        let from = search(all, cursor.get(), block);
        cursor.set(from);
        all.get(from..search(all, from, end)).unwrap_or_default()
    }

    pub fn first(&self, block: usize, id: impl Key) -> Option<usize> {
        self.within(block, id).first().copied()
    }

    /// The value of a field of a block.
    pub fn value(&self, block: usize, id: impl Key) -> Option<&str> {
        self.first(block, id).map(|at| self.text(at))
    }

    /// The nearest block of this kind above another.
    pub fn above(&self, block: usize, id: impl Key) -> Option<usize> {
        let id = id.id();
        let mut blocks = std::iter::successors(Some(block), |block| self.parent(*block));
        blocks.find(|block| self.kind(*block) == id)
    }

    /// The occurrences below the block that is `up` levels above another.
    pub fn find(&self, from: usize, up: usize, id: impl Key) -> &[usize] {
        let block = (0..up).try_fold(from, |block, _| self.parent(block));
        block.map_or(&[], |block| self.within(block, id))
    }
}

#[cfg(test)]
mod tests {
    use super::search;

    #[test]
    fn a_search_finds_the_same_place_from_everywhere() {
        let rows: Vec<_> = (0..40).map(|at| at * 3).collect();
        for count in [0, 1, 2, 7, 40] {
            let rows = &rows[..count];
            for limit in 0..125 {
                let expected = rows.partition_point(|row| *row < limit);
                for from in 0..=count {
                    assert_eq!(search(rows, from, limit), expected, "{count} {limit} {from}");
                }
            }
        }
    }
}
