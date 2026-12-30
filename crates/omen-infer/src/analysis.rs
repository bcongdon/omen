//! What drives an outcome, and what would be worth learning.
//!
//! One simulation serves every question here. Hidden inputs are cut into bins,
//! rules are chosen on four fifths of the worlds and valued on the rest.

use crate::calc::mean_error;
use crate::compare::Study;
use crate::engine::{Beliefs, Engine, REPLICATE_GRAIN, Scenario, Shared, parallel};
use crate::report::{Flip, Leverage, Variance};
use crate::run::{Reporter, counts, no_scales};
use omen_mir::{Op, Rank, SourceId, SourceKind, Theory};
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
    /// `None` when a world draws it more than once.
    bins: Option<Bins>,
}

struct Bins {
    of: Vec<u32>,
    count: usize,
}

/// Cuts values into groups of equal size, or one per distinct value when there
/// are few. Worlds that never drew the input share the last bin.
fn bins(values: &[Option<f64>]) -> Bins {
    let mut sorted: Vec<f64> = values.iter().flatten().copied().collect();
    sorted.sort_by(f64::total_cmp);
    let limit = BINS.min(values.len() / 50).max(2);
    let mut edges = sorted.clone();
    edges.dedup();
    if edges.len() > limit {
        edges = (0..limit).map(|i| sorted[i * sorted.len() / limit]).collect();
        edges.dedup();
    }
    let place = |value: &Option<f64>| match value {
        Some(value) => edges.partition_point(|e| e <= value).saturating_sub(1) as u32,
        None => edges.len() as u32,
    };
    Bins { of: values.iter().map(place).collect(), count: edges.len() + 1 }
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
        Factor { name, sources, bins: (!several).then(|| bins(&values)) }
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
        let method = match value {
            Some(_) => {
                format!("held-out explained variance of {of}, binned regression on one input")
            }
            None => "unavailable: several draws per world".to_string(),
        };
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
    let Some(best) = study.best.first().copied() else { return Ok(()) };
    for index in 0..laws.cells.len() {
        let Some(weights) = reporter.engine.weights(laws, index, best)? else { continue };
        let own = reporter.engine.stratum(&laws.cells[index]);
        let (weights, scores) = (weights.real(), laws.values(index, best).real());
        let rows = Rows { weights: &weights, scores: &[&scores], best: 0 };
        let policy = Some(laws.candidates[best].label.clone());
        outcome(reporter, &rows, &laws.tables[index].beliefs, &own, policy, false);
    }
    let factors = factors(reporter, &laws.tables[0].beliefs);
    let usable = study.rule == Rank::ExpectedUtility
        && laws.theory != Theory::Edt
        && laws.cells.len() == 1
        && laws.paired(0)
        && laws.candidates.len() <= 256;
    let mut rows = Vec::new();
    if usable {
        let weights = laws.tables[0].weights[0].real();
        let scores: Vec<Vec<f64>> =
            (0..laws.candidates.len()).map(|k| laws.values(0, k).real()).collect();
        let scores: Vec<&[f64]> = scores.iter().map(Vec::as_slice).collect();
        let known: Vec<&Bins> = factors.iter().filter_map(|f| f.bins.as_ref()).collect();
        let (seed, name) = (reporter.engine.inputs.seed, format!("{}/evpi", reporter.root.id));
        let worlds = weights.len() as u64;
        let replicate = |index: usize| {
            let counts = counts(seed, &name, index, worlds);
            known.iter().map(|b| gain(b, &weights, &scores, Some(&counts))).collect::<Vec<_>>()
        };
        let draws: Vec<Vec<f64>> = parallel(REPLICATES, REPLICATE_GRAIN, |from, to| {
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
        for factor in &factors {
            let mut row = blank(reporter, stratum, factor_name(reporter, factor), &unit);
            if let Some(bins) = &factor.bins {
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
            rows.push(row);
        }
        rows.sort_by(|a, b| b.evpi.unwrap_or(f64::MIN).total_cmp(&a.evpi.unwrap_or(f64::MIN)));
        let research = rows.iter_mut().filter(|r| r.action == "Research");
        research.zip(1..).for_each(|(row, rank)| row.rank = Some(rank));
    } else {
        for factor in &factors {
            rows.push(blank(reporter, stratum, factor_name(reporter, factor), &unit));
        }
    }
    let label = (best, laws.candidates[best].label.clone());
    rows.extend(sweeps(reporter, &factors, code, cell, stratum, &unit, &label));
    reporter.found.leverage.append(&mut rows);
    Ok(())
}

/// Leverage rows for a report that ranks nothing.
pub fn unresolved(reporter: &mut Reporter<'_>, stratum: &[String], beliefs: &[Beliefs]) {
    let factors = factors(reporter, beliefs);
    let unit = reporter.found.outcomes.last().map(|o| o.unit.clone()).unwrap_or_default();
    let names = factors.iter().map(|f| factor_name(reporter, f));
    let names: Vec<String> = names
        .chain(constants(reporter, &factors).into_iter().map(|id| ledger(reporter, id)))
        .collect();
    let rows =
        names.into_iter().map(|name| blank(reporter, stratum, name, &unit)).collect::<Vec<_>>();
    reporter.found.leverage.extend(rows);
}

fn ledger(reporter: &Reporter<'_>, id: SourceId) -> String {
    reporter.session.program.module.sources[id.index()].id.clone()
}

/// An input with one source goes by that source.
fn factor_name(reporter: &Reporter<'_>, factor: &Factor) -> String {
    match factor.sources.as_slice() {
        [only] => ledger(reporter, *only),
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
    }
}

/// Guesses and preferences behind the root that no hidden input stands for.
fn constants(reporter: &Reporter<'_>, factors: &[Factor]) -> Vec<SourceId> {
    let sources = &reporter.session.program.module.sources;
    let trace = reporter.session.compiled.trace(&reporter.root.id);
    let covered = |id: &SourceId| factors.iter().any(|f| f.sources.as_slice() == [*id]);
    let judged = |id: &SourceId| {
        matches!(sources[id.index()].kind, SourceKind::Guess | SourceKind::Preference)
    };
    let all = trace.into_iter().flat_map(|t| t.sources);
    all.filter(judged).filter(|id| !covered(id)).collect()
}

/// Position and label of a candidate. A sweep may move the label itself.
type Choice = (usize, String);

/// Moves each constant between half and twice its value and finds where the
/// best candidate changes.
fn sweeps(
    reporter: &Reporter<'_>,
    factors: &[Factor],
    code: omen_mir::CodeId,
    cell: &Scenario,
    stratum: &[String],
    unit: &str,
    best: &Choice,
) -> Vec<Leverage> {
    let session = reporter.session;
    let worlds = session.settings.worlds.min(SWEEP_WORLDS);
    let choose = |source: SourceId, factor: Rational| -> Option<Choice> {
        let shared = Shared::default();
        let engine = Engine::new(&session.program, &session.inputs, worlds, &shared);
        let scales: Scales = match factor == Rational::ONE {
            true => no_scales(),
            false => Arc::from([(source, factor)]),
        };
        let (value, _) = engine.once(code, cell, &scales).ok()?;
        let study = Study::read(&reporter.inner(value, cell)?).ok()?;
        let first = *study.certified().ok()?.first()?;
        Some((first, study.laws.candidates[first].label.clone()))
    };
    let constants = constants(reporter, factors);
    // A smaller sample may already disagree, and then its flips mean nothing.
    let steady =
        constants.first().is_some_and(|first| choose(*first, Rational::ONE).as_ref() == Some(best));
    let mut rows = Vec::new();
    for (index, id) in constants.into_iter().enumerate() {
        let mut row = blank(reporter, stratum, ledger(reporter, id), unit);
        if steady
            && index < SWEEPS
            && let Some((value, schema)) = session.compiled.constant(id)
        {
            row.flips = flips(value, &schema, best, &|factor| choose(id, factor));
            let reflect = session.program.module.sources[id.index()].kind == SourceKind::Preference;
            if reflect && !row.flips.is_empty() {
                row.action = "Reflect".into();
            }
        }
        rows.push(row);
    }
    rows
}

fn flips(
    value: Rational,
    schema: &str,
    best: &Choice,
    choose: &dyn Fn(Rational) -> Option<Choice>,
) -> Vec<Flip> {
    let ratio = |n: i64, d: i128| Rational::new(i128::from(n), d);
    let whole = schema == "Int";
    let point = |factor: Rational| -> Option<Rational> {
        let moved = value.mul(factor)?;
        if whole && !moved.is_integer() {
            return Rational::int(moved.to_f64().round() as i64).div(value);
        }
        let probability = schema.starts_with("Prob");
        (!probability || (moved >= Rational::ZERO && moved <= Rational::ONE)).then_some(factor)
    };
    let mut found = Vec::new();
    if value == Rational::ZERO {
        return found;
    }
    for path in [[ratio(4, 5), ratio(1, 2)], [ratio(5, 4), ratio(2, 1)]] {
        let mut near = Rational::ONE;
        for factor in path.into_iter().flatten().filter_map(point) {
            let Some(other) = choose(factor) else { break };
            if other.0 == best.0 {
                near = factor;
                continue;
            }
            // Any point between the two ends keeps a change inside the bracket.
            let (mut far, mut there) = (factor, other);
            for _ in 0..4 {
                let middle = near.add(far).and_then(|s| s.div(Rational::int(2))).and_then(point);
                let Some(middle) = middle.filter(|m| *m != near && *m != far) else { break };
                let Some(choice) = choose(middle) else { break };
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
                unit: schema.into(),
            });
            break;
        }
    }
    found.sort_by(|a, b| a.lo.total_cmp(&b.lo));
    found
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
    let x: Vec<Option<f64>> = x.iter().map(|v| Some(*v)).collect();
    explained(&bins(&x), weights, y).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bins_follow_values() {
        let values = |all: &[f64]| all.iter().map(|v| Some(*v)).collect::<Vec<_>>();
        let few = bins(&values(&[1.0, 0.0, 1.0, 1.0]));
        assert_eq!((few.of, few.count), (vec![1, 0, 1, 1], 3));
        let many: Vec<f64> = (0..3200).map(f64::from).collect();
        let many = bins(&values(&many));
        assert_eq!(many.count, 33);
        assert_eq!((many.of[0], many.of[99], many.of[100], many.of[3199]), (0, 0, 1, 31));
        assert_eq!(bins(&[None, Some(2.0)]).of, [1, 0]);
    }

    #[test]
    fn a_decisive_input_has_value_and_noise_has_none() {
        // The sign of `x` decides which of two actions wins 1.
        let n = 5000;
        let x: Vec<Option<f64>> = (0..n).map(|i| Some(f64::from(i * 7919 % n) - 2499.5)).collect();
        let wins = |sign: f64| {
            x.iter().map(|v| f64::from(u8::from(v.unwrap() * sign > 0.0))).collect::<Vec<_>>()
        };
        let (a, b) = (wins(1.0), wins(-1.0));
        let weights = vec![1.0; n as usize];
        let value = gain(&bins(&x), &weights, &[&a, &b], None);
        assert!((value - 0.5).abs() < 0.02, "{value}");
        let noise: Vec<Option<f64>> = (0..n).map(|i| Some(f64::from(i % 11))).collect();
        assert!(gain(&bins(&noise), &weights, &[&a, &b], None).abs() < 0.05);
        let all: Vec<f64> = x.iter().map(|v| v.unwrap()).collect();
        assert!((explains(&all, &a, &weights) - 0.25).abs() < 0.01);
    }

    #[test]
    fn intervals_are_percentiles() {
        let draws: Vec<f64> = (0..1000).rev().map(f64::from).collect();
        assert_eq!(interval(draws, 0.05), (25.0, 975.0));
    }

    #[test]
    fn flips_bracket_the_change() {
        // The choice changes at a value of 13.
        let choose = |factor: Rational| {
            let past = factor.to_f64() * 10.0 > 13.0;
            Some((usize::from(past), if past { "b" } else { "a" }.to_string()))
        };
        let best = (0, "a".to_string());
        let found = flips(Rational::int(10), "Rat", &best, &choose);
        let [flip] = found.as_slice() else { panic!("{found:?}") };
        assert!(flip.lo <= 13.0 && 13.0 < flip.hi && flip.hi - flip.lo < 0.5, "{flip:?}");
        let found = flips(Rational::int(10), "Int", &best, &choose);
        assert_eq!((found[0].lo, found[0].hi), (13.0, 14.0));
    }
}
