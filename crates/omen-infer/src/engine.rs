//! Schedules worlds and answers questions about all of them.

use crate::calc::{Calc, Column, effective};
use crate::compare::{Facets, Laws, Study};
use crate::report::Inference;
use omen_diag::{Code, Phase};
use omen_mir::{CodeId, ComparisonId, Law, Reducer, SiteId};
use omen_types::Rational;
use omen_vm::codec::{self, Reader};
use omen_vm::{
    Bank, Belief, Closure, Dist, Fault, Fit, Inputs, Kernels, Kind, LANES, LEAF_LIMIT, Machine,
    Mode, Num, Program, Query, Run, Scales, Soa64, Spot, Stop, Tally, Val, WorldExecutor, each,
    laws,
};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The member chosen on each axis, by axis.
pub type Scenario = Vec<Option<u32>>;

/// Something worth telling the author that does not stop a run.
#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub fault: Fault,
    pub stratum: Vec<String>,
}

/// Results shared by every question of one root, and by its replicates. The
/// keys are the structural encodings in [`rows_key`], [`laws_key`] and
/// [`fit_digest`].
#[derive(Default)]
pub struct Shared {
    rows: Mutex<BTreeMap<Vec<u8>, Arc<Rows>>>,
    laws: Mutex<BTreeMap<Vec<u8>, Arc<Laws>>>,
    fits: Arc<Mutex<BTreeMap<Digest, Arc<Fitted>>>>,
    notes: Mutex<Notes>,
    /// Leaves that the exact populations of this root have visited.
    leaves: AtomicU64,
}

impl Shared {
    /// Alternate scales of this same sampled root share only its fits.
    /// fit_digest covers the evaluated prior, likelihood, log and variance.
    pub fn for_sweep(&self) -> Self {
        Self { fits: self.fits.clone(), ..Self::default() }
    }
}

/// Tells notes about different fits apart. Zero for a note about no fit.
type Digest = [u8; 32];

/// A posterior and what there is to say about it in any stratum that uses it.
struct Fitted {
    posterior: Arc<Dist>,
    row: Inference,
    warnings: Vec<Fault>,
}

/// Workers note things in any order, so every key is complete enough, or every
/// merge symmetric enough, that the order leaves no trace.
#[derive(Default)]
struct Notes {
    /// By site, stratum, method and fit.
    inference: BTreeMap<(String, Vec<String>, String, Digest), Inference>,
    /// By code, site, stratum and fit.
    warnings: BTreeMap<(Code, Option<SiteId>, Vec<String>, Digest), Warning>,
}

/// Keeps the entry whose text sorts first.
fn settle<K: Ord, V>(all: &mut BTreeMap<K, V>, key: K, new: V, text: impl Fn(&V) -> String) {
    match all.entry(key) {
        Entry::Vacant(slot) => {
            slot.insert(new);
        }
        Entry::Occupied(mut slot) => {
            if text(&new) < text(slot.get()) {
                slot.insert(new);
            }
        }
    }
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
    pub means: Means<'p>,
}

/// How to run worlds, which changes no answer.
#[derive(Clone, Copy)]
pub struct Means<'p> {
    /// Rows of repeatable calls, for simulations.
    pub bank: Option<&'p Bank<'p>>,
    pub executor: &'p dyn WorldExecutor,
    /// What the executor has compiled.
    pub kernels: Option<&'p Kernels<'p>>,
}

impl<'p> Means<'p> {
    pub fn new(
        bank: Option<&'p Bank<'p>>,
        kernels: &'p Kernels<'p>,
        executor: &'p dyn WorldExecutor,
    ) -> Means<'p> {
        Means { bank, executor, kernels: Some(kernels) }
    }
}

impl Default for Means<'_> {
    fn default() -> Self {
        Means { bank: None, executor: &Soa64, kernels: None }
    }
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

impl Evidence {
    /// Adds what the last run of a machine observed.
    fn meet(&mut self, machine: &Machine<'_>) {
        self.scored |= machine.scored();
        self.merge(machine.observed());
    }

    fn merge(&mut self, sites: &[SiteId]) {
        for site in sites {
            if let Err(at) = self.sites.binary_search(site) {
                self.sites.insert(at, *site);
            }
        }
    }
}

/// Rows and evidence by cell, and watched values by world.
type Part<T> = (Vec<Vec<T>>, Vec<Evidence>, Vec<(usize, Tally)>);

