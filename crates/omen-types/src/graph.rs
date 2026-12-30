//! Dependency graph of one root, with a grade on every node.
//!
//! Nodes are interned by kind, site, inputs and grade. The language is pure and
//! draws are keyed, so two evaluations that agree on all of these are one node.

use crate::sources::Owner;
use omen_diag::Span;
use omen_hir::hir::{ModuleId, SymbolId};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NodeKind {
    Data,
    /// A ledger entry, by index.
    Source(u32),
    Fit,
    Sample,
    Believe,
    Scenario,
    Operation,
    /// The procedure behind an act and its linked reads.
    Policy,
    Shadow,
    Decision,
    Observation,
    /// An authorized disclosure of hidden state.
    Measure,
    Oracle,
    /// State and item entering one step of a fold.
    Step,
    Fold,
    Reducer,
    Report,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EdgeKind {
    Value,
    Control,
    Noise,
    Evidence,
    Intervention,
    Information,
    Linkage,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Input {
    pub from: NodeId,
    pub port: &'static str,
    pub kind: EdgeKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Node {
    pub kind: NodeKind,
    /// Stable site or declaration ID.
    pub site: String,
    /// Readable name: a declaration, binding or operation.
    pub symbol: String,
    pub module: ModuleId,
    pub span: Span,
    pub owner: Option<Owner>,
    /// Canonical type text.
    pub unit: String,
    /// `physical time; public time`, or one date when they agree.
    pub epoch: String,
    /// Indexes into the ledger.
    pub sources: BTreeSet<u32>,
    pub effects: Vec<String>,
    pub policy: Option<SymbolId>,
    pub inputs: BTreeSet<Input>,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    index: HashMap<Node, NodeId>,
    /// The final node, once the root is evaluated.
    pub root: Option<NodeId>,
}

impl Graph {
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    pub(crate) fn intern(&mut self, node: Node) -> NodeId {
        if let Some(id) = self.index.get(&node) {
            return *id;
        }
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(node.clone());
        self.index.insert(node, id);
        id
    }

    /// Keeps only what the root depends on. Loop analysis leaves drafts behind.
    pub(crate) fn prune(&mut self) {
        let Some(root) = self.root else { return };
        let kept = self.ancestors([root]);
        let place = |id: NodeId| NodeId(kept.range(..id).count() as u32);
        let nodes = kept.iter().map(|id| {
            let mut node = self.node(*id).clone();
            node.inputs =
                node.inputs.into_iter().map(|i| Input { from: place(i.from), ..i }).collect();
            node
        });
        let nodes: Vec<Node> = nodes.collect();
        self.nodes = nodes;
        self.index = self.nodes.iter().cloned().zip((0..).map(NodeId)).collect();
        self.root = Some(place(root));
    }

    /// Every node that can influence `from`, including itself. Inputs always
    /// have smaller indexes, so one backward sweep suffices.
    pub fn ancestors(&self, from: impl IntoIterator<Item = NodeId>) -> BTreeSet<NodeId> {
        let mut found: BTreeSet<NodeId> = from.into_iter().collect();
        let mut next = found.last().copied();
        while let Some(id) = next {
            found.extend(self.node(id).inputs.iter().map(|i| i.from));
            next = found.range(..id).next_back().copied();
        }
        found
    }
}
