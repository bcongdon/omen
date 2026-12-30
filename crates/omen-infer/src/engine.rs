//! Schedules worlds and answers questions about all of them.

use crate::calc::{Calc, Column, effective};
use crate::compare::{Laws, Study};
use crate::report::Inference;
use omen_diag::{Code, Phase};
use omen_mir::{CodeId, Law, Reducer, SiteId};
use omen_types::Rational;
use omen_vm::{
    Belief, Closure, Dist, Fault, Fit, Inputs, LEAF_LIMIT, Machine, Mode, Num, Program, Query, Run,
    Scales, Spot, Tally, Val, laws,
};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The member chosen on each axis, by axis.
pub type Scenario = Vec<Option<u32>>;

/// Something worth telling the author that does not stop a run.
#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub fault: Fault,
    pub stratum: Vec<String>,
}

/// Results shared by every question of one root, and by its replicates.
#[derive(Default)]
pub struct Shared {
    rows: Mutex<BTreeMap<String, Arc<Rows>>>,
    laws: Mutex<BTreeMap<String, Arc<Laws>>>,
    fits: Mutex<BTreeMap<String, Arc<Dist>>>,
    notes: Mutex<Notes>,
}

#[derive(Default)]
struct Notes {
    /// By site, stratum and method.
    inference: BTreeMap<(String, Vec<String>, String), Inference>,
    /// By code, site and stratum.
    warnings: BTreeMap<(Code, Option<SiteId>, Vec<String>), Warning>,
}

pub struct Engine<'p> {
    pub program: &'p Program,
    pub inputs: &'p Inputs,
    pub worlds: u64,
    pub shared: &'p Shared,
    /// How often each world counts in a bootstrap replicate.
    pub counts: Option<Arc<[u32]>>,
    /// Paired rises along the last `monotone_increasing` grid.
    pub rises: Mutex<Vec<f64>>,
    /// Values by site and world, when a graph wants them.
    pub watch: Option<Mutex<Watched>>,
}

/// What each site produced, by world.
pub type Watched = BTreeMap<Spot, Track>;

pub struct Track {
    /// Runs of one world disagreed, so no single population describes it.
    pub mixed: bool,
    pub rows: Vec<Option<Tally>>,
}

/// One weight and value per world. Correlation has a second value.
pub struct Rows {
    pub weights: Column,
    pub values: Column,
    pub others: Column,
}

/// What a population gives for one scenario cell.
pub struct Worlds<T> {
    /// Leaf probabilities under an exact root, and empty in simulation.
    pub mass: Vec<Rational>,
    pub items: Vec<T>,
    pub evidence: Evidence,
}

/// Observations met by any world.
#[derive(Clone, Debug, Default)]
pub struct Evidence {
    pub sites: Vec<SiteId>,
    /// Some factor was a number, so weights are not probabilities.
    pub scored: bool,
}

/// How to prepare each machine of a population.
#[derive(Clone, Default)]
pub struct Setup {
    pub scales: Option<Scales>,
    pub beliefs: bool,
}

/// Rows by cell, evidence, and watched values by world.
type Part<T> = (Vec<Vec<T>>, Evidence, Vec<(usize, Tally)>);

thread_local! {
    /// Set on worker threads, whose own questions stay on them.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

fn workers(worlds: usize) -> usize {
    if cfg!(target_arch = "wasm32") || BUSY.get() {
        return 1;
    }
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    cores.min(worlds.div_ceil(128)).max(1)
}

/// Splits work by index and joins results in order. The first error in index
/// order wins, so scheduling never shows.
pub fn parallel<T: Send>(count: usize, work: impl Fn(usize, usize) -> T + Sync) -> Vec<T> {
    let workers = workers(count);
    if workers == 1 {
        return vec![work(0, count)];
    }
    let size = count.div_ceil(workers);
    std::thread::scope(|scope| {
        let work = &work;
        let threads: Vec<_> = (0..count)
            .step_by(size)
            .map(|from| {
                scope.spawn(move || {
                    BUSY.set(true);
                    work(from, (from + size).min(count))
                })
            })
            .collect();
        let join = |t: std::thread::ScopedJoinHandle<'_, T>| match t.join() {
            Ok(result) => result,
            Err(panic) => std::panic::resume_unwind(panic),
        };
        threads.into_iter().map(join).collect()
    })
}