/// How many worlds are worth a thread. Heavier items take a smaller grain.
pub const WORLD_GRAIN: usize = 128;
/// The same for bootstrap replicates, each of which visits every world.
pub const REPLICATE_GRAIN: usize = 4;

/// A forced division of work, for tests that results do not depend on it.
#[derive(Clone, Copy, Debug)]
pub struct Schedule {
    pub workers: usize,
    /// Runs the chunks one after another on the calling thread, last first.
    pub reversed: bool,
}

thread_local! {
    /// Set on worker threads, whose own questions stay on them.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static FORCED: Cell<Option<Schedule>> = const { Cell::new(None) };
}

/// Divides the work of every run made by `run` on this thread as `schedule`
/// says. No result may change.
pub fn with_schedule<T>(schedule: Schedule, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Schedule>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FORCED.set(self.0);
        }
    }
    let _restore = Restore(FORCED.replace(Some(schedule)));
    run()
}

fn workers(count: usize, grain: usize) -> usize {
    if BUSY.get() {
        return 1;
    }
    if let Some(forced) = FORCED.get() {
        let threads = forced.reversed || !cfg!(target_arch = "wasm32");
        return if threads { forced.workers.min(count).max(1) } else { 1 };
    }
    if cfg!(target_arch = "wasm32") {
        return 1;
    }
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    cores.min(count.div_ceil(grain)).max(1)
}

