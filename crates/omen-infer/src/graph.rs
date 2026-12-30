//! Puts simulated values on a dependency graph.

use crate::analysis::explains;
use crate::engine::Track;
use crate::run::Findings;
use crate::session::Session;
use omen_mir::{Flip, Summary, XRay};
use omen_vm::{Mode, Spot};
use std::collections::BTreeMap;

/// Fewest worlds behind an edge weight.
const ENOUGH: usize = 200;

/// Weight and value of one world at each end of an edge.
type Pair = ((f64, f64), (f64, f64));

/// Weight and value of the worlds that reached a node, by world.
type Series = Vec<Option<(f64, f64)>>;

/// The graph of one root, with what its simulation found.
///
/// A node has a summary only when every candidate and scenario agreed on its
/// values in each world, so that one population describes it. An edge has a
/// weight only when both of its ends have such values.
pub fn weigh(session: &Session, root: &str, found: &Findings) -> Option<XRay> {
    let mut graph = session.compiled.xray(root)?;
    graph.data_digest = session.bound.digest.clone();
    graph.as_of = Some(session.as_of());
    graph.seed = Some(session.settings.seed.to_string());
    graph.worlds = session.settings.worlds;
    let module = &session.program.module;
    let spots = found.watched.iter().filter(|(_, track)| !track.mixed);
    let spots: BTreeMap<&str, &Track> = spots
        .map(|(spot, track)| match spot {
            Spot::Site(site) => (module.sites[site.index()].as_str(), track),
            Spot::Latent(id) => (module.latents[id.index()].id.as_str(), track),
        })
        .collect();
    let trace = session.compiled.trace(root)?;
    let sites: BTreeMap<&str, &str> =
        trace.nodes.iter().map(|n| (n.id.as_str(), n.site.as_str())).collect();
    let mut series: BTreeMap<String, Series> = BTreeMap::new();
    for node in &mut graph.nodes {
        if node.kind == "report" {
            node.summary = whole(session, found);
            if let Some((weights, values)) = &found.rows {
                let rows = weights.iter().copied().zip(values.iter().copied()).map(Some);
                series.insert(node.id.clone(), rows.collect());
            }
            continue;
        }
        let drawn = matches!(
            node.kind.as_str(),
            "sample" | "believe" | "measure" | "decision" | "shadow" | "fit"
        );
        let track = sites.get(node.id.as_str()).and_then(|site| spots.get(site));
        if let Some(track) = track.filter(|_| drawn) {
            node.summary = Some(summary(track));
            let mean = |t: &omen_vm::Tally| Some((t.weight, t.sums?.0 / f64::from(t.count)));
            series.insert(
                node.id.clone(),
                track.rows.iter().map(|t| t.as_ref().and_then(mean)).collect(),
            );
        }
    }
    for edge in &mut graph.edges {
        let Some((from, to)) = series.get(&edge.from).zip(series.get(&edge.to)) else { continue };
        let both: Vec<_> = from.iter().zip(to).filter_map(|(a, b)| Some(((*a)?, (*b)?))).collect();
        if both.len() < ENOUGH {
            continue;
        }
        let column = |pick: fn(&Pair) -> f64| both.iter().map(pick).collect();
        let (x, y): (Vec<f64>, Vec<f64>) = (column(|p| p.0.1), column(|p| p.1.1));
        let weights: Vec<f64> = column(|p| p.1.0);
        edge.variance = Some(explains(&x, &y, &weights)).filter(|v| v.is_finite());
        edge.method = edge.variance.map(|_| "held-out explained variance of world means".into());
    }
    let decision = graph.nodes.iter().find(|n| n.kind == "decision").map(|n| n.id.clone());
    if let Some(node) = decision {
        for row in found.leverage.iter().filter(|l| l.root == root) {
            graph.flips.extend(row.flips.iter().map(|flip| Flip {
                node: node.clone(),
                source: row.source.clone(),
                stratum: row.stratum.clone(),
                a: flip.a.clone(),
                b: flip.b.clone(),
                lo: flip.lo,
                hi: flip.hi,
                unit: flip.unit.clone(),
            }));
        }
    }
    debug_assert_eq!(session.inputs.mode, Mode::Sampled);
    Some(graph)
}

fn summary(track: &Track) -> Summary {
    let (mut count, mut mass, mut sum, mut square) = (0u64, 0.0, 0.0, 0.0);
    let mut numeric = true;
    for tally in track.rows.iter().flatten() {
        count += u64::from(tally.count);
        match tally.sums {
            Some((s, q)) => {
                mass += tally.weight * f64::from(tally.count);
                sum += tally.weight * s;
                square += tally.weight * q;
            }
            None => numeric = false,
        }
    }
    let mean = (numeric && mass > 0.0).then(|| sum / mass);
    let variance = mean.map(|m| (square / mass - m * m).max(0.0));
    Summary { count, mean, variance, pending: None }
}

/// The report's own law, when it has a single one.
fn whole(session: &Session, found: &Findings) -> Option<Summary> {
    let [outcome] = found.outcomes.as_slice() else { return None };
    let variance = found.rows.as_ref().filter(|_| outcome.mean.is_some()).map(|(w, y)| {
        let total: f64 = w.iter().sum();
        let mean = w.iter().zip(y).map(|(w, y)| w * y).sum::<f64>() / total;
        w.iter().zip(y).map(|(w, y)| w * (y - mean).powi(2)).sum::<f64>() / total
    });
    let count = session.settings.worlds;
    Some(Summary { count, mean: outcome.mean, variance, pending: outcome.pending })
}
