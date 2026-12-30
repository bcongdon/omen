//! What drives an outcome, and what would be worth learning.
//!
//! One simulation serves every question here. Hidden inputs are cut into bins,
//! rules are chosen on four fifths of the worlds and valued on the rest.

use crate::calc::mean_error;
use crate::compare::{Laws, Study};
use crate::engine::{Beliefs, Engine, REPLICATE_GRAIN, Scenario, parallel};
use crate::report::{Flip, Leverage, Sweep, Variance};
use crate::run::{Reporter, counts, no_scales};
use omen_mir::{Constant, Op, Rank, SourceId, SourceKind, Theory};
use omen_types::Rational;
use omen_vm::{Group, Run, Scales};
use std::collections::BTreeMap;
use std::sync::Arc;

const FOLDS: usize = 5;
const BINS: usize = 32;
const REPLICATES: usize = 200;

/// An input whose perfect knowledge is worth less than this share of the
/// outcome's standard deviation is ignored.
const MATERIAL: f64 = 0.01;

/// Worlds of a sensitivity sweep, which reruns the model for every point.
const SWEEP_WORLDS: u64 = 1_000;

/// Most constants swept in one report.
const SWEEPS: usize = 32;

/// Scores by candidate and world.
pub struct Rows<'a> {
    pub weights: &'a [f64],
    pub scores: &'a [&'a [f64]],
    pub best: usize,
}

/// One hidden input that an analyst could learn.
struct Factor {
    name: String,
    sources: Vec<SourceId>,
    /// One part of a joint draw. The parts share their sources, so no source
    /// names one of them.
    part: bool,
    /// Or why no world can be sorted by it.
    bins: Result<Bins, &'static str>,
}

const SEVERAL: &str = "several draws per world";
const ABSENT: &str = "some worlds never draw this input";
const NO_STUDY: &str = "information value needs expected utility under CDT or FDT, \
                        one scenario cell, paired worlds and at most 256 candidates";
const UNRANKED: &str = "this report ranks nothing";

struct Bins {
    of: Vec<u32>,
    count: usize,
}

/// Cuts values into groups of equal size, or one per distinct value when there
/// are few.
fn bins(values: &[f64]) -> Bins {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let limit = BINS.min(values.len() / 50).max(2);
    let mut edges = sorted.clone();
    edges.dedup();
    if edges.len() > limit {
        edges = (0..limit).map(|i| sorted[i * sorted.len() / limit]).collect();
        edges.dedup();
    }
    let place = |value: &f64| edges.partition_point(|e| e <= value).saturating_sub(1) as u32;
    Bins { of: values.iter().map(place).collect(), count: edges.len() }
}

fn factors(reporter: &Reporter<'_>, beliefs: &[Beliefs]) -> Vec<Factor> {
    let module = &reporter.session.program.module;
    let mut found: BTreeMap<Group, (bool, Vec<Option<f64>>)> = BTreeMap::new();
    for (world, own) in beliefs.iter().enumerate() {
        let mut seen: BTreeMap<Group, u64> = BTreeMap::new();
        for belief in own {
            let (several, values) =
                found.entry(belief.group).or_insert_with(|| (false, vec![None; beliefs.len()]));
            *several |=
                seen.insert(belief.group, belief.address).is_some_and(|a| a != belief.address);
            values[world] = Some(belief.value);
        }
    }
    let trace = reporter.session.compiled.trace(&reporter.root.id);
    let describe = |(group, (several, values)): (Group, (bool, Vec<Option<f64>>))| {
        let (name, site) = match group {
            Group::Latent(id) => {
                let id = module.latents[id.index()].id.clone();
                (id.clone(), id)
            }
            Group::Believe(site) => {
                let site = module.sites[site.index()].clone();
                (site.clone(), site)
            }
            Group::Part(site, part) => {
                let site = module.sites[site.index()].clone();
                (format!("{site}.{part}"), site)
            }
            Group::Prior(axis) => {
                let ops = module.codes.iter().flat_map(|c| &c.ops);
                let site = ops.filter_map(|op| match op {
                    Op::Prior(own, _, site) if *own == axis => Some(site.index()),
                    _ => None,
                });
                let site = site.map(|s| module.sites[s].clone()).next().unwrap_or_default();
                (module.axes[axis.index()].id.clone(), site)
            }
        };
        let nodes = trace.iter().flat_map(|t| &t.nodes);
        let sources = nodes.filter(|n| n.believe && n.site == site).flat_map(|n| &n.sources);
        let mut sources: Vec<SourceId> = sources.copied().collect();
        sources.sort();
        sources.dedup();
        let drawn: Option<Vec<f64>> = values.into_iter().collect();
        let bins = match drawn {
            _ if several => Err(SEVERAL),
            Some(values) => Ok(bins(&values)),
            None => Err(ABSENT),
        };
        Factor { name, sources, part: matches!(group, Group::Part(..)), bins }
    };
    found.into_iter().map(describe).collect()
}

