//! Simulates reports and summarizes what they return.

use crate::analysis;
use crate::calc::{mean_error, tied};
use crate::compare::{Study, theory_name};
use crate::engine::{
    Beliefs, Engine, Means, REPLICATE_GRAIN, Scenario, Setup, Shared, Watched, lock, parallel,
};
use crate::report::*;
use crate::session::Session;
use crate::trajectory::{self, Axis, Shape};
use omen_diag::{Code, Diagnostic, Phase};
use omen_mir::{CodeId, Layout, Root, SourceId, TypeId};
use omen_types::show_date;
use omen_vm::rng::{Key, diagnostic_stream};
use omen_vm::{Dist, Fault, LANES, Machine, Mode, Num, Run, Scales, Val, each, laws};
use serde_json::{Value, json};
use std::sync::Arc;

pub const POINTS: [f64; 5] = [0.05, 0.25, 0.5, 0.75, 0.95];

/// Replicates behind the standard error of a closed aggregate.
const REPLICATES: usize = 200;

/// Everything one report root shows.
#[derive(Default)]
pub struct Findings {
    pub outcomes: Vec<Outcome>,
    pub trajectories: Vec<Trajectory>,
    pub rankings: Vec<Ranking>,
    pub deltas: Vec<Delta>,
    pub variance: Vec<Variance>,
    pub leverage: Vec<Leverage>,
    pub inference: Vec<Inference>,
    pub warnings: Vec<Diagnostic>,
    /// Values by site, when asked for.
    pub watched: Watched,
    /// Weight and outcome by world, when there is one numeric result.
    pub rows: Option<(Vec<f64>, Vec<f64>)>,
}

/// A simulated law of values.
pub struct Sample {
    pub weights: Vec<f64>,
    pub values: Vec<Val>,
}

/// How one report is simulated.
pub struct Reporter<'s> {
    pub session: &'s Session,
    pub engine: Engine<'s>,
    pub root: &'s Root,
    pub sources: Vec<String>,
    pub found: Findings,
}

/// Runs one report. `watch` keeps values by site for its graph.
///
/// # Errors
/// Returns the first fault, located.
pub fn report(
    session: &Session,
    root: &Root,
    watch: bool,
    means: Means<'_>,
) -> Result<Findings, Box<Diagnostic>> {
    let shared = Shared::default();
    let mut engine =
        Engine::new(&session.program, &session.inputs, session.settings.worlds, &shared)
            .with(means);
    engine.watch = watch.then(Default::default);
    let trace = session.compiled.trace(&root.id);
    let id = |s: &SourceId| session.program.module.sources[s.index()].id.clone();
    let mut sources: Vec<String> = trace.iter().flat_map(|t| &t.sources).map(id).collect();
    sources.sort();
    let mut reporter = Reporter { session, engine, root, sources, found: Findings::default() };
    let done = reporter.simulate();
    let Reporter { engine, mut found, .. } = reporter;
    if let Err((fault, stratum)) = done {
        return Err(Box::new(session.diagnostic(&fault, &root.id, &stratum)));
    }
    if let Some(watched) = &engine.watch {
        found.watched = std::mem::take(&mut lock(watched));
    }
    let (inference, warnings) = Engine::drain(&shared);
    found.inference = inference;
    let located = |w: &crate::engine::Warning| session.diagnostic(&w.fault, &root.id, &w.stratum);
    found.warnings.extend(warnings.iter().map(located));
    Ok(found)
}

/// A fault and the stratum that met it.
type Stopped = (Box<Fault>, Vec<String>);

