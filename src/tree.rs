//! The block hierarchy of a declaration file.
use crate::{
    input::{self, Field},
    norm::{Blocks, block_of},
};
use std::collections::HashMap;

/// Fields in file order. The position of its first field identifies a block.
pub struct Tree<'a> {
    pub fields: Vec<Field<'a>>,
    nodes: Vec<Node>,
    /// The first position of every block, and the position of every field.
    positions: HashMap<&'a str, Vec<usize>>,
}

#[derive(Clone, Default)]
struct Node {
    end: usize,
    /// The parent, first field and children of a block.
    parent: Option<usize>,
    start: usize,
    children: Vec<usize>,
}

impl<'a> Tree<'a> {
    pub fn new(blocks: Blocks, fields: Vec<Field<'a>>) -> Self {
        let mut nodes: Vec<Node> = Vec::with_capacity(fields.len());
        let mut positions: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut open: Vec<(&str, usize)> = Vec::new();
        for block in input::blocks(&fields) {
            let start = nodes.len();
            for (offset, field) in block.iter().enumerate() {
                let end = start + offset + 1;
                positions.entry(field.id).or_default().push(end - 1);
                nodes.push(Node { end, start, ..Node::default() });
            }
            let id = block.first().map_or("", |field| block_of(field.id));
            positions.entry(id).or_default().push(start);
            let parent = blocks.get(id).map_or("", |block| block.parent);
            open.truncate(open.iter().rposition(|(id, _)| *id == parent).map_or(0, |i| i + 1));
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
                (node.end, node.parent) = (start + block.len(), parent);
            }
            open.push((id, start));
        }
        Self { fields, nodes, positions }
    }

    pub fn id(&self, at: usize) -> &'a str {
        self.fields.get(at).map_or("", |field| field.id)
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
        let fields = self.fields.get(start..).unwrap_or_default();
        input::blocks(fields).next().unwrap_or_default()
    }

    /// Every block, in file order.
    pub fn blocks(&self) -> impl Iterator<Item = usize> {
        let starts = self.nodes.iter().enumerate();
        starts.filter(|(at, node)| *at == node.start).map(|(at, _)| at)
    }

    /// The occurrences of a block or field in the whole file.
    pub fn all(&self, id: &str) -> &[usize] {
        self.positions.get(id).map_or(&[], Vec::as_slice)
    }

    /// The occurrences of a block or field in a block and everything below.
    pub fn within(&self, block: usize, id: &str) -> &[usize] {
        let end = self.nodes.get(block).map_or(block, |node| node.end);
        let all = self.all(id);
        let from = all.partition_point(|at| *at < block);
        let to = all.partition_point(|at| *at < end);
        all.get(from..to).unwrap_or_default()
    }

    pub fn first(&self, block: usize, id: &str) -> Option<usize> {
        self.within(block, id).first().copied()
    }

    /// The value of a field of a block.
    pub fn value(&self, block: usize, id: &str) -> Option<&str> {
        self.first(block, id).map(|at| self.text(at))
    }

    /// The nearest block of this kind above another.
    pub fn above(&self, block: usize, id: &str) -> Option<usize> {
        let mut blocks = std::iter::successors(Some(block), |block| self.parent(*block));
        blocks.find(|block| block_of(self.id(*block)) == id)
    }

    /// The occurrences below the block that is `up` levels above another.
    pub fn find(&self, from: usize, up: usize, id: &str) -> &[usize] {
        let block = (0..up).try_fold(from, |block, _| self.parent(block));
        block.map_or(&[], |block| self.within(block, id))
    }
}