/// Share of an outcome's variance that each hidden input explains by itself.
pub fn outcome(
    reporter: &mut Reporter<'_>,
    rows: &Rows<'_>,
    beliefs: &[Beliefs],
    stratum: &[String],
    policy: Option<String>,
    bounded: bool,
) {
    let of = if bounded { "completion" } else { "the outcome" };
    let ledger = &reporter.session.program.module.sources;
    let mut found = Vec::new();
    for factor in factors(reporter, beliefs) {
        let value =
            factor.bins.as_ref().map(|b| explained(b, rows.weights, rows.scores[rows.best]));
        let method = match &value {
            Ok(_) => {
                format!("held-out explained variance of {of}, binned regression on one input")
            }
            Err(why) => format!("unavailable: {why}"),
        };
        let value = value.ok();
        found.push(Variance {
            root: reporter.root.id.clone(),
            stratum: stratum.to_vec(),
            policy: policy.clone(),
            sources: factor.sources.iter().map(|s| ledger[s.index()].id.clone()).collect(),
            group: factor.name,
            estimate: value.map(|v| v.0),
            se: value.map(|v| v.1),
            method,
        });
    }
    reporter.found.variance.append(&mut found);
}

/// Mean and spread over folds of the squared error that knowing the bin saves.
fn explained(bins: &Bins, weights: &[f64], scores: &[f64]) -> (f64, f64) {
    let table = sums(bins, weights, &[scores], None);
    let mut folds = Vec::new();
    for fold in 0..FOLDS {
        let (mut mass, mut sum) = (0.0, 0.0);
        let mut means = Vec::new();
        for bin in 0..bins.count {
            let others = (0..FOLDS).filter(|f| *f != fold);
            let (m, s) = others
                .fold((0.0, 0.0), |(m, s), f| (m + table.mass[f][bin], s + table.sums[f][bin]));
            mass += m;
            sum += s;
            means.push((m > 0.0).then(|| s / m));
        }
        let whole = if mass > 0.0 { sum / mass } else { 0.0 };
        let (mut saved, mut held) = (0.0, 0.0);
        for row in (fold..scores.len()).step_by(FOLDS) {
            let guess = means[bins.of[row] as usize].unwrap_or(whole);
            let (before, after) = (scores[row] - whole, scores[row] - guess);
            saved += weights[row] * (before * before - after * after);
            held += weights[row];
        }
        folds.push(if held > 0.0 { saved / held } else { 0.0 });
    }
    let (mean, se) = mean_error(&[1.0; FOLDS], &folds);
    (mean, se.unwrap_or(0.0))
}

struct Sums {
    /// By fold and bin.
    mass: Vec<Vec<f64>>,
    /// By fold, then bin and candidate.
    sums: Vec<Vec<f64>>,
}

fn sums(bins: &Bins, weights: &[f64], scores: &[&[f64]], counts: Option<&[u32]>) -> Sums {
    let width = scores.len();
    let mut table = Sums {
        mass: vec![vec![0.0; bins.count]; FOLDS],
        sums: vec![vec![0.0; bins.count * width]; FOLDS],
    };
    for (row, bin) in bins.of.iter().enumerate() {
        let weight = weights[row] * counts.map_or(1.0, |c| f64::from(c[row]));
        if weight == 0.0 {
            continue;
        }
        let (fold, bin) = (row % FOLDS, *bin as usize);
        table.mass[fold][bin] += weight;
        for (cell, scores) in table.sums[fold][bin * width..].iter_mut().zip(scores) {
            *cell += weight * scores[row];
        }
    }
    table
}