impl Reporter<'_> {
    fn simulate(&mut self) -> Result<(), Stopped> {
        let session = self.session;
        let module = &session.program.module;
        let mut ty = self.root.result.ok_or_else(|| (untyped(), Vec::new()))?;
        let mut axes = Vec::new();
        while let Layout::Strata(axis, inner) = &module.types[ty.index()].layout {
            axes.push(axis.0);
            ty = *inner;
        }
        let cells = self.engine.cells(axes.iter().copied(), &vec![None; module.axes.len()]);
        let code = self.root.code;
        let pick = |value: Val, cell: &Scenario| {
            axes.iter().try_fold(value, |value, axis| match (&value, cell[*axis as usize]) {
                (Val::Strata(items), Some(member)) => items.get(member as usize).cloned(),
                _ => None,
            })
        };
        let lost = || Fault::internal("a table without its stratum");
        if !session.program.facts[code.index()].random {
            for cell in &cells {
                let stratum = self.engine.stratum(cell);
                let stop = |fault| (fault, stratum.clone());
                let (value, _) = self.engine.once(code, cell, &no_scales()).map_err(stop)?;
                let value = pick(value, cell).ok_or_else(lost).map_err(stop)?;
                self.closed(code, cell, ty, value, stratum.clone()).map_err(stop)?;
            }
            return Ok(());
        }
        let setup = Setup { scales: None, beliefs: true };
        let visit = |machine: &mut Machine<'_>, index: usize| {
            machine.set_focus(&cells[index]);
            let value = machine.call(code, &[])?;
            pick(value, &cells[index]).ok_or_else(lost)
        };
        let chosen = |value: Val, index: usize| pick(value, &cells[index]).ok_or_else(lost);
        let together = |machine: &mut Machine<'_>, index: usize, live: u64| {
            machine.set_focus(&cells[index]);
            machine.call_lanes(code, &[], live)
        };
        if let Some(shape) = trajectory::shape(module, ty) {
            // A path is long, so each world keeps only its numbers.
            let axes: Vec<Axis> = cells.iter().map(|_| Axis::default()).collect();
            let count = self.engine.worlds.saturating_mul(cells.len() as u64);
            let body = |machine: &mut Machine<'_>, index: usize| {
                let value = visit(machine, index)?;
                let weight = machine.weight().to_f64();
                let walk = if weight > 0.0 { axes[index].read(&value, count)? } else { None };
                Ok(((weight, walk), machine.beliefs().to_vec()))
            };
            let wide = |machine: &mut Machine<'_>, index: usize, live: u64| {
                let values = together(machine, index, live)?;
                let mut rows = Vec::with_capacity(LANES);
                for lane in each(live) {
                    let row = machine.on(lane, |machine| {
                        let weight = machine.weight().to_f64();
                        let walk = if weight > 0.0 {
                            axes[index].read(&chosen(values.lane(lane), index)?, count)?
                        } else {
                            None
                        };
                        Ok::<_, Box<Fault>>(((weight, walk), machine.beliefs().to_vec()))
                    });
                    rows.push(row?);
                }
                Ok(rows)
            };
            let found = self.engine.population(&cells, &setup, body, wide);
            let found = found.map_err(|fault| (fault, Vec::new()))?;
            for ((cell, axis), worlds) in cells.iter().zip(&axes).zip(found) {
                let stratum = self.engine.stratum(cell);
                let (walks, beliefs): (Vec<_>, Vec<_>) = worlds.items.into_iter().unzip();
                let weights: Vec<f64> = walks.iter().map(|(weight, _)| *weight).collect();
                self.engine.assess(&worlds.evidence, &weights, stratum.clone());
                if weights.iter().sum::<f64>() <= 0.0 {
                    return Err((self.engine.calc().no_support(), stratum));
                }
                let drawn = trajectory::summarize(module, shape, axis, &walks, true);
                self.trajectory(ty, drawn, stratum.clone());
                analysis::unresolved(self, &stratum, &beliefs);
            }
            return Ok(());
        }
        let body = |machine: &mut Machine<'_>, index: usize| {
            let value = visit(machine, index)?;
            Ok((machine.weight().to_f64(), value, machine.beliefs().to_vec()))
        };
        let wide = |machine: &mut Machine<'_>, index: usize, live: u64| {
            let values = together(machine, index, live)?;
            let mut rows = Vec::with_capacity(LANES);
            for lane in each(live) {
                let value = chosen(values.lane(lane), index)?;
                let row = |machine: &mut Machine<'_>| {
                    (machine.weight().to_f64(), value, machine.beliefs().to_vec())
                };
                rows.push(machine.on(lane, row));
            }
            Ok(rows)
        };
        let found = self.engine.population(&cells, &setup, body, wide);
        for (cell, worlds) in cells.iter().zip(found.map_err(|fault| (fault, Vec::new()))?) {
            let stratum = self.engine.stratum(cell);
            let mut sample = Sample { weights: Vec::new(), values: Vec::new() };
            let mut beliefs = Vec::new();
            for (weight, value, own) in worlds.items {
                sample.weights.push(weight);
                sample.values.push(value);
                beliefs.push(own);
            }
            self.engine.assess(&worlds.evidence, &sample.weights, stratum.clone());
            self.sampled(ty, &sample, &beliefs, stratum.clone(), cells.len() == 1)
                .map_err(|fault| (fault, stratum))?;
        }
        Ok(())
    }

    /// Keeps a trajectory, or says why there is none.
    fn trajectory(
        &mut self,
        ty: TypeId,
        drawn: Result<Trajectory, &'static str>,
        stratum: Vec<String>,
    ) {
        match drawn {
            Ok(drawn) => {
                let root = self.root.id.clone();
                self.found.trajectories.push(Trajectory { root, stratum, ..drawn });
            }
            Err(why) => {
                self.found.outcomes.push(self.blank(ty, stratum.clone(), None));
                let schema = &self.session.program.module.types[ty.index()].schema;
                let fault =
                    Fault::new(Code::WInconclusive, Phase::Infer, why).context("type", schema);
                self.engine.warn(*fault, stratum);
            }
        }
    }

    /// A path that is the same in every world, and so has nothing to sample.
    fn fixed(&mut self, ty: TypeId, shape: Shape, value: &Val, stratum: &[String]) -> Run<()> {
        let axis = Axis::default();
        let only = [(1.0, axis.read(value, 1)?)];
        let module = &self.session.program.module;
        let drawn = trajectory::summarize(module, shape, &axis, &only, false);
        self.trajectory(ty, drawn, stratum.to_vec());
        Ok(())
    }

    /// A report whose value varies by world.
    fn sampled(
        &mut self,
        ty: TypeId,
        sample: &Sample,
        beliefs: &[Beliefs],
        stratum: Vec<String>,
        single: bool,
    ) -> Run<()> {
        if sample.weights.iter().sum::<f64>() <= 0.0 {
            return Err(self.engine.calc().no_support());
        }
        let outcome = self.summarize(ty, sample, stratum.clone(), None);
        let scores: Option<Vec<f64>> = sample.values.iter().map(measure).collect();
        self.found.outcomes.push(outcome);
        if let Some(scores) = scores {
            let rows = analysis::Rows { weights: &sample.weights, scores: &[&scores], best: 0 };
            let bounded = sample.values.iter().any(|v| matches!(v, Val::By(_)));
            analysis::outcome(self, &rows, beliefs, &stratum, None, bounded);
            if single {
                self.found.rows = Some((sample.weights.clone(), scores));
            }
        }
        analysis::unresolved(self, &stratum, beliefs);
        Ok(())
    }

    /// Mean, spread and quantiles of a simulated value.
    fn summarize(
        &mut self,
        ty: TypeId,
        sample: &Sample,
        stratum: Vec<String>,
        policy: Option<String>,
    ) -> Outcome {
        let module = &self.session.program.module;
        let mut outcome = self.blank(ty, stratum, policy);
        let total: f64 = sample.weights.iter().sum();
        let (mut inner, mut bound) = (ty, None);
        if let Layout::By(_, item) = &module.types[ty.index()].layout {
            inner = *item;
            bound = sample.values.iter().find_map(|v| match v {
                Val::By(parts) => Some(parts.0.to_string()),
                _ => None,
            });
        }
        outcome.unit = module.types[inner.index()].schema.clone();
        // Completed values with their weights. Worlds still pending have none.
        let mut done: Vec<(f64, f64)> = Vec::new();
        let mut readable = true;
        for (value, weight) in sample.values.iter().zip(&sample.weights) {
            let value = match value {
                Val::By(parts) => match &parts.1 {
                    Some(value) => value,
                    None => continue,
                },
                value => value,
            };
            match place(value) {
                Some(place) => done.push((place, *weight)),
                None => readable = false,
            }
        }
        if !readable {
            self.unreadable(&mut outcome, &sample.values, inner);
            return outcome;
        }
        done.sort_by(|a, b| a.0.total_cmp(&b.0));
        let completed: f64 = done.iter().map(|(_, w)| w).sum();
        if bound.is_some() {
            outcome.horizon = bound;
            outcome.completed_mass = Some((completed / total).min(1.0));
            outcome.pending = Some((1.0 - completed / total).clamp(0.0, 1.0));
        }
        let open = outcome.pending.is_some_and(|p| p > 0.0);
        let layout = bare(module, inner);
        if !open
            && matches!(layout, Layout::Bool | Layout::Int | Layout::Number(_) | Layout::Prob(_))
        {
            let scores: Vec<f64> = sample.values.iter().filter_map(finished).collect();
            let (mean, se) = mean_error(&sample.weights, &scores);
            outcome.mean = Some(mean);
            outcome.se = se;
        }
        if !matches!(layout, Layout::Bool) {
            let show = |place: f64| shown(module, inner, place);
            let mut point = |p: f64, whole: f64, conditional: bool| {
                let value = quantile(&done, p * whole).map_or(Value::Null, show);
                let pending = value.is_null();
                outcome.quantiles.push(Quantile { p, value, pending, conditional });
            };
            POINTS.iter().for_each(|p| point(*p, total, false));
            if open && completed > 0.0 {
                POINTS.iter().for_each(|p| point(*p, completed, true));
            }
        }
        if open {
            let message = "Some worlds are still pending at the bound.";
            let fault = Fault::new(Code::WNontermination, Phase::Infer, message)
                .context("pending", format!("{:.4}", outcome.pending.unwrap_or(0.0)))
                .context("denominator", format!("{} worlds", sample.values.len()))
                .context("bound", outcome.horizon.as_deref().unwrap_or("-"));
            self.engine.warn(*fault, outcome.stratum.clone());
        }
        outcome
    }

    fn blank(&self, ty: TypeId, stratum: Vec<String>, policy: Option<String>) -> Outcome {
        Outcome {
            root: self.root.id.clone(),
            stratum,
            policy,
            unit: self.session.program.module.types[ty.index()].schema.clone(),
            horizon: None,
            completed_mass: None,
            pending: None,
            mean: None,
            se: None,
            quantiles: Vec::new(),
            sources: self.sources.clone(),
        }
    }

    /// Values without an order. A constant one still shows as text.
    fn unreadable(&mut self, outcome: &mut Outcome, values: &[Val], ty: TypeId) {
        let module = &self.session.program.module;
        if let [first, rest @ ..] = values
            && rest.iter().all(|v| v == first)
        {
            let first = match first {
                Val::By(parts) => parts.1.clone().unwrap_or(Val::Unit),
                value => value.clone(),
            };
            let value = json!(first.show(module, ty));
            outcome.quantiles.push(Quantile { p: 0.5, value, pending: false, conditional: false });
            return;
        }
        let message = "This result has no order, so it has no mean or quantiles.";
        let fault = Fault::new(Code::WInconclusive, Phase::Infer, message)
            .context("type", &module.types[ty.index()].schema);
        self.engine.warn(*fault, outcome.stratum.clone());
    }

    /// A report that is one value over all worlds.
    fn closed(
        &mut self,
        code: CodeId,
        cell: &Scenario,
        ty: TypeId,
        value: Val,
        stratum: Vec<String>,
    ) -> Run<()> {
        if let Val::Opaque(_) = value {
            let study = Study::read(&value)?;
            return self.study(&study, code, cell, stratum);
        }
        if let Val::Law(law) = &value {
            self.law(ty, law, stratum.clone())?;
            analysis::unresolved(self, &stratum, &[]);
            return Ok(());
        }
        if let Some(shape) = trajectory::shape(&self.session.program.module, ty) {
            self.fixed(ty, shape, &value, &stratum)?;
            analysis::unresolved(self, &stratum, &[]);
            return Ok(());
        }
        let sample = Sample { weights: vec![1.0], values: vec![value] };
        let mut outcome = self.summarize(ty, &sample, stratum.clone(), None);
        if outcome.mean.is_some() {
            outcome.se = self.spread(code, cell);
        }
        self.found.outcomes.push(outcome);
        analysis::unresolved(self, &stratum, &[]);
        Ok(())
    }

    /// Bootstrap standard error of a number computed from all worlds. Every
    /// replicate reweighs the same worlds.
    fn spread(&self, code: CodeId, cell: &Scenario) -> Option<f64> {
        let one = |replicate: usize| {
            let engine = self.replicate(&self.root.id, replicate);
            let (value, _) = engine.once(code, cell, &no_scales()).ok()?;
            Some(self.inner(value, cell)?.number()?.to_f64())
        };
        let parts = parallel(REPLICATES, REPLICATE_GRAIN, |from, to| {
            (from..to).map(one).collect::<Vec<_>>()
        });
        let all: Option<Vec<f64>> = parts.into_iter().flatten().collect();
        let all = all?;
        let mean = all.iter().sum::<f64>() / all.len() as f64;
        let square: f64 = all.iter().map(|v| (v - mean).powi(2)).sum();
        Some((square / (all.len() - 1) as f64).sqrt())
    }

    pub fn inner(&self, mut value: Val, cell: &Scenario) -> Option<Val> {
        let types = &self.session.program.module.types;
        let mut ty = self.root.result?;
        while let Layout::Strata(axis, inner) = &types[ty.index()].layout {
            let Val::Strata(items) = &value else { return None };
            value = items.get(cell[axis.index()]? as usize)?.clone();
            ty = *inner;
        }
        Some(value)
    }

    /// This engine with world counts of one bootstrap replicate.
    pub fn replicate(&self, name: &str, index: usize) -> Engine<'_> {
        let mut engine = Engine::new(
            self.engine.program,
            self.engine.inputs,
            self.engine.worlds,
            self.engine.shared,
        )
        .with(self.engine.means);
        engine.counts = Some(counts(self.engine.inputs.seed, name, index, self.engine.worlds));
        engine
    }

    fn law(&mut self, ty: TypeId, law: &Arc<Dist>, stratum: Vec<String>) -> Run<()> {
        let module = &self.session.program.module;
        let mut outcome = self.blank(ty, stratum, None);
        let Layout::Dist(item) = module.types[ty.index()].layout else {
            return Err(Fault::internal("a law of another type"));
        };
        outcome.unit = module.types[item.index()].schema.clone();
        let layout = bare(module, item);
        if matches!(layout, Layout::Bool | Layout::Int | Layout::Number(_) | Layout::Prob(_)) {
            outcome.mean = Some(laws::mean(law, Mode::Sampled)?.to_f64());
        }
        if !matches!(layout, Layout::Bool) {
            for p in POINTS {
                if let Some(place) = place(&laws::quantile(law, p)?) {
                    let value = shown(module, item, place);
                    let (pending, conditional) = (false, false);
                    outcome.quantiles.push(Quantile { p, value, pending, conditional });
                }
            }
        }
        self.found.outcomes.push(outcome);
        Ok(())
    }

    /// One outcome per candidate and cell, then the ranking and its evidence.
    fn study(
        &mut self,
        study: &Study,
        code: CodeId,
        cell: &Scenario,
        stratum: Vec<String>,
    ) -> Run<()> {
        let laws = &*study.laws;
        let comparison = &self.session.program.module.comparisons[laws.comparison.index()];
        for index in 0..laws.cells.len() {
            let own = self.engine.stratum(&laws.cells[index]);
            for (number, candidate) in laws.candidates.iter().enumerate() {
                let policy = Some(candidate.label.clone());
                let Some(weights) = self.engine.weights(laws, index, number)? else {
                    let blank = self.blank(comparison.outcome, own.clone(), policy);
                    self.found.outcomes.push(blank);
                    continue;
                };
                let values = laws.values(index, number);
                let values = (0..values.len()).map(|row| Val::Num(values.get(row))).collect();
                let sample = Sample { weights: weights.real(), values };
                let outcome = self.summarize(comparison.outcome, &sample, own.clone(), policy);
                self.found.outcomes.push(outcome);
            }
        }
        let label = |k: &usize| laws.candidates[*k].label.clone();
        let scores = laws.candidates.iter().enumerate().map(|(k, c)| Score {
            policy: c.label.clone(),
            score: study.scores[k].map(Num::to_f64),
            dominated: study.dominated[k],
        });
        self.found.rankings.push(Ranking {
            root: self.root.id.clone(),
            stratum: stratum.clone(),
            theory: theory_name(laws.theory).into(),
            rule: study.rule_name(),
            best: study.best.iter().map(label).collect(),
            scores: scores.collect(),
        });
        self.contrasts(study)?;
        analysis::study(self, study, code, cell, &stratum)
    }

    /// The best candidate against every other, world by world.
    fn contrasts(&mut self, study: &Study) -> Run<()> {
        let laws = &*study.laws;
        let Some(a) = study.best.first().copied() else { return Ok(()) };
        for index in 0..laws.cells.len() {
            let stratum = self.engine.stratum(&laws.cells[index]);
            let paired = laws.paired(index);
            if !paired {
                let message = "The candidates weigh worlds differently, so wins and ties have \
                               no common base.";
                let fault = Fault::new(Code::WUnpaired, Phase::Infer, message);
                self.engine.warn(*fault, stratum.clone());
            }
            let Some(own) = self.engine.weights(laws, index, a)? else { continue };
            let (mine, ya) = (own.real(), laws.values(index, a).real());
            for b in (0..laws.candidates.len()).filter(|b| *b != a) {
                let mut delta = Delta {
                    root: self.root.id.clone(),
                    stratum: stratum.clone(),
                    a: laws.candidates[a].label.clone(),
                    b: laws.candidates[b].label.clone(),
                    mean: None,
                    se: None,
                    win: None,
                    tie: None,
                    pairs: ya.len() as u64,
                    method: "unavailable: no matching worlds".into(),
                };
                if let Some(other) = self.engine.weights(laws, index, b)? {
                    let (theirs, yb) = (other.real(), laws.values(index, b).real());
                    contrast(&mut delta, (&mine, &ya), (&theirs, &yb), paired);
                }
                self.found.deltas.push(delta);
            }
        }
        Ok(())
    }
}

