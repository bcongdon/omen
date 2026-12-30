//! Static dependency graphs in the `XRay.schema.json` shape.

use crate::lower::Location;
use crate::module::Module;
use omen_types::{EdgeKind, Graph, NodeId, NodeKind, Owner, Typed};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct XRay {
    pub abi: String,
    pub engine: String,
    pub model_digest: String,
    pub data_digest: Option<String>,
    pub as_of: Option<String>,
    pub seed: Option<String>,
    pub worlds: u64,
    pub roots: Vec<String>,
    /// Dependencies first.
    pub nodes: Vec<XNode>,
    pub edges: Vec<XEdge>,
    pub flips: Vec<Flip>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct XNode {
    pub id: String,
    pub kind: String,
    pub symbol: String,
    /// `file:start..end`, in bytes.
    pub site: String,
    pub unit: String,
    pub epoch: String,
    /// Ledger IDs. Each is also the ID of a source node.
    pub provenance: Vec<String>,
    pub effects: Vec<String>,
    pub policy_id: Option<String>,
    pub summary: Option<Summary>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub count: u64,
    pub mean: Option<f64>,
    pub variance: Option<f64>,
    pub pending: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct XEdge {
    pub from: String,
    pub to: String,
    pub port: String,
    pub kind: String,
    pub causal: bool,
    pub variance: Option<f64>,
    pub leverage: Option<f64>,
    pub method: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flip {
    pub node: String,
    pub source: String,
    pub stratum: Vec<String>,
    pub a: String,
    pub b: String,
    pub lo: f64,
    pub hi: f64,
    pub unit: String,
}

fn node_kind(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Data => "data",
        NodeKind::Source(_) => "source",
        NodeKind::Fit => "fit",
        NodeKind::Sample => "sample",
        NodeKind::Believe => "believe",
        NodeKind::Scenario => "scenario",
        NodeKind::Operation | NodeKind::Step => "operation",
        NodeKind::Policy => "policy",
        NodeKind::Shadow => "shadow",
        NodeKind::Decision => "decision",
        NodeKind::Observation => "observation",
        NodeKind::Measure => "measure",
        NodeKind::Oracle => "oracle",
        NodeKind::Fold => "fold",
        NodeKind::Reducer => "reducer",
        NodeKind::Report => "report",
    }
}

fn edge_kind(kind: EdgeKind) -> &'static str {
    match kind {
        EdgeKind::Value => "value",
        EdgeKind::Control => "control",
        EdgeKind::Noise => "noise",
        EdgeKind::Evidence => "evidence",
        EdgeKind::Intervention => "intervention",
        EdgeKind::Information => "information",
        EdgeKind::Linkage => "linkage",
    }
}

/// Mechanisms the model declares. What an agent sees, what a fit learned from
/// and what a predictor mirrors are dependencies but not causes.
fn causal(kind: EdgeKind) -> bool {
    matches!(kind, EdgeKind::Value | EdgeKind::Control | EdgeKind::Noise | EdgeKind::Intervention)
}

/// Checks that a graph kept every promise the module makes about it.
pub(crate) fn verify(
    typed: &Typed,
    graph: &Graph,
    module: &Module,
    root: usize,
) -> Result<(), String> {
    let Some(end) = graph.root else { return Err("the graph has no root".into()) };
    if graph.ancestors([end]).len() != graph.nodes.len() {
        return Err("the graph has nodes its root does not use".into());
    }
    let sites: BTreeSet<&str> = module.sites.iter().map(String::as_str).collect();
    for (index, node) in graph.nodes.iter().enumerate() {
        let name = &node.symbol;
        let inputs: Vec<_> = node.inputs.iter().map(|i| (i, graph.node(i.from))).collect();
        for (input, from) in &inputs {
            if input.from.0 as usize >= index {
                return Err(format!("`{name}` depends on a later node"));
            }
            if !from.sources.is_subset(&node.sources) {
                return Err(format!("`{name}` lost a source of `{}`", from.symbol));
            }
        }
        let has = |kind: NodeKind, edge: EdgeKind| {
            inputs.iter().any(|(i, n)| {
                n.kind == kind && i.kind == edge && (n.policy.is_none() || n.policy == node.policy)
            })
        };
        let fine = match node.kind {
            NodeKind::Decision => has(NodeKind::Policy, EdgeKind::Intervention),
            NodeKind::Shadow => has(NodeKind::Policy, EdgeKind::Linkage),
            NodeKind::Measure => has(NodeKind::Sample, EdgeKind::Noise),
            NodeKind::Policy => node.inputs.is_empty(),
            _ => true,
        };
        if !fine {
            return Err(format!("`{name}` lacks an edge its kind requires"));
        }
        // Every effect in the graph is an instruction in the module.
        let effect = matches!(
            node.kind,
            NodeKind::Sample
                | NodeKind::Scenario
                | NodeKind::Shadow
                | NodeKind::Decision
                | NodeKind::Observation
                | NodeKind::Measure
                | NodeKind::Oracle
                | NodeKind::Fit
        );
        let site = node.site.strip_suffix("/noise").unwrap_or(&node.site);
        if effect && !sites.contains(site) {
            return Err(format!("`{name}` at `{site}` has no instruction"));
        }
    }
    if graph.node(end).owner != Some(Owner::Root(root as u32)) {
        return Err("the graph belongs to another root".into());
    }
    let _ = typed;
    Ok(())
}

/// Exports one verified graph.
pub(crate) fn export(typed: &Typed, graph: &Graph, digest: &str, root: &str) -> XRay {
    let ids = ids(typed, graph);
    let order = order(graph, &ids);
    let program = &typed.program;
    let nodes = order.iter().map(|id| {
        let node = graph.node(*id);
        let provenance = node.sources.iter().map(|s| typed.ledger[*s as usize].id.clone());
        let location = Location {
            file: program.module(node.module).path.clone(),
            start: node.span.start,
            end: node.span.end,
        };
        XNode {
            id: ids[id.0 as usize].clone(),
            kind: node_kind(node.kind).into(),
            symbol: node.symbol.clone(),
            site: format!("{}:{}..{}", location.file, location.start, location.end),
            unit: node.unit.clone(),
            epoch: node.epoch.clone(),
            provenance: provenance.collect::<BTreeSet<_>>().into_iter().collect(),
            effects: node.effects.clone(),
            policy_id: node.policy.map(|p| program.symbol(p).id.clone()),
            summary: None,
        }
    });
    let mut edges = Vec::new();
    for id in &order {
        let mut own: Vec<XEdge> = graph
            .node(*id)
            .inputs
            .iter()
            .map(|input| XEdge {
                from: ids[input.from.0 as usize].clone(),
                to: ids[id.0 as usize].clone(),
                port: input.port.into(),
                kind: edge_kind(input.kind).into(),
                causal: causal(input.kind),
                variance: None,
                leverage: None,
                method: None,
            })
            .collect();
        own.sort_by(|a, b| (&a.from, &a.port, &a.kind).cmp(&(&b.from, &b.port, &b.kind)));
        edges.append(&mut own);
    }
    XRay {
        abi: omen_diag::ABI_VERSION.into(),
        engine: crate::ENGINE.into(),
        model_digest: digest.into(),
        data_digest: None,
        as_of: None,
        seed: None,
        worlds: 0,
        roots: vec![root.into()],
        nodes: nodes.collect(),
        edges,
        flips: Vec::new(),
    }
}

/// Source nodes use their ledger ID and roots their root ID. Others hash their
/// kind and site, plus their inputs when one site appears more than once.
pub(crate) fn ids(typed: &Typed, graph: &Graph) -> Vec<String> {
    let mut count: BTreeMap<(&'static str, &str, bool), u32> = BTreeMap::new();
    let key = |i: usize| {
        let node = &graph.nodes[i];
        (node_kind(node.kind), node.site.as_str(), node.kind == NodeKind::Step)
    };
    for index in 0..graph.nodes.len() {
        *count.entry(key(index)).or_default() += 1;
    }
    let mut ids: Vec<String> = Vec::new();
    for (index, node) in graph.nodes.iter().enumerate() {
        let id = match node.kind {
            NodeKind::Source(source) => typed.ledger[source as usize].id.clone(),
            NodeKind::Report => node.symbol.clone(),
            _ => {
                let mut hash = blake3::Hasher::new();
                let mut field = |text: &str| {
                    hash.update(&(text.len() as u64).to_le_bytes());
                    hash.update(text.as_bytes());
                };
                let (kind, site, step) = key(index);
                field(kind);
                field(site);
                field(if step { "step" } else { "" });
                if count[&(kind, site, step)] > 1 {
                    field(&node.epoch);
                    let mut inputs: Vec<(&str, &str, &str)> = node
                        .inputs
                        .iter()
                        .map(|i| (ids[i.from.0 as usize].as_str(), i.port, edge_kind(i.kind)))
                        .collect();
                    inputs.sort_unstable();
                    for (from, port, edge) in inputs {
                        field(from);
                        field(port);
                        field(edge);
                    }
                    let mut sources: Vec<&str> = node
                        .sources
                        .iter()
                        .map(|s| typed.ledger[*s as usize].id.as_str())
                        .collect();
                    sources.sort_unstable();
                    sources.into_iter().for_each(&mut field);
                }
                format!("{kind}:{}", &hash.finalize().to_hex()[..16])
            }
        };
        ids.push(id);
    }
    ids
}

/// Topological order that depends only on IDs and edges.
fn order(graph: &Graph, ids: &[String]) -> Vec<NodeId> {
    let mut waiting: Vec<usize> = Vec::new();
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
    let mut ready: BTreeSet<(&str, usize)> = BTreeSet::new();
    for (index, node) in graph.nodes.iter().enumerate() {
        let inputs: BTreeSet<usize> = node.inputs.iter().map(|i| i.from.0 as usize).collect();
        if inputs.is_empty() {
            ready.insert((&ids[index], index));
        }
        waiting.push(inputs.len());
        inputs.into_iter().for_each(|i| users[i].push(index));
    }
    let mut order = Vec::new();
    while let Some((_, index)) = ready.pop_first() {
        order.push(NodeId(index as u32));
        for user in &users[index] {
            waiting[*user] -= 1;
            if waiting[*user] == 0 {
                ready.insert((&ids[*user], *user));
            }
        }
    }
    order
}

impl XRay {
    /// Checks unique IDs, edge endpoints, provenance, reachable roots, and that
    /// every edge points forward in the node order, so there is no cycle.
    pub fn validate(&self) -> Result<(), String> {
        let mut place: BTreeMap<&str, usize> = BTreeMap::new();
        for (index, node) in self.nodes.iter().enumerate() {
            if place.insert(&node.id, index).is_some() {
                return Err(format!("two nodes are named `{}`", node.id));
            }
        }
        let mut inputs: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        for edge in &self.edges {
            let ends = place.get(edge.from.as_str()).zip(place.get(edge.to.as_str()));
            let Some((from, to)) = ends else {
                return Err(format!("the edge {} -> {} has a loose end", edge.from, edge.to));
            };
            if from >= to {
                return Err(format!("the edge {} -> {} points backward", edge.from, edge.to));
            }
            inputs[*to].push(*from);
        }
        for node in &self.nodes {
            let missing = node.provenance.iter().find(|source| {
                place.get(source.as_str()).is_none_or(|i| self.nodes[*i].kind != "source")
            });
            if let Some(source) = missing {
                return Err(format!("`{}` cites `{source}`, which has no node", node.id));
            }
        }
        let mut seen = BTreeSet::new();
        let mut queue = Vec::new();
        for root in &self.roots {
            match place.get(root.as_str()) {
                Some(index) => queue.push(*index),
                None => return Err(format!("the root `{root}` has no node")),
            }
        }
        while let Some(index) = queue.pop() {
            if seen.insert(index) {
                queue.extend(&inputs[index]);
            }
        }
        if seen.len() != self.nodes.len() {
            return Err("some nodes reach no root".into());
        }
        Ok(())
    }

    /// A plain listing, dependencies first.
    pub fn render(&self) -> String {
        let place: BTreeMap<&str, usize> =
            self.nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i + 1)).collect();
        let mut inputs: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for edge in &self.edges {
            let mark = if edge.causal { "" } else { "~" };
            let mut text = format!("{}{mark}#{}", edge.kind, place[edge.from.as_str()]);
            if let Some(variance) = edge.variance {
                text += &format!(" (explains {})", rounded(variance));
            }
            let list = inputs.entry(&edge.to).or_default();
            if !list.contains(&text) {
                list.push(text);
            }
        }
        let run = match (&self.as_of, &self.seed) {
            (Some(day), Some(seed)) => {
                format!("{} worlds as of {day}, seed {seed}", self.worlds)
            }
            _ => "static".to_string(),
        };
        let mut text = format!(
            "{}: {} nodes, {} edges, {run}\n",
            self.roots.join(", "),
            self.nodes.len(),
            self.edges.len()
        );
        for (index, node) in self.nodes.iter().enumerate() {
            text += &format!("#{} {} {}", index + 1, node.kind, node.symbol);
            if node.epoch != "static" {
                text += &format!(" @ {}", node.epoch);
            }
            if let Some(summary) = &node.summary {
                text += &format!("\n    {summary}");
            }
            if let Some(from) = inputs.get(node.id.as_str()) {
                text += &format!("\n    from {}", from.join(", "));
            }
            text.push('\n');
        }
        for flip in &self.flips {
            let stratum = match flip.stratum.as_slice() {
                [] => String::new(),
                parts => format!(" [{}]", parts.join(", ")),
            };
            text += &format!(
                "flip{stratum}: {} moves the best choice from {} to {} between {} and {} {}\n",
                flip.source,
                flip.a,
                flip.b,
                rounded(flip.lo),
                rounded(flip.hi),
                flip.unit
            );
        }
        text += "Edges marked ~ are information, evidence or linkage, not causes.\n";
        text
    }
}

/// Four significant digits.
fn rounded(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let digits = 3 - value.abs().log10().floor() as i32;
    if !(-6..=9).contains(&digits) {
        return format!("{value:.3e}");
    }
    let text = format!("{value:.*}", digits.max(0) as usize);
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').into(),
        false => text,
    }
}

impl std::fmt::Display for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "n {}", self.count)?;
        if let Some(mean) = self.mean {
            write!(f, ", mean {}", rounded(mean))?;
        }
        if let Some(variance) = self.variance {
            write!(f, ", sd {}", rounded(variance.max(0.0).sqrt()))?;
        }
        if let Some(pending) = self.pending {
            write!(f, ", Pending {}%", rounded(pending * 100.0))?;
        }
        Ok(())
    }
}