/// Gain in realized utility on held-out worlds from choosing within each bin,
/// over one choice for all. Negative values are sampling error.
fn gain(bins: &Bins, weights: &[f64], scores: &[&[f64]], counts: Option<&[u32]>) -> f64 {
    let width = scores.len();
    let table = sums(bins, weights, scores, counts);
    let total: f64 = table.mass.iter().flatten().sum();
    let mut gained = 0.0;
    for fold in 0..FOLDS {
        let mut train = vec![0.0; bins.count * width];
        for (_, other) in table.sums.iter().enumerate().filter(|(f, _)| *f != fold) {
            train.iter_mut().zip(other).for_each(|(t, v)| *t += v);
        }
        let mut whole = vec![0.0; width];
        for (cell, value) in train.iter().enumerate() {
            whole[cell % width] += value;
        }
        let base = top(&whole, 0);
        for bin in 0..bins.count {
            let row = bin * width..(bin + 1) * width;
            let pick = top(&train[row.clone()], base);
            let held = &table.sums[fold][row];
            gained += held[pick] - held[base];
        }
    }
    if total > 0.0 { gained / total } else { 0.0 }
}

/// The largest entry. `favorite` wins ties.
fn top(values: &[f64], favorite: usize) -> usize {
    let better = |best: usize, k: usize| if values[k] > values[best] { k } else { best };
    (0..values.len()).fold(favorite, better)
}

/// Attribution, information value and sensitivity for a ranking.
pub fn study(
    reporter: &mut Reporter<'_>,
    study: &Study,
    code: omen_mir::CodeId,
    cell: &Scenario,
    stratum: &[String],
) -> Run<()> {
    let laws = &*study.laws;
    let module = &reporter.session.program.module;
    let comparison = &module.comparisons[laws.comparison.index()];
    let unit = module.types[comparison.outcome.index()].schema.clone();
    let best = study.certified().ok().and_then(|all| {
        let first = *all.first()?;
        Some((first, choice(study, all)))
    });
    if let Some((first, _)) = &best {
        for index in 0..laws.cells.len() {
            let Some(weights) = reporter.engine.weights(laws, index, *first)? else { continue };
            let own = reporter.engine.stratum(&laws.cells[index]);
            let (weights, scores) = (weights.real(), laws.values(index, *first).real());
            let rows = Rows { weights: &weights, scores: &[&scores], best: 0 };
            let policy = Some(laws.candidates[*first].label.clone());
            outcome(reporter, &rows, &laws.tables[index].beliefs, &own, policy, false);
        }
    }
    let factors = factors(reporter, &laws.tables[0].beliefs);
    let usable = best.is_some()
        && study.rule == Rank::ExpectedUtility
        && laws.theory != Theory::Edt
        && laws.cells.len() == 1
        && laws.paired(0)
        && laws.candidates.len() <= 256;
    let mut rows = Vec::new();
    if usable {
        let first = best.as_ref().map_or(0, |b| b.0);
        rows = evpi(reporter, laws, first, &factors, stratum, &unit);
    } else {
        for factor in &factors {
            let mut row = blank(reporter, stratum, factor_name(reporter, factor), &unit);
            row.reason = Some(factor.bins.as_ref().err().copied().unwrap_or(NO_STUDY).into());
            rows.push(row);
        }
    }
    let best = best.map(|b| b.1);
    rows.extend(sweeps(reporter, &factors, code, cell, stratum, &unit, best.as_ref()));
    reporter.found.leverage.append(&mut rows);
    Ok(())
}