/// Difference of two weighted means over the same worlds.
fn contrast(delta: &mut Delta, a: (&[f64], &[f64]), b: (&[f64], &[f64]), paired: bool) {
    let n = a.1.len() as f64;
    let mean = |(w, y): (&[f64], &[f64])| {
        let total: f64 = w.iter().sum();
        (total, w.iter().zip(y).map(|(w, y)| w * y).sum::<f64>() / total)
    };
    let ((ta, ma), (tb, mb)) = (mean(a), mean(b));
    let influence = |row: usize| a.0[row] / ta * (a.1[row] - ma) - b.0[row] / tb * (b.1[row] - mb);
    let square: f64 = (0..a.1.len()).map(|row| influence(row).powi(2)).sum();
    delta.mean = Some(ma - mb);
    delta.se = (n > 1.0).then(|| (square * n / (n - 1.0)).sqrt());
    delta.method = "difference of weighted means, influence values".into();
    if paired {
        let share = |wanted: fn(f64, f64) -> bool| {
            let rows = a.0.iter().zip(a.1.iter().zip(b.1));
            let kept = rows.filter(|(_, (x, y))| wanted(**x, **y)).map(|(w, _)| w).sum::<f64>();
            Some((kept / ta).clamp(0.0, 1.0) + 0.0)
        };
        delta.win = share(|x, y| x > y && !tied(x, y));
        delta.tie = share(tied);
        delta.method = "paired worlds".into();
    }
}