/// Splits work by index and joins results in order. The first error in index
/// order wins, so scheduling never shows.
pub fn parallel<T: Send>(
    count: usize,
    grain: usize,
    work: impl Fn(usize, usize) -> T + Sync,
) -> Vec<T> {
    if count == 0 {
        return Vec::new();
    }
    let workers = workers(count, grain);
    if workers == 1 {
        return vec![work(0, count)];
    }
    let size = count.div_ceil(workers);
    let chunks = (0..count).step_by(size).map(|from| (from, (from + size).min(count)));
    if FORCED.get().is_some_and(|forced| forced.reversed) {
        BUSY.set(true);
        let mut all: Vec<T> = chunks.rev().map(|(from, to)| work(from, to)).collect();
        BUSY.set(false);
        all.reverse();
        return all;
    }
    std::thread::scope(|scope| {
        let work = &work;
        let threads: Vec<_> = chunks
            .map(|(from, to)| {
                scope.spawn(move || {
                    BUSY.set(true);
                    work(from, to)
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
        let means = Means::default();
        Engine { program, inputs, worlds, shared, counts: None, rises, watch: None, means }
    }

    pub fn with(mut self, means: Means<'p>) -> Engine<'p> {
        self.means = means;
        self
    }

    pub fn calc(&self) -> Calc {
        Calc(self.inputs.mode)
    }

    pub fn machine<'e>(&'e self) -> Machine<'e> {
        let mut machine = Machine::new(self.program, self.inputs, self);
        machine.set_kernels(self.means.kernels);
        machine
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
    /// `wide` does the same as `body` for the worlds of a mask, and gives their
    /// results in order.
    pub fn population<T: Send>(
        &self,
        cells: &[Scenario],
        setup: &Setup,
        body: impl Fn(&mut Machine<'_>, usize) -> Run<T> + Sync,
        wide: impl Fn(&mut Machine<'_>, usize, u64) -> Result<Vec<T>, Stop> + Sync,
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
                let mut evidence = Evidence::default();
                loop {
                    if self.shared.leaves.fetch_add(1, Ordering::Relaxed) >= LEAF_LIMIT {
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
                evidence.meet(&machine);
                all.push(Worlds { mass, items, evidence });
            }
            return Ok(all);
        }
        let count = self.worlds as usize;
        let blocks = count.div_ceil(LANES);
        let parts = parallel(blocks, WORLD_GRAIN / LANES, |from, to| -> Run<Part<T>> {
            let (from, to) = (from * LANES, (to * LANES).min(count));
            let mut machine = prepare();
            if let Some(bank) = self.means.bank.filter(|bank| bank.serves(self.inputs)) {
                machine.set_bank(bank, self.worlds as usize);
            }
            let mut items: Vec<Vec<T>> =
                cells.iter().map(|_| Vec::with_capacity(to - from)).collect();
            let mut evidence: Vec<Evidence> = cells.iter().map(|_| Evidence::default()).collect();
            let mut watched = Vec::new();
            let mut together = self.means.executor.width() > 1;
            // Worlds before this one have to run alone.
            let mut alone = from;
            let mut next = from;
            while next < to {
                let size = (to - next).min(LANES);
                if together && size > 1 && next >= alone {
                    let group = self.group(&mut machine, cells, next, size, &wide);
                    self.means.executor.ran(size, group.as_ref().map(|_| ()).map_err(|s| *s));
                    match group {
                        Ok((rows, met, seen)) => {
                            for (all, rows) in items.iter_mut().zip(rows) {
                                all.extend(rows);
                            }
                            for (all, met) in evidence.iter_mut().zip(met) {
                                all.scored |= met.scored;
                                all.merge(&met.sites);
                            }
                            watched.extend(seen);
                            next += size;
                            continue;
                        }
                        // The next group would meet the same instruction.
                        Err(Stop::Unfit(_)) => together = false,
                        Err(Stop::Fault) => {}
                    }
                    alone = next + size;
                }
                let world = next;
                next += 1;
                machine.enter(world as i64);
                for (index, cell) in cells.iter().enumerate() {
                    machine.set_scenario(cell);
                    machine.reset();
                    machine.clear_evidence();
                    let item =
                        body(&mut machine, index).map_err(|fault| fault.context("world", world))?;
                    items[index].push(item);
                    evidence[index].meet(&machine);
                }
                if self.watch.is_some() {
                    watched.extend(machine.watched().iter().map(|t| (world, *t)));
                }
            }
            machine.harvest();
            Ok((items, evidence, watched))
        });
        let mut all: Vec<Worlds<T>> = cells
            .iter()
            .map(|_| Worlds { mass: Vec::new(), items: Vec::new(), evidence: Evidence::default() })
            .collect();
        for part in parts {
            let (items, met, watched) = part?;
            self.keep(watched);
            for (worlds, (items, met)) in all.iter_mut().zip(items.into_iter().zip(met)) {
                worlds.items.extend(items);
                worlds.evidence.scored |= met.scored;
                worlds.evidence.merge(&met.sites);
            }
        }
        Ok(all)
    }

    /// Runs one block of worlds together, in every cell.
    fn group<T>(
        &self,
        machine: &mut Machine<'_>,
        cells: &[Scenario],
        first: usize,
        size: usize,
        wide: impl Fn(&mut Machine<'_>, usize, u64) -> Result<Vec<T>, Stop>,
    ) -> Result<Part<T>, Stop> {
        let live = machine.enter_lanes(first as i64, size);
        let (mut items, mut evidence) = (Vec::new(), Vec::new());
        for (index, cell) in cells.iter().enumerate() {
            machine.set_scenario(cell);
            machine.reset_lanes(live);
            each(live).for_each(|lane| machine.on(lane, Machine::clear_evidence));
            items.push(wide(machine, index, live)?);
            let mut met = Evidence::default();
            each(live).for_each(|lane| machine.on(lane, |machine| met.meet(machine)));
            evidence.push(met);
        }
        let mut watched = Vec::new();
        if self.watch.is_some() {
            for lane in each(live) {
                let seen = |machine: &mut Machine<'_>| machine.watched().to_vec();
                let world = first + lane;
                watched.extend(machine.on(lane, seen).into_iter().map(|tally| (world, tally)));
            }
        }
        Ok((items, evidence, watched))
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
        self.warn_about(fault, stratum, [0; 32]);
    }

    fn warn_about(&self, fault: Fault, stratum: Vec<String>, fit: Digest) {
        if self.counts.is_some() {
            return; // Replicates repeat what the sample already said.
        }
        let key = (fault.code, fault.site, stratum.clone(), fit);
        let text = |w: &Warning| format!("{} {:?}", w.fault.message, w.fault.context);
        let warning = Warning { fault, stratum };
        settle(&mut lock(&self.shared.notes).warnings, key, warning, text);
    }

    pub fn note(&self, row: Inference) {
        self.note_about(row, [0; 32]);
    }

    fn note_about(&self, row: Inference, fit: Digest) {
        if self.counts.is_some() {
            return;
        }
        let key = (row.site.clone(), row.stratum.clone(), row.method.clone(), fit);
        let text = |row: &Inference| format!("{row:?}");
        settle(&mut lock(&self.shared.notes).inference, key, row, text);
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
        if let Some(fault) = thin(site, "observe", n, ess, alive) {
            self.warn(fault, stratum.clone());
        }
        if !evidence.scored && mean < SURPRISE {
            let message = "The model gave the observed evidence a probability below 0.001.";
            let fault = Fault::new(Code::WSurprise, Phase::Infer, message)
                .context("probability", mean)
                .context("cutoff", SURPRISE)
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
        let key = rows_key(reducer, model, scenario, scales);
        if let Some(rows) = key.as_ref().and_then(|k| lock(&self.shared.rows).get(k).cloned()) {
            return Ok(rows);
        }
        let setup = Setup { scales: Some(scales.clone()), beliefs: false };
        let cells = [scenario.clone()];
        let pair = |value: &Val| -> Run<(Num, Num)> {
            Ok(match (value, reducer) {
                (Val::Product(pair), Reducer::Correlation) => (score(&pair[0])?, score(&pair[1])?),
                (Val::By(parts), Reducer::Never) => {
                    (if parts.1.is_none() { Num::ONE } else { Num::ZERO }, Num::ZERO)
                }
                _ => (score(value)?, Num::ZERO),
            })
        };
        let body = |machine: &mut Machine<'_>, _: usize| {
            let value = machine.run(model, &[])?;
            let pair = pair(&value)?;
            Ok((machine.weight(), pair))
        };
        let wide = |machine: &mut Machine<'_>, _: usize, live: u64| {
            let values = machine.run_lanes(model, &[], live)?;
            each(live)
                .map(|lane| {
                    let pair = pair(&values.lane(lane))?;
                    Ok((machine.on(lane, |machine| machine.weight()), pair))
                })
                .collect()
        };
        let found = self.population(&cells, &setup, body, wide)?;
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
        if let Some(key) = key {
            lock(&self.shared.rows).insert(key, rows.clone());
        }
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
            Reducer::Variance => self.calc().variance(&weights, &rows.values),
            Reducer::Stddev => {
                if self.inputs.mode == Mode::Exact {
                    let message = "A standard deviation is a square root, so it is never exact.";
                    return Err(Fault::new(Code::EType, Phase::Vm, message));
                }
                let variance = self.calc().variance(&weights, &rows.values)?;
                Num::real(variance.to_f64().sqrt())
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
        let digest = fit_digest(fit);
        let known = digest.and_then(|d| lock(&self.shared.fits).get(&d).cloned());
        let fitted = match known {
            Some(fitted) => fitted,
            None => {
                let kept = self.means.bank.and_then(|bank| bank.fit(fit, self.inputs.mode));
                let found = kept.as_ref().and_then(|(store, manifest)| {
                    self.restore(fit, &store.load(Kind::Fit, manifest)?)
                });
                let fitted = match found {
                    Some(fitted) => fitted,
                    None => {
                        let fitted = self.fitted(fit)?;
                        if let Some((store, manifest)) = kept
                            && let Some(payload) = preserve(&fitted)
                        {
                            store.save(Kind::Fit, manifest, payload);
                        }
                        fitted
                    }
                };
                let fitted = Arc::new(fitted);
                if let Some(digest) = digest {
                    lock(&self.shared.fits).insert(digest, fitted.clone());
                }
                fitted
            }
        };
        // Said on every use, so that each stratum hears it whoever fitted first.
        let stratum = self.stratum(fit.scenario);
        let digest = digest.unwrap_or_default();
        self.note_about(Inference { stratum: stratum.clone(), ..fitted.row.clone() }, digest);
        for fault in &fitted.warnings {
            self.warn_about(fault.clone(), stratum.clone(), digest);
        }
        Ok(fitted.posterior.clone())
    }

    /// Reads what [`preserve`] wrote. Warnings follow from the fit and its row.
    fn restore(&self, fit: &Fit<'_>, bytes: &[u8]) -> Option<Fitted> {
        let mut from = Reader(bytes);
        let Val::Law(posterior) = codec::get(&mut from)? else { return None };
        let method = from.text()?.to_string();
        let particles = from.u64()?;
        let resampled = from.flag()?;
        let mut number = || match from.flag()? {
            true => Some(Some(f64::from_bits(from.u64()?))),
            false => Some(None),
        };
        let (ess, log_evidence, survival) = (number()?, number()?, number()?);
        if !from.done() {
            return None;
        }
        let warnings = match (ess, survival) {
            (Some(ess), Some(alive)) => thin(fit.site, "fit", particles as f64, ess, alive),
            _ => self.surprising(fit),
        };
        let row = Inference {
            site: self.site(fit.site).into(),
            stratum: Vec::new(),
            method,
            ess,
            particles,
            log_evidence,
            log_normalizer: None,
            survival,
            resampled,
        };
        Some(Fitted { posterior, row, warnings: warnings.into_iter().collect() })
    }

    fn fitted(&self, fit: &Fit<'_>) -> Run<Fitted> {
        let mode = self.inputs.mode;
        let closed = laws::update(fit.prior, fit.family, fit.variance, fit.log, mode)?;
        match closed {
            Some(posterior) => {
                let method = match (&**fit.prior, fit.family) {
                    (Dist::Named(Law::Categorical, _), _) => "exact over a finite prior",
                    _ => "conjugate",
                };
                let row = Inference {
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
                };
                let warnings = self.surprising(fit).into_iter().collect();
                Ok(Fitted { posterior: Arc::new(posterior), row, warnings })
            }
            None if mode == Mode::Exact => {
                let shown = Val::Law(fit.prior.clone());
                let message = "This prior has no exact update for that likelihood.";
                Err(Fault::new(Code::EType, Phase::Vm, message).context("law", shown))
            }
            None => self.particles(fit),
        }
    }

    /// Warns when a count was in the far tail of what the prior predicted. A
    /// long log always has a small probability, so its total is judged instead.
    fn surprising(&self, fit: &Fit<'_>) -> Option<Fault> {
        let Dist::Named(Law::Beta, shape) = &**fit.prior else { return None };
        let shape: Vec<f64> = shape.iter().filter_map(|v| v.number()).map(Num::to_f64).collect();
        let ([a, b], n) = (shape.as_slice(), fit.log.len()) else { return None };
        if n == 0 || fit.family != Law::Bernoulli {
            return None;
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
        let message = "The log is far from what its prior predicted.";
        (tail < SURPRISE).then(|| {
            *Fault::new(Code::WSurprise, Phase::Infer, message)
                .context("probability", tail)
                .context("cutoff", SURPRISE)
                .context("hits", hits)
                .context("records", n)
                .at(fit.site)
        })
    }

    /// Weighted prior draws, resampled and moved whenever few of them matter.
    fn particles(&self, fit: &Fit<'_>) -> Run<Fitted> {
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
        let row = Inference {
            site,
            stratum: Vec::new(),
            method: if moves > 0 { "sequential Monte Carlo" } else { "importance sampling" }.into(),
            ess: Some(lowest),
            particles: COUNT as u64,
            log_evidence: Some(evidence),
            log_normalizer: None,
            survival: Some(alive),
            resampled: moves > 0,
        };
        let warnings = thin(fit.site, "fit", n, lowest, alive).into_iter().collect();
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
        let posterior = Dist::Particles { values: values.into(), weights: weights.into(), digest };
        Ok(Fitted { posterior: Arc::new(posterior), row, warnings })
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

/// A fit as bytes, for a store.
fn preserve(fitted: &Fitted) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    if !codec::put(&Val::Law(fitted.posterior.clone()), &mut out) {
        return None;
    }
    codec::put_text(&fitted.row.method, &mut out);
    codec::put_u64(fitted.row.particles, &mut out);
    out.push(u8::from(fitted.row.resampled));
    for number in [fitted.row.ess, fitted.row.log_evidence, fitted.row.survival] {
        out.push(u8::from(number.is_some()));
        if let Some(number) = number {
            codec::put_u64(number.to_bits(), &mut out);
        }
    }
    Some(out)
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

fn thin(site: SiteId, stage: &str, n: f64, ess: f64, alive: f64) -> Option<Fault> {
    let needed = (0.1 * n).max(20.0);
    let message = "Few sampled worlds carry most of the weight.";
    (ess < needed).then(|| {
        *Fault::new(Code::WLowEss, Phase::Infer, message)
            .context("worlds", n)
            .context("ess", format!("{ess:.1}"))
            .context("needed", format!("{needed:.0}"))
            .context("stage", stage)
            .context("support", format!("{alive:.4}"))
            .at(site)
    })
}

// ---- cache keys -------------------------------------------------------
//
// Each part is a tag, fixed in width or counted, so different questions never
// share a key. A question that captures something without an encoding has none
// and is asked again each time.

fn put(number: usize, out: &mut Vec<u8>) {
    out.extend_from_slice(&(number as u64).to_le_bytes());
}

fn put_closure(model: &Closure, out: &mut Vec<u8>) -> bool {
    put(model.code.index(), out);
    put(model.captured.len(), out);
    model.captured.iter().all(|value| laws::encode(value, out))
}

/// Where a question is asked from.
fn put_context(scenario: &[Option<u32>], scales: &Scales, out: &mut Vec<u8>) {
    put(scenario.len(), out);
    for member in scenario {
        put(member.map_or(0, |m| m as usize + 1), out);
    }
    put(scales.len(), out);
    for (source, factor) in scales.iter() {
        put(source.index(), out);
        out.extend_from_slice(&factor.numerator().to_le_bytes());
        out.extend_from_slice(&factor.denominator().to_le_bytes());
    }
}

fn rows_key(
    reducer: Reducer,
    model: &Closure,
    scenario: &[Option<u32>],
    scales: &Scales,
) -> Option<Vec<u8>> {
    let mut out = vec![reducer as u8];
    put_context(scenario, scales, &mut out);
    put_closure(model, &mut out).then_some(out)
}

fn laws_key(
    id: ComparisonId,
    model: &Closure,
    grid: Option<&Val>,
    scenario: &[Option<u32>],
    scales: &Scales,
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    put(id.index(), &mut out);
    put_context(scenario, scales, &mut out);
    out.push(u8::from(grid.is_some()));
    let grid = grid.is_none_or(|grid| laws::encode(grid, &mut out));
    (put_closure(model, &mut out) && grid).then_some(out)
}

/// The digest of everything a posterior depends on.
fn fit_digest(fit: &Fit<'_>) -> Option<Digest> {
    let mut out = vec![fit.family as u8, u8::from(fit.variance.is_some())];
    put(fit.site.index(), &mut out);
    if let Some(variance) = fit.variance {
        laws::encode(&Val::Num(variance), &mut out);
    }
    laws::descriptor(fit.prior, &mut out);
    put(fit.log.len(), &mut out);
    let known = fit.log.iter().all(|x| laws::encode(x, &mut out));
    known.then(|| blake3::hash(&out).into())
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
                let key = laws_key(id, &model, grid.as_ref(), &scenario, scales);
                let known = key.as_ref().and_then(|k| lock(&self.shared.laws).get(k).cloned());
                if let Some(laws) = known {
                    return Ok(Val::Opaque(laws));
                }
                let laws = Arc::new(self.compare(id, &model, grid, &scenario, scales)?);
                if let Some(key) = key {
                    lock(&self.shared.laws).insert(key, laws.clone());
                }
                Val::Opaque(laws)
            }
            Query::ByPolicy(id, model, grid) => {
                let comparison = &self.program.module.comparisons[id.index()];
                let candidates = self.candidates(comparison, grid, scales)?;
                Val::Opaque(Arc::new(Facets { comparison: id, model, candidates }))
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

#[cfg(test)]
mod tests {
    use super::*;
    use omen_vm::Version;

    fn key(value: Val) -> Option<Vec<u8>> {
        let model = Closure { code: CodeId(0), captured: Arc::from([value]) };
        rows_key(Reducer::Expected, &model, &[None], &Arc::from([]))
    }

    /// Each pair printed the same text.
    #[test]
    fn keys_tell_apart_what_text_does_not() {
        let number = |n| Val::Num(Num::int(n));
        let series = |n| {
            let id = "a".into();
            let version = Version { id, event: 1, available: 1, revision: 0, value: Some(n) };
            Val::Series(Arc::from([version]))
        };
        let bank = |last: u8| {
            let mut digest = [0; 32];
            digest[31] = last;
            let (values, weights) = (Arc::from([1.0]), Arc::from([1.0]));
            Val::Law(Arc::new(Dist::Particles { values, weights, digest }))
        };
        let by = |bound| Val::By(Arc::new((number(bound), None)));
        let normal = |mean: Num| {
            Val::Law(Arc::new(Dist::Named(Law::Normal, vec![Val::Num(mean), number(1)])))
        };
        let pairs = [
            (series(number(1)), series(number(2))),
            (bank(1), bank(2)),
            (by(1), by(2)),
            (normal(Num::Real(2.0)), normal(Num::int(2))),
            (Val::List(Arc::from([number(1), number(2)])), Val::List(Arc::from([number(12)]))),
        ];
        for (a, b) in pairs {
            assert!(key(a.clone()).is_some(), "{a}");
            assert_ne!(key(a.clone()), key(b.clone()), "{a} and {b}");
        }
        assert_eq!(key(Val::Opaque(Arc::new(()))), None);
    }
}