/// What each input is worth to know before choosing, most valuable first.
fn evpi(
    reporter: &Reporter<'_>,
    laws: &Laws,
    best: usize,
    factors: &[Factor],
    stratum: &[String],
    unit: &str,
) -> Vec<Leverage> {
    let weights = laws.tables[0].weights[0].real();
    let scores: Vec<Vec<f64>> =
        (0..laws.candidates.len()).map(|k| laws.values(0, k).real()).collect();
    let scores: Vec<&[f64]> = scores.iter().map(Vec::as_slice).collect();
    let known: Vec<&Bins> = factors.iter().filter_map(|f| f.bins.as_ref().ok()).collect();
    let (seed, name) = (reporter.engine.inputs.seed, format!("{}/evpi", reporter.root.id));
    let worlds = weights.len() as u64;
    let replicate = |index: usize| {
        let counts = counts(seed, &name, index, worlds);
        known.iter().map(|b| gain(b, &weights, &scores, Some(&counts))).collect::<Vec<_>>()
    };
    let draws: Vec<Vec<f64>> =
        parallel(if known.is_empty() { 0 } else { REPLICATES }, REPLICATE_GRAIN, |from, to| {
            (from..to).map(replicate).collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect();
    let total: f64 = weights.iter().sum();
    let mean = mean_error(&weights, scores[best]).0;
    let square = weights.iter().zip(scores[best]).map(|(w, y)| w * (y - mean).powi(2));
    let material = MATERIAL * (square.sum::<f64>() / total).sqrt();
    let mut position = 0;
    let mut rows = Vec::new();
    for factor in factors {
        let mut row = blank(reporter, stratum, factor_name(reporter, factor), unit);
        match &factor.bins {
            Ok(bins) => {
                let (lower, upper) = interval(draws.iter().map(|d| d[position]).collect(), 0.05);
                position += 1;
                row.evpi = Some(gain(bins, &weights, &scores, None));
                (row.lower, row.upper) = (Some(lower), Some(upper));
                row.action = if lower > 0.0 {
                    "Research"
                } else if upper < material || upper == 0.0 {
                    "Ignore"
                } else {
                    "Unresolved"
                }
                .into();
            }
            Err(why) => row.reason = Some((*why).into()),
        }
        rows.push(row);
    }
    rows.sort_by(|a, b| b.evpi.unwrap_or(f64::MIN).total_cmp(&a.evpi.unwrap_or(f64::MIN)));
    let research = rows.iter_mut().filter(|r| r.action == "Research");
    research.zip(1..).for_each(|(row, rank)| row.rank = Some(rank));
    rows
}

/// Leverage rows for a report that ranks nothing.
pub fn unresolved(reporter: &mut Reporter<'_>, stratum: &[String], beliefs: &[Beliefs]) {
    let factors = factors(reporter, beliefs);
    let found = &reporter.found;
    let over_time = found.trajectories.last().map(|t| &t.unit);
    let unit = over_time.or(found.outcomes.last().map(|o| &o.unit)).cloned().unwrap_or_default();
    let mut rows = Vec::new();
    for factor in &factors {
        let mut row = blank(reporter, stratum, factor_name(reporter, factor), &unit);
        row.reason = Some(UNRANKED.into());
        rows.push(row);
    }
    for id in constants(reporter, &factors) {
        let mut row = blank(reporter, stratum, ledger(reporter, id), &unit);
        row.sweep = Some(skipped(UNRANKED));
        rows.push(row);
    }
    reporter.found.leverage.extend(rows);
}

fn ledger(reporter: &Reporter<'_>, id: SourceId) -> String {
    reporter.session.program.module.sources[id.index()].id.clone()
}

/// An input with one source goes by that source.
fn factor_name(reporter: &Reporter<'_>, factor: &Factor) -> String {
    match factor.sources.as_slice() {
        [only] if !factor.part => ledger(reporter, *only),
        _ => factor.name.clone(),
    }
}

fn blank(reporter: &Reporter<'_>, stratum: &[String], source: String, unit: &str) -> Leverage {
    Leverage {
        root: reporter.root.id.clone(),
        stratum: stratum.to_vec(),
        source,
        rank: None,
        action: "Unresolved".into(),
        evpi: None,
        lower: None,
        upper: None,
        unit: unit.into(),
        flips: Vec::new(),
        reason: None,
        sweep: None,
    }
}

/// Guesses and preferences behind the root that no hidden input stands for.
fn constants(reporter: &Reporter<'_>, factors: &[Factor]) -> Vec<SourceId> {
    let sources = &reporter.session.program.module.sources;
    let trace = reporter.session.compiled.trace(&reporter.root.id);
    let covered = |id: &SourceId| factors.iter().any(|f| !f.part && f.sources.as_slice() == [*id]);
    let judged = |id: &SourceId| {
        matches!(sources[id.index()].kind, SourceKind::Guess | SourceKind::Preference)
    };
    let all = trace.into_iter().flat_map(|t| t.sources);
    all.filter(judged).filter(|id| !covered(id)).collect()
}

/// The positions of the best candidates and their labels. A sweep may move a
/// label, so only positions are compared.
type Choice = (Vec<usize>, String);

fn choice(study: &Study, best: &[usize]) -> Choice {
    let labels: Vec<&str> = best.iter().map(|k| study.laws.candidates[*k].label.as_str()).collect();
    (best.to_vec(), labels.join(" or "))
}

/// The best candidates with a constant multiplied by a factor, or the code of
/// the diagnostic that stopped that run.
type Choose<'a> = dyn Fn(Rational) -> Result<Choice, String> + 'a;

/// Moves each constant between half and twice its value and finds where the
/// best candidates change.
fn sweeps(
    reporter: &Reporter<'_>,
    factors: &[Factor],
    code: omen_mir::CodeId,
    cell: &Scenario,
    stratum: &[String],
    unit: &str,
    best: Option<&Choice>,
) -> Vec<Leverage> {
    let session = reporter.session;
    let worlds = session.settings.worlds.min(SWEEP_WORLDS);
    let constants = constants(reporter, factors);
    let mut jobs = Vec::new();
    let mut rows = Vec::new();
    for (index, id) in constants.into_iter().enumerate() {
        let mut row = blank(reporter, stratum, ledger(reporter, id), unit);
        let reason = if session.settings.no_sweeps {
            Some("disabled by request")
        } else if index >= SWEEPS {
            Some("over the 32-constant cap")
        } else if let Some(constant) =
            session.compiled.constant(id).filter(|c| c.value != Rational::ZERO)
        {
            if best.is_some() {
                jobs.push((index, id, constant));
                None
            } else {
                Some("the run certifies no best action")
            }
        } else {
            Some("not a constant with multiples")
        };
        row.sweep = reason.map(skipped);
        rows.push(row);
    }
    if jobs.is_empty() {
        return rows;
    }
    let run = |scales: Scales| -> Result<Choice, String> {
        let shared = reporter.engine.shared.for_sweep();
        let engine = Engine::new(&session.program, &session.inputs, worlds, &shared)
            .with(reporter.engine.means);
        let fault = |fault: Box<omen_vm::Fault>| fault.code.as_str().to_string();
        let (value, _) = engine.once(code, cell, &scales).map_err(fault)?;
        let value = reporter.inner(value, cell).ok_or_else(|| "E-INTERNAL".to_string())?;
        let study = Study::read(&value).map_err(fault)?;
        let best = study.certified().map_err(fault)?;
        Ok(choice(&study, best))
    };
    let best = best.expect("only a certified choice has sweep jobs");
    let baseline = run(no_scales());
    // Each direction starts at its own factor and advances independently.
    // Keep the lower path first even if the upper path completes first.
    let steady = baseline.as_ref().is_ok_and(|other| other.0 == best.0);
    let count = if steady { 2 * jobs.len() } else { 0 };
    let paths = parallel(count, 1, |from, to| {
        (from..to)
            .map(|n| {
                let (_, id, constant) = &jobs[n / 2];
                let moved = |factor| run(Arc::from([(*id, factor)]));
                flips(constant, best, &moved, n % 2..n % 2 + 1)
            })
            .collect::<Vec<_>>()
    });
    let mut paths = paths.into_iter().flatten();
    for (index, id, _) in jobs {
        let (found, flips) = sweep(best, &baseline, || {
            let mut low = paths.next().expect("lower path");
            let high = paths.next().expect("upper path");
            low.flips.extend(high.flips);
            low.flips.sort_by(|a, b| a.lo.total_cmp(&b.lo));
            low.range = (low.range.0.min(high.range.0), low.range.1.max(high.range.1));
            low.failed = low.failed.or(high.failed);
            low
        });
        let row = &mut rows[index];
        row.sweep = Some(Sweep { worlds, ..found });
        row.flips = flips;
        if session.program.module.sources[id.index()].kind == SourceKind::Preference
            && !row.flips.is_empty()
        {
            row.action = "Reflect".into();
        }
    }
    rows
}

fn skipped(reason: &str) -> Sweep {
    let status = "skipped".into();
    Sweep { status, lo: None, hi: None, worlds: 0, reason: Some(reason.into()) }
}

/// What one constant's sweep amounts to. `worlds` is left for the caller.
fn sweep(
    best: &Choice,
    baseline: &Result<Choice, String>,
    run: impl FnOnce() -> Swept,
) -> (Sweep, Vec<Flip>) {
    let untested = |status: &str, reason: String| {
        let (status, reason) = (status.into(), Some(reason));
        (Sweep { status, lo: None, hi: None, worlds: 0, reason }, Vec::new())
    };
    match baseline {
        Err(code) => return untested("failed", code.clone()),
        Ok(other) if other.0 != best.0 => {
            let reason = format!("the smaller sample prefers {}", other.1);
            return untested("disagreed", reason);
        }
        Ok(_) => {}
    }
    let found = run();
    let status = match &found.failed {
        Some(_) => "failed",
        None if found.flips.is_empty() => "stable",
        None => "flips",
    };
    let (lo, hi) = (Some(found.range.0), Some(found.range.1));
    let sweep = Sweep { status: status.into(), lo, hi, worlds: 0, reason: found.failed };
    (sweep, found.flips)
}

struct Swept {
    flips: Vec<Flip>,
    /// The least and greatest factor that ran.
    range: (f64, f64),
    /// The code of the first run that stopped.
    failed: Option<String>,
}

/// Factors that would take the constant out of its limits, such as a probability
/// past 1 or a persistence that reaches it, are not tried.
fn flips(
    constant: &Constant,
    best: &Choice,
    choose: &Choose<'_>,
    paths: std::ops::Range<usize>,
) -> Swept {
    let Constant { value, schema, limits } = constant;
    let value = *value;
    let ratio = |n: i64, d: i128| Rational::new(i128::from(n), d);
    let whole = schema == "Int";
    let point = |factor: Rational| -> Option<Rational> {
        let moved = value.mul(factor)?;
        if whole && !moved.is_integer() {
            let near = Rational::int(moved.to_f64().round() as i64);
            return near.div(value).filter(|_| limits.contains(near));
        }
        limits.contains(moved).then_some(factor)
    };
    let (mut found, mut range, mut failed) = (Vec::new(), (1.0f64, 1.0f64), None);
    let mut at = |factor: Rational| match choose(factor) {
        Ok(choice) => {
            range = (range.0.min(factor.to_f64()), range.1.max(factor.to_f64()));
            Some(choice)
        }
        Err(code) => {
            failed.get_or_insert(code);
            None
        }
    };
    let directions = [[ratio(4, 5), ratio(1, 2)], [ratio(5, 4), ratio(2, 1)]];
    for &path in &directions[paths] {
        let mut near = Rational::ONE;
        for factor in path.into_iter().flatten().filter_map(point) {
            let Some(other) = at(factor) else { break };
            if other.0 == best.0 {
                near = factor;
                continue;
            }
            // Any point between the two ends keeps a change inside the bracket.
            let (mut far, mut there) = (factor, other);
            for _ in 0..4 {
                let middle = near.add(far).and_then(|s| s.div(Rational::int(2))).and_then(point);
                let Some(middle) = middle.filter(|m| *m != near && *m != far) else { break };
                let Some(choice) = at(middle) else { break };
                if choice.0 == best.0 {
                    near = middle;
                } else {
                    (far, there) = (middle, choice);
                }
            }
            let ends = [near, far].map(|f| f.to_f64() * value.to_f64());
            found.push(Flip {
                a: best.1.clone(),
                b: there.1,
                lo: ends[0].min(ends[1]),
                hi: ends[0].max(ends[1]),
                unit: schema.clone(),
                value: value.to_f64(),
            });
            break;
        }
    }
    found.sort_by(|a, b| a.lo.total_cmp(&b.lo));
    Swept { flips: found, range, failed }
}

/// Percentile bounds that leave `outside` of the draws out.
pub fn interval(mut draws: Vec<f64>, outside: f64) -> (f64, f64) {
    draws.sort_by(f64::total_cmp);
    let last = draws.len().saturating_sub(1);
    let at = |p: f64| draws.get(((p * draws.len() as f64).floor() as usize).min(last));
    let upper = at(1.0 - outside / 2.0);
    (at(outside / 2.0).copied().unwrap_or(f64::NAN), upper.copied().unwrap_or(f64::NAN))
}

/// Share of the variance of `y` that `x` explains, over worlds with both.
pub fn explains(x: &[f64], y: &[f64], weights: &[f64]) -> f64 {
    explained(&bins(x), weights, y).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bins_follow_values() {
        let few = bins(&[1.0, 0.0, 1.0, 1.0]);
        assert_eq!((few.of, few.count), (vec![1, 0, 1, 1], 2));
        let many: Vec<f64> = (0..3200).map(f64::from).collect();
        let many = bins(&many);
        assert_eq!(many.count, 32);
        assert_eq!((many.of[0], many.of[99], many.of[100], many.of[3199]), (0, 0, 1, 31));
    }

    #[test]
    fn a_decisive_input_has_value_and_noise_has_none() {
        // The sign of `x` decides which of two actions wins 1.
        let n = 5000;
        let x: Vec<f64> = (0..n).map(|i| f64::from(i * 7919 % n) - 2499.5).collect();
        let wins =
            |sign: f64| x.iter().map(|v| f64::from(u8::from(v * sign > 0.0))).collect::<Vec<_>>();
        let (a, b) = (wins(1.0), wins(-1.0));
        let weights = vec![1.0; n as usize];
        let value = gain(&bins(&x), &weights, &[&a, &b], None);
        assert!((value - 0.5).abs() < 0.02, "{value}");
        let noise: Vec<f64> = (0..n).map(|i| f64::from(i % 11)).collect();
        assert!(gain(&bins(&noise), &weights, &[&a, &b], None).abs() < 0.05);
        assert!((explains(&x, &a, &weights) - 0.25).abs() < 0.01);
    }

    #[test]
    fn intervals_are_percentiles() {
        let draws: Vec<f64> = (0..1000).rev().map(f64::from).collect();
        assert_eq!(interval(draws, 0.05), (25.0, 975.0));
    }

    fn ten(schema: &str) -> Constant {
        let limits = omen_types::Interval::default();
        Constant { value: Rational::int(10), schema: schema.into(), limits }
    }

    fn pick(past: bool) -> Choice {
        (vec![usize::from(past)], if past { "b" } else { "a" }.to_string())
    }

    #[test]
    fn flips_bracket_the_change() {
        // The choice changes at a value of 13.
        let choose = |factor: Rational| Ok(pick(factor.to_f64() * 10.0 > 13.0));
        let found = flips(&ten("Rat"), &pick(false), &choose, 0..2);
        let [flip] = found.flips.as_slice() else { panic!("{:?}", found.flips) };
        assert!(flip.lo <= 13.0 && 13.0 < flip.hi && flip.hi - flip.lo < 0.5, "{flip:?}");
        let found = flips(&ten("Int"), &pick(false), &choose, 0..2);
        assert_eq!((found.flips[0].lo, found.flips[0].hi), (13.0, 14.0));
    }

    #[test]
    fn an_untested_constant_says_why() {
        let ten = ten("Rat");
        let same = |_| Ok(pick(false));
        let run = |baseline: Result<Choice, String>, choose: &Choose<'_>| {
            let (found, _) =
                sweep(&pick(false), &baseline, || flips(&ten, &pick(false), choose, 0..2));
            (found.status, found.reason, found.lo, found.hi)
        };
        let stable = ("stable".to_string(), None, Some(0.5), Some(2.0));
        assert_eq!(run(Ok(pick(false)), &same), stable);
        let (status, reason, ..) = run(Ok(pick(true)), &same);
        assert_eq!(
            (&*status, reason.as_deref()),
            ("disagreed", Some("the smaller sample prefers b"))
        );
        // A run that stops keeps what the others found.
        let broken = |factor: Rational| match factor.to_f64() {
            f if f > 1.0 => Err("E-NUMERIC".to_string()),
            f => Ok(pick(f < 0.7)),
        };
        let (found, flips) =
            sweep(&pick(false), &Ok(pick(false)), || flips(&ten, &pick(false), &broken, 0..2));
        assert_eq!((&*found.status, found.reason.as_deref()), ("failed", Some("E-NUMERIC")));
        assert_eq!((flips.len(), found.hi), (1, Some(1.0)));
    }
}