pub fn no_scales() -> Scales {
    Arc::from([])
}

fn untyped() -> Box<Fault> {
    Fault::internal("a report without a type")
}

/// How often each world counts in one bootstrap replicate.
pub fn counts(seed: u64, name: &str, index: usize, worlds: u64) -> Arc<[u32]> {
    let key = Key::Tuple(vec![Key::Str(name.into()), Key::Int(index as i64)]);
    let mut counts = vec![0u32; worlds as usize];
    for word in diagnostic_stream(seed, &key).take(worlds as usize) {
        counts[((u128::from(word) * u128::from(worlds)) >> 64) as usize] += 1;
    }
    counts.into()
}

pub fn bare(module: &omen_mir::Module, ty: TypeId) -> &Layout {
    match &module.types[ty.index()].layout {
        Layout::Refined { base, .. } => bare(module, *base),
        layout => layout,
    }
}

/// Where a value lies in the order of its type.
fn place(value: &Val) -> Option<f64> {
    match value {
        Val::Num(value) => Some(value.to_f64()),
        Val::Bool(value) => Some(f64::from(u8::from(*value))),
        Val::Date(day) => Some(*day as f64),
        Val::Variant(tag, None) => Some(f64::from(*tag)),
        _ => None,
    }
}

fn finished(value: &Val) -> Option<f64> {
    match value {
        Val::By(parts) => parts.1.as_ref().and_then(place),
        value => place(value),
    }
}