/// A panic elsewhere already ends the run, so the data behind is irrelevant.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<'p> Engine<'p> {
    pub fn new(
        program: &'p Program,
        inputs: &'p Inputs,
        worlds: u64,
        shared: &'p Shared,
    ) -> Engine<'p> {
        let rises = Mutex::default();
        Engine { program, inputs, worlds, shared, counts: None, rises, watch: None }
    }

    pub fn calc(&self) -> Calc {
        Calc(self.inputs.mode)
    }

    pub fn machine<'e>(&'e self) -> Machine<'e> {
        Machine::new(self.program, self.inputs, self)
    }

    /// Every combination of the open axes, last fastest.
    pub fn cells(&self, axes: impl IntoIterator<Item = u32>, given: &Scenario) -> Vec<Scenario> {
        let mut cells = vec![given.clone()];
        for axis in axes.into_iter().filter(|a| given[*a as usize].is_none()) {
            let members = self.program.module.axes[axis as usize].members.len() as u32;
            let choose = |cell: &Scenario, member: u32| {
                let mut next = cell.clone();
                next[axis as usize] = Some(member);
                next
            };
            cells = cells.iter().flat_map(|c| (0..members).map(move |m| choose(c, m))).collect();
        }
        cells
    }

    /// Text such as `Growth=Down` for each chosen member.
    pub fn stratum(&self, scenario: &[Option<u32>]) -> Vec<String> {
        let axes = &self.program.module.axes;
        let short = |id: &str| id.rsplit('.').next().unwrap_or(id).to_string();
        let name = |index: usize| {
            let own = short(&axes[index].id);
            let shared = axes.iter().filter(|a| short(&a.id) == own).count() > 1;
            if shared { axes[index].id.clone() } else { own }
        };
        let chosen = scenario.iter().enumerate().filter_map(|(i, m)| Some((i, (*m)?)));
        chosen.map(|(i, m)| format!("{}={}", name(i), axes[i].members[m as usize])).collect()
    }

    /// Runs `body` once per world and cell. In simulation one world visits every
    /// cell with the same draws. An exact root visits every branch of each cell.
    pub fn population<T: Send>(
        &self,
        cells: &[Scenario],
        setup: &Setup,
        body: impl Fn(&mut Machine<'_>, usize) -> Run<T> + Sync,
    ) -> Run<Vec<Worlds<T>>> {
        let prepare = || {
            let mut machine = self.machine();
            if let Some(scales) = &setup.scales {
                machine.set_scales(scales.clone());
            }
            if setup.beliefs {
                machine.keep_beliefs();
            }
            if self.watch.is_some() {
                machine.keep_watch();
            }
            machine
        };
        if self.inputs.mode == Mode::Exact {
            let mut all = Vec::new();
            for (index, cell) in cells.iter().enumerate() {
                let mut machine = prepare();
                let (mut mass, mut items) = (Vec::new(), Vec::new());
                loop {
                    if items.len() as u64 == LEAF_LIMIT {
                        let message = "An exact check has too many branches.";
                        return Err(Fault::new(Code::EBudget, Phase::Infer, message)
                            .context("limit", LEAF_LIMIT)
                            .context("usage", format!("more than {LEAF_LIMIT}")));
                    }
                    machine.enter(0);
                    machine.set_scenario(cell);
                    items.push(body(&mut machine, index)?);
                    mass.push(machine.mass());
                    if !machine.tape.advance() {
                        break;
                    }
                }
                all.push(Worlds { mass, items, evidence: evidence([&machine]) });
            }
            return Ok(all);
        }
        let parts = parallel(self.worlds as usize, |from, to| -> Run<Part<T>> {
            let mut machine = prepare();
            let mut items: Vec<Vec<T>> =
                cells.iter().map(|_| Vec::with_capacity(to - from)).collect();
            let mut watched = Vec::new();
            for world in from..to {
                machine.enter(world as i64);
                for (index, cell) in cells.iter().enumerate() {
                    machine.set_scenario(cell);
                    machine.reset();
                    let item =
                        body(&mut machine, index).map_err(|fault| fault.context("world", world))?;
                    items[index].push(item);
                }
                if self.watch.is_some() {
                    watched.extend(machine.watched().iter().map(|t| (world, *t)));
                }
            }
            Ok((items, evidence([&machine]), watched))
        });
        let mut all: Vec<Worlds<T>> = cells
            .iter()
            .map(|_| Worlds { mass: Vec::new(), items: Vec::new(), evidence: Evidence::default() })
            .collect();
        for part in parts {
            let (items, met, watched) = part?;
            self.keep(watched);
            for (worlds, items) in all.iter_mut().zip(items) {
                worlds.items.extend(items);
                worlds.evidence.scored |= met.scored;
                worlds.evidence.sites.extend(&met.sites);
                worlds.evidence.sites.sort();
                worlds.evidence.sites.dedup();
            }
        }
        Ok(all)
    }

    fn keep(&self, watched: Vec<(usize, Tally)>) {
        let Some(all) = &self.watch else { return };
        let mut all = lock(all);
        for (world, tally) in watched {
            let empty = || Track { mixed: false, rows: vec![None; self.worlds as usize] };
            let track = all.entry(tally.spot).or_insert_with(empty);
            track.mixed |= tally.mixed || track.rows[world].is_some_and(|known| known != tally);
            track.rows[world] = Some(tally);
        }
    }

    /// The weight of a row: leaf probability times observation factors.
    pub fn weigh(&self, mass: &[Rational], row: usize, factor: Num) -> Run<Num> {
        match mass.get(row) {
            Some(mass) => self.calc().mul(Num::Rat(*mass), factor),
            None => Ok(factor),
        }
    }

    // ---- notes --------------------------------------------------------

    pub fn warn(&self, fault: Fault, stratum: Vec<String>) {
        if self.counts.is_some() {
            return; // Replicates repeat what the sample already said.
        }
        let key = (fault.code, fault.site, stratum.clone());
        lock(&self.shared.notes).warnings.entry(key).or_insert(Warning { fault, stratum });
    }

    pub fn note(&self, row: Inference) {
        if self.counts.is_some() {
            return;
        }
        let key = (row.site.clone(), row.stratum.clone(), row.method.clone());
        lock(&self.shared.notes).inference.insert(key, row);
    }

    pub fn site(&self, site: SiteId) -> &str {
        &self.program.module.sites[site.index()]
    }

    /// Records how well a simulation met its observations, and warns when the
    /// estimate rests on few worlds or the evidence was very unlikely.
    pub fn assess(&self, evidence: &Evidence, weights: &[f64], stratum: Vec<String>) {
        let Some(site) = evidence.sites.first().copied() else { return };
        if self.inputs.mode == Mode::Exact {
            return;
        }
        let n = weights.len() as f64;
        let ess = effective(weights);
        let alive = weights.iter().filter(|w| **w > 0.0).count() as f64 / n;
        let mean = weights.iter().sum::<f64>() / n;
        let log = (mean > 0.0).then(|| omen_vm::math::ln(mean));
        self.note(Inference {
            site: self.site(site).into(),
            stratum: stratum.clone(),
            method: "importance sampling from the prior".into(),
            ess: Some(ess),
            particles: weights.len() as u64,
            log_evidence: log.filter(|_| !evidence.scored),
            log_normalizer: log.filter(|_| evidence.scored),
            survival: Some(alive),
            resampled: false,
        });
        self.thin(site, "observe", n, ess, alive, stratum.clone());
        if !evidence.scored && mean < SURPRISE {
            let message = "The model gave the observed evidence a probability below 0.001.";
            let fault = Fault::new(Code::WSurprise, Phase::Infer, message)
                .context("probability", mean)
                .context("cutoff", SURPRISE)
                .at(site);
            self.warn(*fault, stratum);
        }
    }

    fn thin(&self, site: SiteId, stage: &str, n: f64, ess: f64, alive: f64, stratum: Vec<String>) {
        let needed = (0.1 * n).max(20.0);
        if ess < needed {
            let message = "Few sampled worlds carry most of the weight.";
            let fault = Fault::new(Code::WLowEss, Phase::Infer, message)
                .context("worlds", n)
                .context("ess", format!("{ess:.1}"))
                .context("needed", format!("{needed:.0}"))
                .context("stage", stage)
                .context("support", format!("{alive:.4}"))
                .at(site);
            self.warn(*fault, stratum);
        }
    }

    // ---- reducers -----------------------------------------------------

    fn rows(
        &self,
        reducer: Reducer,
        model: &Closure,
        scenario: &Scenario,
        scales: &Scales,
    ) -> Run<Arc<Rows>> {
        let key = format!("{reducer:?} {model:?} {scenario:?} {scales:?}");
        if let Some(rows) = lock(&self.shared.rows).get(&key) {
            return Ok(rows.clone());
        }
        let setup = Setup { scales: Some(scales.clone()), beliefs: false };
        let cells = [scenario.clone()];
        let found = self.population(&cells, &setup, |machine, _| {
            let value = machine.run(model, &[])?;
            let pair = match (&value, reducer) {
                (Val::Product(pair), Reducer::Correlation) => (score(&pair[0])?, score(&pair[1])?),
                (Val::By(parts), Reducer::Never) => {
                    (if parts.1.is_none() { Num::ONE } else { Num::ZERO }, Num::ZERO)
                }
                _ => (score(&value)?, Num::ZERO),
            };
            Ok((machine.weight(), pair))
        })?;
        let mode = self.inputs.mode;
        let mut rows = Rows {
            weights: Column::new(mode),
            values: Column::new(mode),
            others: Column::new(mode),
        };
        let [worlds] = found.as_slice() else { return Err(Fault::internal("one cell gave two")) };
        for (row, (factor, (value, other))) in worlds.items.iter().enumerate() {
            rows.weights.push(self.weigh(&worlds.mass, row, *factor)?)?;
            rows.values.push(*value)?;
            if reducer == Reducer::Correlation {
                rows.others.push(*other)?;
            }
        }
        self.assess(&worlds.evidence, &rows.weights.real(), self.stratum(scenario));
        let rows = Arc::new(rows);
        lock(&self.shared.rows).insert(key, rows.clone());
        Ok(rows)
    }

    /// Applies bootstrap counts to a column of weights.
    pub fn counted<'c>(&self, weights: &'c Column) -> std::borrow::Cow<'c, Column> {
        use std::borrow::Cow;
        match (&self.counts, weights) {
            (Some(counts), Column::Real(all)) => {
                let scaled = all.iter().zip(counts.iter()).map(|(w, n)| w * f64::from(*n));
                Cow::Owned(Column::Real(scaled.collect()))
            }
            _ => Cow::Borrowed(weights),
        }
    }

    fn reduce(
        &self,
        reducer: Reducer,
        model: &Closure,
        scenario: &Scenario,
        scales: &Scales,
    ) -> Run<Num> {
        let rows = self.rows(reducer, model, scenario, scales)?;
        let weights = self.counted(&rows.weights);
        match reducer {
            Reducer::Correlation => {
                let (x, y) = (rows.values.real(), rows.others.real());
                self.correlation(&weights.real(), &x, &y)
            }
            _ => self.calc().mean(&weights, &rows.values),
        }
    }

    fn correlation(&self, w: &[f64], x: &[f64], y: &[f64]) -> Run<Num> {
        if self.inputs.mode == Mode::Exact {
            let message = "A correlation has a square root, so it is never exact.";
            return Err(Fault::new(Code::EType, Phase::Vm, message));
        }
        let total: f64 = w.iter().sum();
        if total <= 0.0 {
            return Err(self.calc().no_support());
        }
        let mean = |v: &[f64]| w.iter().zip(v).map(|(w, v)| w * v).sum::<f64>() / total;
        let (mx, my) = (mean(x), mean(y));
        let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
        for ((w, x), y) in w.iter().zip(x).zip(y) {
            let (dx, dy) = (x - mx, y - my);
            xx += w * dx * dx;
            yy += w * dy * dy;
            xy += w * dx * dy;
        }
        if xx <= 0.0 || yy <= 0.0 {
            let message = "A correlation needs two inputs that vary.";
            return Err(Fault::new(Code::ENumeric, Phase::Infer, message));
        }
        Num::real(xy / (xx * yy).sqrt())
    }

    fn monotone(
        &self,
        model: &Closure,
        grid: &Val,
        scenario: &Scenario,
        scales: &Scales,
    ) -> Run<bool> {
        let Val::List(grid) = grid else { return Err(Fault::internal("a grid is not a list")) };
        let mut machine = self.machine();
        machine.set_scenario(scenario);
        machine.set_scales(scales.clone());
        let mut levels = Vec::new();
        for point in grid.iter() {
            let level = machine.run(model, std::slice::from_ref(point))?;
            levels.push(level.number().ok_or_else(|| Fault::internal("a level is no number"))?);
        }
        let rises = levels.windows(2).map(|w| self.calc().sub(w[1], w[0]).map(Num::to_f64));
        let rises = rises.collect::<Run<Vec<f64>>>()?;
        let holds = rises.iter().all(|r| *r >= 0.0);
        *lock(&self.rises) = rises;
        Ok(holds)
    }

    // ---- learning -----------------------------------------------------

    fn learn(&self, fit: &Fit<'_>) -> Run<Arc<Dist>> {
        let mut key = format!("{:?} {:?} {:?} {:?} ", fit.site, fit.family, fit.variance, fit.log);
        let mut prior = Vec::new();
        laws::descriptor(fit.prior, &mut prior);
        key += &blake3::hash(&prior).to_hex();
        if let Some(known) = lock(&self.shared.fits).get(&key) {
            return Ok(known.clone());
        }
        let mode = self.inputs.mode;
        let closed = laws::update(fit.prior, fit.family, fit.variance, fit.log, mode)?;
        let posterior = match closed {
            Some(posterior) => {
                let method = match (&**fit.prior, fit.family) {
                    (Dist::Named(Law::Categorical, _), _) => "exact over a finite prior",
                    _ => "conjugate",
                };
                self.note(Inference {
                    site: self.site(fit.site).into(),
                    stratum: Vec::new(),
                    method: method.into(),
                    ess: None,
                    particles: 0,
                    log_evidence: laws::log_evidence(
                        fit.prior,
                        fit.family,
                        fit.variance.map(Num::to_f64),
                        fit.log,
                    )?,
                    log_normalizer: None,
                    survival: None,
                    resampled: false,
                });
                self.surprising(fit)?;
                posterior
            }
            None if mode == Mode::Exact => {
                let shown = Val::Law(fit.prior.clone());
                let message = "This prior has no exact update for that likelihood.";
                return Err(Fault::new(Code::EType, Phase::Vm, message).context("law", shown));
            }
            None => self.particles(fit)?,
        };
        let posterior = Arc::new(posterior);
        lock(&self.shared.fits).insert(key, posterior.clone());
        Ok(posterior)
    }

    /// Warns when a count was in the far tail of what the prior predicted. A
    /// long log always has a small probability, so its total is judged instead.
    fn surprising(&self, fit: &Fit<'_>) -> Run<()> {
        let Dist::Named(Law::Beta, shape) = &**fit.prior else { return Ok(()) };
        let shape: Vec<f64> = shape.iter().filter_map(|v| v.number()).map(Num::to_f64).collect();
        let ([a, b], n) = (shape.as_slice(), fit.log.len()) else { return Ok(()) };
        if n == 0 || fit.family != Law::Bernoulli {
            return Ok(());
        }
        let hits = fit.log.iter().filter(|v| **v == Val::Bool(true)).count();
        // Beta-binomial masses by their ratio, from zero hits up.
        let n_real = n as f64;
        let mut mass = vec![1.0f64];
        for k in 0..n {
            let k_real = k as f64;
            let ratio =
                (n_real - k_real) / (k_real + 1.0) * (a + k_real) / (b + n_real - k_real - 1.0);
            let next = mass[k] * ratio;
            mass.push(next);
            if next > 1e200 {
                mass.iter_mut().for_each(|m| *m /= next);
            }
        }
        let total: f64 = mass.iter().sum();
        let low = mass[..=hits].iter().sum::<f64>() / total;
        let high = mass[hits..].iter().sum::<f64>() / total;
        let tail = (2.0 * low.min(high)).min(1.0);
        if tail < SURPRISE {
            let message = "The log is far from what its prior predicted.";
            let fault = Fault::new(Code::WSurprise, Phase::Infer, message)
                .context("probability", tail)
                .context("cutoff", SURPRISE)
                .context("hits", hits)
                .context("records", n)
                .at(fit.site);
            self.warn(*fault, Vec::new());
        }
        Ok(())
    }

    /// Weighted prior draws, resampled and moved whenever few of them matter.
    fn particles(&self, fit: &Fit<'_>) -> Run<Dist> {
        use omen_vm::rng::{self, Key, Stream};
        const COUNT: usize = 8192;
        let site = self.site(fit.site).to_string();
        let stream = |stage: &str, index: usize, round: usize| {
            let namespace = format!("omen/fit:{site}");
            Stream::new(self.inputs.seed, stage, index as i64, &namespace, &Key::Int(round as i64))
        };
        let variance = fit.variance.map(Num::to_f64);
        let likelihood = |theta: f64, x: &Val| laws::log_likelihood(fit.family, theta, variance, x);
        let prior = |stage: &str, index: usize, round: usize| -> Run<f64> {
            let value = laws::draw(fit.prior, &stream(stage, index, round))?;
            value.number().map(Num::to_f64).ok_or_else(|| Fault::internal("a prior is no number"))
        };
        let mut values = (0..COUNT).map(|i| prior(rng::FIT, i, 0)).collect::<Run<Vec<_>>>()?;
        let mut logs = vec![0.0f64; COUNT];
        let (mut evidence, mut lowest, mut moves) = (0.0, COUNT as f64, 0);
        for (seen, x) in fit.log.iter().enumerate() {
            for (value, log) in values.iter().zip(&mut logs) {
                *log += likelihood(*value, x)?;
            }
            let (weights, scale) = normalized(&logs);
            if !scale.is_finite() {
                return Err(self.calc().no_support().at(fit.site));
            }
            let ess = effective(&weights);
            lowest = lowest.min(ess);
            if ess >= COUNT as f64 / 2.0 || seen + 1 == fit.log.len() {
                continue;
            }
            // Systematic resampling with one offset and stable parents.
            evidence += scale - omen_vm::math::ln(COUNT as f64);
            moves += 1;
            let offset = stream(rng::RESAMPLE, 0, moves).uniform(0) / COUNT as f64;
            let (mut parent, mut reached) = (0, weights[0]);
            let mut next = Vec::with_capacity(COUNT);
            for i in 0..COUNT {
                let mark = offset + i as f64 / COUNT as f64;
                while reached < mark && parent + 1 < COUNT {
                    parent += 1;
                    reached += weights[parent];
                }
                next.push(values[parent]);
            }
            // One Metropolis step per offspring. A prior proposal cancels the
            // prior density, so the acceptance needs only the likelihood.
            for (i, value) in next.iter_mut().enumerate() {
                let proposal = prior(rng::FIT, i, 2 * moves)?;
                let mut ratio = 0.0;
                for x in &fit.log[..=seen] {
                    ratio += likelihood(proposal, x)? - likelihood(*value, x)?;
                }
                let u = stream(rng::FIT, i, 2 * moves + 1).uniform(0);
                if omen_vm::math::ln(u) < ratio {
                    *value = proposal;
                }
            }
            values = next;
            logs = vec![0.0; COUNT];
        }
        let (weights, scale) = normalized(&logs);
        evidence += scale - omen_vm::math::ln(COUNT as f64);
        let n = COUNT as f64;
        let alive = weights.iter().filter(|w| **w > 0.0).count() as f64 / n;
        self.note(Inference {
            site,
            stratum: Vec::new(),
            method: if moves > 0 { "sequential Monte Carlo" } else { "importance sampling" }.into(),
            ess: Some(lowest),
            particles: COUNT as u64,
            log_evidence: Some(evidence),
            log_normalizer: None,
            survival: Some(alive),
            resampled: moves > 0,
        });
        self.thin(fit.site, "fit", n, lowest, alive, Vec::new());
        // In order of value, a quantile is a quantile and shared noise stays monotone.
        let mut order: Vec<usize> = (0..COUNT).collect();
        order.sort_by(|a, b| values[*a].total_cmp(&values[*b]));
        let values: Vec<f64> = order.iter().map(|i| values[*i]).collect();
        let weights: Vec<f64> = order.iter().map(|i| weights[*i]).collect();
        let mut hash = blake3::Hasher::new();
        for (value, weight) in values.iter().zip(&weights) {
            hash.update(&value.to_bits().to_le_bytes());
            hash.update(&weight.to_bits().to_le_bytes());
        }
        let digest = hash.finalize().into();
        Ok(Dist::Particles { values: values.into(), weights: weights.into(), digest })
    }

    // ---- results ------------------------------------------------------

    /// Notes gathered so far, in a fixed order.
    pub fn drain(shared: &Shared) -> (Vec<Inference>, Vec<Warning>) {
        let notes = std::mem::take(&mut *lock(&shared.notes));
        (notes.inference.into_values().collect(), notes.warnings.into_values().collect())
    }

    /// Runs a closed code once, outside any world.
    pub fn once(
        &self,
        code: CodeId,
        scenario: &Scenario,
        scales: &Scales,
    ) -> Run<(Val, Option<omen_vm::Verdict>)> {
        let mut machine = self.machine();
        machine.enter(0);
        machine.set_scenario(scenario);
        machine.set_focus(scenario);
        machine.set_scales(scales.clone());
        let value = machine.call(code, &[])?;
        Ok((value, machine.take_verdict()))
    }
}

