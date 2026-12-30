//! A report that is a list of `(time, number)` pairs: the spread at each step
//! and a few whole worlds.

use crate::report::{SamplePath, Step, Trajectory};
use crate::run::{POINTS, bare, quantile};
use omen_mir::{Layout, Module, TypeId};
use omen_types::show_date;
use omen_vm::{Fault, Num, Run, Val};
use serde_json::{Value, json};
use std::sync::OnceLock;

/// Worlds shown whole. They are the same worlds in every scenario and policy.
const PATHS: usize = 25;
/// Most numbers one report keeps, over all worlds and steps.
const CELLS: u64 = 50_000_000;

/// What the pairs of such a list hold.
#[derive(Clone, Copy)]
pub struct Shape {
    dated: bool,
    /// The number, inside any bound.
    number: TypeId,
}

/// Whether a report type is `List<(Date, T)>` or `List<(Int, T)>`, where `T` is
/// a number or a bounded one.
pub fn shape(module: &Module, ty: TypeId) -> Option<Shape> {
    let Layout::List(item) = bare(module, ty) else { return None };
    let Layout::Tuple(parts) = bare(module, *item) else { return None };
    let [at, value] = parts.as_slice() else { return None };
    let dated = match bare(module, *at) {
        Layout::Date => true,
        Layout::Int => false,
        _ => return None,
    };
    let number = match bare(module, *value) {
        Layout::By(_, inner) => *inner,
        _ => *value,
    };
    let numeric = matches!(bare(module, number), Layout::Int | Layout::Number(_) | Layout::Prob(_));
    numeric.then_some(Shape { dated, number })
}

/// One world's numbers in step order. Pending is `None`.
pub type Walk = Vec<Option<f64>>;

/// The times shared by every world, taken from whichever comes first.
#[derive(Default)]
pub struct Axis(OnceLock<Vec<i64>>);

impl Axis {
    /// The numbers of one world, or `None` where its times are not the shared
    /// ones. Whether any world differs does not depend on which came first.
    pub fn read(&self, value: &Val, worlds: u64) -> Run<Option<Walk>> {
        let broken = || Fault::internal("a trajectory of another shape");
        let Val::List(items) = value else { return Err(broken()) };
        let usage = worlds.saturating_mul(items.len() as u64);
        if usage > CELLS {
            let message = "This report keeps too many steps over too many worlds.";
            return Err(Fault::new(omen_diag::Code::EBudget, omen_diag::Phase::Infer, message)
                .context("limit", CELLS)
                .context("usage", usage));
        }
        let (mut times, mut walk) =
            (Vec::with_capacity(items.len()), Vec::with_capacity(items.len()));
        for item in items.iter() {
            let Val::Product(parts) = item else { return Err(broken()) };
            let [at, value] = &parts[..] else { return Err(broken()) };
            times.push(match at {
                Val::Date(day) => *day,
                at => at.number().and_then(Num::to_i64).ok_or_else(broken)?,
            });
            let value = match value {
                Val::By(parts) => parts.1.as_ref(),
                value => Some(value),
            };
            walk.push(match value {
                Some(value) => Some(value.number().ok_or_else(broken)?.to_f64()),
                None => None,
            });
        }
        let shared = self.0.get_or_init(|| times.clone());
        Ok((*shared == times).then_some(walk))
    }

    /// The shared times, or why there are none to draw along.
    fn times(&self) -> Result<&[i64], &'static str> {
        let times = self.0.get().map(Vec::as_slice).unwrap_or_default();
        if times.is_empty() {
            return Err("This list has no steps to show.");
        }
        if times.windows(2).any(|w| w[0] >= w[1]) {
            return Err("The times of this list do not increase, so it has no time axis.");
        }
        Ok(times)
    }
}

/// Summarizes worlds given by weight. A world that weighs nothing has no walk.
/// `sampled` also shows whole worlds. The error says why nothing can be drawn.
pub fn summarize(
    module: &Module,
    shape: Shape,
    axis: &Axis,
    worlds: &[(f64, Option<Walk>)],
    sampled: bool,
) -> Result<Trajectory, &'static str> {
    let live = || worlds.iter().enumerate().filter(|(_, (weight, _))| *weight > 0.0);
    if live().any(|(_, (_, walk))| walk.is_none()) {
        return Err("The times of this list differ from world to world, so it has no time axis.");
    }
    let times = axis.times()?;
    let total: f64 = live().map(|(_, (weight, _))| weight).sum();
    let mut steps = Vec::with_capacity(times.len());
    let mut done: Vec<(f64, f64)> = Vec::new();
    for (index, at) in times.iter().enumerate() {
        done.clear();
        done.extend(live().filter_map(|(_, (weight, walk))| {
            let value = walk.as_ref()?.get(index).copied()??;
            Some((value, *weight))
        }));
        let mass: f64 = done.iter().map(|(_, weight)| weight).sum();
        let mean = done.iter().map(|(value, weight)| value * weight).sum::<f64>() / total;
        let pending = if done.len() == live().count() { 0.0 } else { 1.0 - mass / total };
        done.sort_by(|a, b| a.0.total_cmp(&b.0));
        let [p05, p25, p50, p75, p95] = POINTS.map(|p| quantile(&done, p * total));
        steps.push(Step {
            at: if shape.dated { json!(show_date(*at)) } else { json!(at) },
            p05,
            p25,
            p50,
            p75,
            p95,
            mean: (pending == 0.0).then_some(mean),
            pending: pending.clamp(0.0, 1.0),
        });
    }
    let shown = live().take_while(|(world, _)| sampled && *world < PATHS);
    let paths = shown.map(|(world, (_, walk))| SamplePath {
        world: world as u64,
        values: walk.clone().unwrap_or_default(),
    });
    Ok(Trajectory {
        root: String::new(),
        stratum: Vec::new(),
        policy: None,
        unit: module.types[shape.number.index()].schema.clone(),
        steps,
        paths: paths.collect(),
    })
}

/// A time as text, for people.
pub fn when(at: &Value) -> String {
    at.as_str().map_or_else(|| at.to_string(), str::to_string)
}