/// The number whose variation the analysis explains: completion for a bounded
/// result, and else the value itself.
fn measure(value: &Val) -> Option<f64> {
    match value {
        Val::By(parts) => Some(f64::from(u8::from(parts.1.is_some()))),
        Val::Num(_) | Val::Bool(_) => place(value),
        _ => None,
    }
}

fn shown(module: &omen_mir::Module, ty: TypeId, place: f64) -> Value {
    match bare(module, ty) {
        Layout::Date => json!(show_date(place as i64)),
        Layout::Enum { .. } | Layout::Weekday | Layout::Option(_) => {
            json!(Val::Variant(place as u32, None).show(module, ty))
        }
        _ if place.fract() == 0.0 && place.abs() < 9e15 => json!(place as i64),
        _ => json!(place),
    }
}

/// Left inverse of the distribution function over sorted `(value, weight)`.
pub fn quantile(sorted: &[(f64, f64)], target: f64) -> Option<f64> {
    let mut reached = 0.0;
    // Sums of equal weights may fall a rounding error short.
    let target = target * (1.0 - 1e-12);
    for (value, weight) in sorted {
        reached += weight;
        if *weight > 0.0 && reached >= target {
            return Some(*value);
        }
    }
    None
}

/// Ledger rows of the given roots, in ledger order.
pub fn sources<'r>(session: &Session, roots: impl Iterator<Item = &'r Root>) -> Vec<SourceRow> {
    let module = &session.program.module;
    let mut used: Vec<SourceId> = roots
        .filter_map(|r| session.compiled.trace(&r.id))
        .flat_map(|trace| trace.sources)
        .collect();
    used.sort();
    used.dedup();
    let row = |id: SourceId| {
        let source = &module.sources[id.index()];
        let hook = module.hooks.iter().position(|h| h.source == id);
        let entry = hook.and_then(|index| session.bound.entries[index].as_ref());
        let n = match entry.map(|e| e.standing) {
            Some(crate::snapshot::Standing::Calibrated { n }) => Some(n),
            _ => source.n,
        };
        let kind = if n.is_some() && entry.is_some() {
            "Calibrated".to_string()
        } else {
            format!("{:?}", source.kind)
        };
        SourceRow {
            id: source.id.clone(),
            kind,
            detail: source.detail.clone(),
            source_uri: entry.map(|e| e.source_uri.clone()),
            synced_at: entry.map(|e| e.synced_at.clone()),
            n,
            stale: entry.is_some_and(|e| e.stale),
        }
    };
    used.into_iter().map(row).collect()
}

/// An empty report for this session.
pub fn header(session: &Session) -> RunReport {
    RunReport {
        abi: omen_diag::ABI_VERSION.into(),
        engine: omen_mir::ENGINE.into(),
        model_digest: session.compiled.digest.clone(),
        data_digest: session.bound.digest.clone(),
        as_of: Some(session.as_of()),
        seed: Some(session.settings.seed.to_string()),
        worlds: session.settings.worlds,
        sources: Vec::new(),
        outcomes: Vec::new(),
        trajectories: Vec::new(),
        rankings: Vec::new(),
        deltas: Vec::new(),
        variance: Vec::new(),
        leverage: Vec::new(),
        checks: Vec::new(),
        inference: Vec::new(),
    }
}