/// Evidence less likely than this deserves a second look.
const SURPRISE: f64 = 0.001;

/// Weights summing to one, and the log of their sum before.
fn normalized(logs: &[f64]) -> (Vec<f64>, f64) {
    use omen_vm::math::{exp, ln};
    let top = logs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !top.is_finite() {
        return (vec![0.0; logs.len()], f64::NEG_INFINITY);
    }
    let raw: Vec<f64> =
        logs.iter().map(|l| if l.is_finite() { exp(l - top) } else { 0.0 }).collect();
    let sum: f64 = raw.iter().sum();
    (raw.iter().map(|w| w / sum).collect(), top + ln(sum))
}

fn evidence<'m, 'p: 'm>(machines: impl IntoIterator<Item = &'m Machine<'p>>) -> Evidence {
    let mut met = Evidence::default();
    for machine in machines {
        met.scored |= machine.scored();
        met.sites.extend(machine.observed());
    }
    met.sites.sort();
    met
}

/// Reads an outcome as a number. Events count as zero or one.
pub fn score(value: &Val) -> Run<Num> {
    match value {
        Val::Num(value) => Ok(*value),
        Val::Bool(value) => Ok(if *value { Num::ONE } else { Num::ZERO }),
        _ => Err(Fault::internal("an outcome is not a number")),
    }
}

/// Hidden draws of one world.
pub type Beliefs = Vec<Belief>;

impl omen_vm::Engine for Engine<'_> {
    fn ask(&self, query: Query<'_>, scenario: &[Option<u32>], scales: &Scales) -> Run<Val> {
        let scenario = scenario.to_vec();
        Ok(match query {
            Query::Reduce(reducer, model, site) => Val::Num(
                self.reduce(reducer, &model, &scenario, scales).map_err(|fault| fault.at(site))?,
            ),
            Query::Monotone(model, grid) => {
                Val::Bool(self.monotone(&model, &grid, &scenario, scales)?)
            }
            Query::Belief(_, _, site) => {
                let message = "`belief` cannot integrate this model yet.";
                return Err(Fault::new(Code::EEffect, Phase::Infer, message)
                    .context("handler", "belief")
                    .at(site));
            }
            Query::Compare(id, model, grid) => {
                let key = format!("{id:?} {model:?} {grid:?} {scenario:?} {scales:?}");
                if let Some(laws) = lock(&self.shared.laws).get(&key) {
                    return Ok(Val::Opaque(laws.clone()));
                }
                let laws = Arc::new(self.compare(id, &model, grid, &scenario, scales)?);
                lock(&self.shared.laws).insert(key, laws.clone());
                Val::Opaque(laws)
            }
            Query::Rank(rule, laws, share) => {
                let Val::Opaque(laws) = laws else { return Err(not_a_study()) };
                let laws = laws.clone().downcast::<Laws>().map_err(|_| not_a_study())?;
                Val::Opaque(Arc::new(self.rank(rule, laws, share)?))
            }
            Query::Best(value) => {
                let study = Study::read(value)?;
                let best = study.certified()?.iter();
                Val::List(best.map(|i| study.laws.candidates[*i].value.clone()).collect())
            }
            Query::Score(value) => Val::Num(Study::read(value)?.value()?),
            Query::Waiting(a, b) => {
                let (a, b) = (Study::read(a)?.value()?, Study::read(b)?.value()?);
                Val::Num(self.calc().sub(b, a)?)
            }
        })
    }

    fn fit(&self, fit: Fit<'_>) -> Run<Arc<Dist>> {
        let site = fit.site;
        self.learn(&fit).map_err(|fault| fault.at(site))
    }
}

pub fn not_a_study() -> Box<Fault> {
    Fault::internal("a comparison is something else")
}
