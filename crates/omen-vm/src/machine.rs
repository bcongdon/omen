//! The interpreter. A [`Machine`] is an arena reused from world to world: it
//! holds the operand stack, the draws made so far and the current intervention.

use crate::fault::{Fault, Run};
use crate::functions;
use crate::laws;
use crate::num::{Mode, Num, arithmetic, compare, negate};
use crate::program::{Inputs, Program};
use crate::reuse::{Bank, CHUNK, Chunk, Pairs, Row, Vector};
use crate::rng::{self, Stream, put_str};
use crate::value::{Dist, Val};
use crate::wide::{LANES, Wide};
use omen_diag::{Code, Phase};
use omen_mir::*;
use omen_types::Rational;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

mod lanes;

pub use lanes::Kernels;

/// Largest number of leaves an exact root may visit.
pub const LEAF_LIMIT: u64 = 65_536;

/// Suspended code with the values it borrowed.
#[derive(Clone, Debug)]
pub struct Closure {
    pub code: CodeId,
    pub captured: Arc<[Val]>,
}

/// Questions about all worlds of a model, which the machine cannot answer from
/// inside one of them.
pub enum Query<'a> {
    Reduce(Reducer, Closure, SiteId),
    Monotone(Closure, Val),
    Belief(Closure, i64, SiteId),
    Compare(ComparisonId, Closure, Option<Val>),
    /// The same model unranked, which a report runs once per candidate.
    ByPolicy(ComparisonId, Closure, Option<Val>),
    Rank(Rank, &'a Val, Option<Num>),
    Best(&'a Val),
    Score(&'a Val),
    Waiting(&'a Val, &'a Val),
}

/// One learning step.
pub struct Fit<'a> {
    pub site: SiteId,
    pub prior: &'a Arc<Dist>,
    pub family: Law,
    pub variance: Option<Num>,
    pub log: &'a Arc<[Val]>,
    /// The scenario members in force, without those a prior drew.
    pub scenario: &'a [Option<u32>],
}

/// Implemented by the inference engine.
pub trait Engine: Sync {
    /// `scenario` lists the member chosen on each axis so far.
    fn ask(&self, query: Query<'_>, scenario: &[Option<u32>], scales: &Scales) -> Run<Val>;
    fn fit(&self, fit: Fit<'_>) -> Run<Arc<Dist>>;
}

/// A learning step that some world used, with everything its posterior depends on.
#[derive(Debug)]
pub struct FitUse {
    pub site: SiteId,
    pub family: Law,
    pub prior: Arc<Dist>,
    pub variance: Option<Num>,
    /// As written, with its dates.
    pub log: Arc<[Val]>,
}

impl FitUse {
    pub fn alike(&self, other: &FitUse) -> bool {
        self.site == other.site
            && self.family == other.family
            && self.variance == other.variance
            && (Arc::ptr_eq(&self.log, &other.log) || self.log == other.log)
            && (Arc::ptr_eq(&self.prior, &other.prior) || self.prior == other.prior)
    }
}

/// Factors applied to marked constants, by source, for sensitivity sweeps.
pub type Scales = Arc<[(SourceId, Rational)]>;

/// A candidate rule for a policy.
#[derive(Clone, Debug)]
pub enum Plan {
    /// One action per listed view.
    Table { views: Arc<[Val]>, actions: Arc<[Val]> },
    /// A function of a fixed parameter and the view.
    Rule { candidate: CodeId, param: Val },
}

/// How a policy is read in the current run.
#[derive(Clone, Debug, Default)]
pub enum Role {
    /// Everything reads the procedure as written.
    #[default]
    Natural,
    /// The act follows the plan, and shadows stay natural.
    Act(Plan),
    /// The plan replaces the procedure everywhere.
    Everywhere(Plan),
}

/// How a check ended in one world.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Holds,
    Fails {
        actual: Val,
        expected: Option<Val>,
    },
    /// The premise of `when` was false.
    Skipped,
    Within {
        actual: Num,
        target: Num,
        tolerance: Num,
    },
}

/// Hidden inputs that an analyst could learn about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Latent(LatentId),
    Believe(SiteId),
    Prior(AxisId),
    /// One component of a joint belief.
    Part(SiteId, u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Belief {
    pub group: Group,
    /// Distinguishes several draws of one group in a world.
    pub address: u64,
    pub value: f64,
}

/// Where a watched value was produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Spot {
    Site(SiteId),
    Latent(LatentId),
}

/// One thing that a watched site produced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub spot: Spot,
    /// Tells it from the other things of its site. Reading a draw again gives
    /// the same one.
    pub mark: u64,
    /// `None` for a value that is not a number.
    pub number: Option<f64>,
}

/// What each site produced in one run, in the order it first did.
#[derive(Default)]
struct Watch {
    seen: Vec<Seen>,
    known: HashSet<u64, BuildHasherDefault<Prefix>>,
}

impl Watch {
    fn add(&mut self, seen: Seen) {
        let (kind, index) = match seen.spot {
            Spot::Site(id) => (0, id.index()),
            Spot::Latent(id) => (1, id.index()),
        };
        if self.known.insert(mix(seen.mark, (index as u64) << 1 | kind)) {
            self.seen.push(seen);
        }
    }

    fn drain(&mut self) -> Vec<Seen> {
        self.known.clear();
        std::mem::take(&mut self.seen)
    }
}

/// One word from two, by the finalizer of SplitMix64.
fn mix(a: u64, b: u64) -> u64 {
    let stir = |x: u64| {
        let x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let x = (x ^ x >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let x = (x ^ x >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ x >> 31
    };
    stir(a ^ stir(b))
}

/// The first word of a digest.
fn word(digest: &[u8; 32]) -> u64 {
    u64::from_le_bytes(digest[..8].try_into().expect("eight bytes"))
}

/// A word for a value. Equal words mean equal values, as with any digest.
fn fingerprint(value: &Val) -> u64 {
    let mut bytes = Vec::new();
    crate::codec::put(value, &mut bytes);
    word(blake3::hash(&bytes).as_bytes())
}

/// Distinct values that one site produced during one run of one world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tally {
    pub spot: Spot,
    /// A draw that the run read several times counts once.
    pub count: u32,
    /// Sum and sum of squares, or `None` for values that are not numbers.
    pub sums: Option<(f64, f64)>,
    /// Observation factor of the run.
    pub weight: f64,
    /// Another run in the same world produced something else.
    pub mixed: bool,
}

/// One law and release that an address was read with.
struct Draw {
    law: Arc<Dist>,
    release: Option<(Timing, i64)>,
    result: Val,
    cells: Cells,
    site: Option<SiteId>,
    /// The last run that recorded this draw as a belief.
    scope: u64,
}

/// Everything one address was read with. Most have a single use, so the first
/// one is kept inline.
struct Uses {
    first: Draw,
    rest: Vec<Draw>,
}

impl Uses {
    fn iter(&self) -> impl Iterator<Item = &Draw> {
        std::iter::once(&self.first).chain(&self.rest)
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = &mut Draw> {
        std::iter::once(&mut self.first).chain(&mut self.rest)
    }
}

/// A set of scenario cell numbers, without allocating for the first 64.
#[derive(Default)]
struct Cells {
    low: u64,
    high: Vec<u32>,
}

impl Cells {
    fn of(cell: u32) -> Cells {
        let mut cells = Cells::default();
        cells.insert(cell);
        cells
    }

    fn has(&self, cell: u32) -> bool {
        match cell {
            0..64 => self.low >> cell & 1 == 1,
            _ => self.high.contains(&cell),
        }
    }

    fn insert(&mut self, cell: u32) {
        match cell {
            0..64 => self.low |= 1 << cell,
            _ => self.high.push(cell),
        }
    }
}

/// Addresses are already uniform digests.
#[derive(Default)]
struct Prefix(u64);

impl Hasher for Prefix {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        if let Some(first) = bytes.first_chunk() {
            self.0 = u64::from_le_bytes(*first);
        }
    }

    fn write_usize(&mut self, _: usize) {}
}

type Memo = HashMap<[u8; 32], Uses, BuildHasherDefault<Prefix>>;

/// A daily process followed so far.
struct Path {
    namespace: CodeId,
    key: Val,
    start: i64,
    persistence: Num,
    values: Vec<f64>,
    words: rng::Words,
    /// Names the process in every run of the world.
    mark: u64,
    trace_prefix: Option<Vec<u8>>,
}

/// Branches taken in an exact enumeration, outermost first.
#[derive(Clone, Debug, Default)]
pub struct Tape {
    choices: Vec<(u32, u32)>,
    next: usize,
}

impl Tape {
    /// Moves to the next leaf. False when every leaf has been visited.
    pub fn advance(&mut self) -> bool {
        while let Some((choice, count)) = self.choices.last_mut() {
            if *choice + 1 < *count {
                *choice += 1;
                return true;
            }
            self.choices.pop();
        }
        false
    }
}

/// An update made before. The engine hears of each site once per scenario cell,
/// so that it can report the fit there.
struct Known {
    used: Arc<FitUse>,
    cell: u32,
    posterior: Val,
}

/// A repeatable call of the current world.
struct Called {
    /// The cell that made it.
    cell: u32,
    code: CodeId,
    args: Vec<Val>,
    result: Answer,
    /// What its sites produced, while someone watches.
    seen: Vec<Seen>,
    /// The hidden inputs it read, while someone keeps them.
    beliefs: Vec<Belief>,
    fits: Vec<Arc<FitUse>>,
    /// Whether its beliefs were kept.
    full: bool,
}

/// What a call gave.
#[derive(Clone)]
enum Answer {
    One(Val),
    /// One lane of what several worlds gave together. The lane must be live.
    Lane(Wide, usize),
}

impl Answer {
    fn value(&self) -> Val {
        match self {
            Answer::One(value) => value.clone(),
            Answer::Lane(all, lane) => all.lane(*lane),
        }
    }
}

/// A call with fixed arguments, and its rows for the chunk of worlds at hand.
struct Link {
    code: CodeId,
    args: Vec<Val>,
    vector: Arc<Vector>,
    chunk: Arc<Chunk>,
    /// New rows by world.
    fresh: Vec<(usize, Row)>,
    /// The only row of a call that no world changes.
    steady: Option<Row>,
    /// Fits already announced, by cell.
    announced: Vec<(Arc<FitUse>, u32)>,
}

/// Two links and the worlds of this chunk where they agree.
struct Couple {
    ends: (usize, usize),
    pairs: Arc<Pairs>,
    fresh: Vec<usize>,
}

/// A recorded call of this world. One that was answered from a row still owes
/// its draws.
struct Held {
    link: usize,
    cell: u32,
    owed: bool,
}

/// Reuse of recorded calls. Everything here is private to one machine until
/// [`Machine::harvest`].
struct Reuse<'p> {
    bank: &'p Bank<'p>,
    /// Size of the population, which decides how much of a chunk exists.
    worlds: usize,
    chunk: usize,
    links: Vec<Link>,
    couples: Vec<Couple>,
}

impl Reuse<'_> {
    /// The place of a couple, which first finds where its links are known to
    /// agree.
    fn couple(&mut self, a: usize, b: usize) -> usize {
        let ends = (a.min(b), a.max(b));
        self.couples.iter().position(|c| c.ends == ends).unwrap_or_else(|| {
            let (a, b) = (&self.links[ends.0].vector, &self.links[ends.1].vector);
            let pairs = self.bank.pairs(a, b, self.chunk, self.worlds);
            self.couples.push(Couple { ends, pairs, fresh: Vec::new() });
            self.couples.len() - 1
        })
    }
}

/// Calls that one world remembers.
const KEPT: usize = 16;

const LINKS: usize = 64;
/// Most arguments one code may be recorded with, so that a call whose arguments
/// vary by world does not crowd out the others.
const LINKS_PER_CODE: usize = 16;

/// The state of one world. A machine works on one at a time, and may keep
/// several to take turns.
struct Lane {
    world: i64,
    memo: Memo,
    paths: Vec<Path>,
    calls: Vec<Called>,
    /// Numbers the current run, or the call being remembered.
    scope: u64,
    scopes: u64,
    weight: Num,
    scored: bool,
    observed: Vec<SiteId>,
    acted: Option<(PolicyId, Val, Val)>,
    verdict: Option<Verdict>,
    beliefs: Option<Vec<Belief>>,
    /// Values by site in the current run, while someone watches.
    watch: Option<Watch>,
    /// Their sums, for the whole world.
    watched: Vec<Tally>,
    /// Fits used in this world, in order.
    fitted: Vec<Arc<FitUse>>,
    held: Vec<Held>,
    owing: bool,
    /// Families drawn in outside every held call, by cell.
    loose: Vec<(u32, u32)>,
    /// A recorded call is running, so everything inside belongs to it.
    inside: bool,
}

impl Lane {
    fn new() -> Lane {
        Lane {
            world: 0,
            memo: Memo::default(),
            paths: Vec::new(),
            calls: Vec::new(),
            scope: 0,
            scopes: 0,
            weight: Num::ONE,
            scored: false,
            observed: Vec::new(),
            acted: None,
            verdict: None,
            beliefs: None,
            watch: None,
            watched: Vec::new(),
            fitted: Vec::new(),
            held: Vec::new(),
            owing: false,
            loose: Vec::new(),
            inside: false,
        }
    }

    fn enter(&mut self, world: i64) {
        self.world = world;
        self.memo.clear();
        self.paths.clear();
        self.calls.clear();
        self.fitted.clear();
        self.held.clear();
        self.loose.clear();
        self.owing = false;
        self.inside = false;
        self.reset();
        self.watched.clear();
    }

    fn reset(&mut self) {
        self.settle();
        self.new_scope();
        if let Some(beliefs) = &mut self.beliefs {
            beliefs.clear();
        }
        self.weight = Num::ONE;
        self.acted = None;
        self.verdict = None;
    }

    fn new_scope(&mut self) {
        self.scopes += 1;
        self.scope = self.scopes;
    }

    fn settle(&mut self) {
        let weight = self.weight.to_f64();
        let mut runs: Vec<Tally> = Vec::new();
        for Seen { spot, number, .. } in self.watch.iter_mut().flat_map(Watch::drain) {
            let sums = number.map(|v| (v, v * v));
            match runs.iter_mut().find(|t| t.spot == spot) {
                Some(run) => {
                    run.count += 1;
                    run.sums = run.sums.zip(sums).map(|((s, q), (t, r))| (s + t, q + r));
                }
                None => runs.push(Tally { spot, count: 1, sums, weight, mixed: false }),
            }
        }
        for run in runs {
            match self.watched.iter_mut().find(|t| t.spot == run.spot) {
                Some(known) => known.mixed |= Tally { mixed: known.mixed, ..run } != *known,
                None => self.watched.push(run),
            }
        }
    }

    /// Notes what a site produced. `source` is the address of a draw, or tells
    /// apart the inputs of anything else.
    fn see(&mut self, op: &Op, source: u64, value: &Val) {
        let Some(watch) = &mut self.watch else { return };
        let spot = match op {
            Op::Latent(id) => Spot::Latent(*id),
            _ => match op.site() {
                Some(site) => Spot::Site(site),
                None => return,
            },
        };
        let number = match value {
            Val::Num(value) => Some(value.to_f64()),
            Val::Bool(value) => Some(f64::from(u8::from(*value))),
            _ => None,
        };
        // Sensors of several hidden states share the noise at one address.
        let own = number.map_or_else(|| fingerprint(value), f64::to_bits);
        watch.add(Seen { spot, mark: mix(source, own), number });
    }
}

/// What starting a call finds.
enum Begun {
    /// Its value, known without running it, and its place among the calls
    /// remembered if it has one.
    Known(Answer, usize),
    /// Nothing to remember.
    Plain,
    /// To run once for all worlds.
    Fixed,
    /// To run and remember.
    Kept(Box<Pending>),
}

/// A call that is running, and what to restore after it.
struct Pending {
    args: Vec<Val>,
    link: Option<usize>,
    believing: bool,
    before: Option<Watch>,
    recording: bool,
    calls: usize,
    scope: u64,
    beliefs: usize,
    fitted: usize,
}

pub struct Machine<'p> {
    program: &'p Program,
    inputs: &'p Inputs,
    engine: &'p dyn Engine,
    /// Per machine, so that threads never contend on their counts.
    constants: Vec<Val>,
    /// Values of fixed codes without parameters, under the current scales. A
    /// table is built once, and every use of it is the same list.
    fixed: Vec<Option<Val>>,
    data: Vec<Option<Val>>,
    stack: Vec<Val>,
    lane: Box<Lane>,
    /// Laws of uncertain constants. They never change.
    latents: Vec<Option<Arc<Dist>>>,
    /// Fits survive from world to world.
    fits: Vec<Known>,
    stream: Stream,
    pub tape: Tape,
    mass: Rational,
    scenario: Vec<Option<u32>>,
    /// Axes that a prior draws. They are hidden state of one world, so they do
    /// not tell cells apart.
    bound: Vec<bool>,
    /// The scenario without the bound axes, which `cell` numbers.
    chosen: Vec<Option<u32>>,
    cell: u32,
    /// Every distinct choice met, so that each has its own number.
    cells: BTreeMap<Vec<Option<u32>>, u32>,
    roles: Vec<Role>,
    scales: Scales,
    trace: Option<blake3::Hasher>,
    /// The one member that `by_scenario` evaluates, by axis.
    focus: Vec<Option<u32>>,
    reuse: Option<Reuse<'p>>,
    /// Worlds that run together.
    shared: lanes::Shared,
    /// Compiled stretches of code, for groups of worlds.
    kernels: Option<&'p Kernels<'p>>,
}

/// One address was read two ways in one scenario cell.
fn clash(address: [u8; 32], known: &Draw, law: Arc<Dist>) -> Box<Fault> {
    let same = Arc::ptr_eq(&known.law, &law) || known.law == law;
    let what = if same { "two release dates" } else { "two laws" };
    let message = format!("One draw address was used with {what} in one world.");
    let mut fault = Fault::new(Code::EKey, Phase::Vm, message)
        .context("address", &blake3::Hash::from(address).to_hex()[..16])
        .context("first", Val::Law(known.law.clone()))
        .context("second", Val::Law(law));
    fault.other = known.site;
    fault
}

fn broken(what: &str) -> Box<Fault> {
    Fault::internal(format!("The machine found {what}."))
}

impl<'p> Machine<'p> {
    pub fn new(program: &'p Program, inputs: &'p Inputs, engine: &'p dyn Engine) -> Self {
        let module = &program.module;
        Machine {
            program,
            inputs,
            engine,
            constants: module.constants.iter().map(Val::constant).collect(),
            fixed: vec![None; module.codes.len()],
            data: inputs.data.clone(),
            stack: Vec::with_capacity(64),
            lane: Box::new(Lane::new()),
            latents: vec![None; module.latents.len()],
            fits: Vec::new(),
            stream: Stream::blank(),
            tape: Tape::default(),
            mass: Rational::ONE,
            scenario: vec![None; module.axes.len()],
            bound: vec![false; module.axes.len()],
            chosen: vec![None; module.axes.len()],
            cell: 0,
            cells: BTreeMap::from([(vec![None; module.axes.len()], 0)]),
            roles: vec![Role::Natural; module.policies.len()],
            scales: Arc::from([]),
            trace: None,
            focus: vec![None; module.axes.len()],
            reuse: None,
            shared: lanes::Shared::default(),
            kernels: None,
        }
    }

    // ---- control by the engine ----------------------------------------

    /// Starts a fresh world. Draws are forgotten and interventions stay.
    pub fn enter(&mut self, world: i64) {
        self.stack.clear();
        self.tape.next = 0;
        self.mass = Rational::ONE;
        self.bound.fill(false);
        self.lane.enter(world);
        self.arrive(world);
    }

    /// Starts another run in the same world, which keeps its draws.
    pub fn reset(&mut self) {
        self.lane.reset();
        self.stack.clear();
    }

    pub fn set_scenario(&mut self, scenario: &[Option<u32>]) {
        self.scenario.clear();
        self.scenario.extend(scenario);
        self.renumber();
    }

    /// Restricts `by_scenario` to one member of each chosen axis. The others get
    /// a placeholder, so evidence in one stratum never weighs another.
    pub fn set_focus(&mut self, focus: &[Option<u32>]) {
        self.focus.clear();
        self.focus.extend(focus);
    }

    fn renumber(&mut self) {
        let unbound = self.scenario.iter().zip(&self.bound);
        self.chosen.clear();
        self.chosen.extend(unbound.map(|(member, bound)| member.filter(|_| !bound)));
        self.cell = match self.cells.get(self.chosen.as_slice()) {
            Some(cell) => *cell,
            None => {
                let next = self.cells.len() as u32;
                self.cells.insert(self.chosen.clone(), next);
                next
            }
        };
    }

    pub fn set_role(&mut self, policy: PolicyId, role: Role) {
        self.roles[policy.index()] = role;
    }

    pub fn set_scales(&mut self, scales: Scales) {
        if self.scales != scales {
            self.fixed.fill(None);
        }
        self.scales = scales;
    }

    /// Starts keeping hidden draws for later analysis.
    pub fn keep_beliefs(&mut self) {
        self.lane.beliefs = Some(Vec::new());
    }

    /// The hidden inputs that this run read, in order. One may appear twice.
    pub fn beliefs(&self) -> &[Belief] {
        self.lane.beliefs.as_deref().unwrap_or_default()
    }

    /// Starts keeping the values that each site produces in a run.
    pub fn keep_watch(&mut self) {
        self.lane.watch = Some(Watch::default());
    }

    /// What each site produced in this world, over all runs so far.
    pub fn watched(&mut self) -> &[Tally] {
        self.lane.settle();
        &self.lane.watched
    }

    /// Starts hashing every draw of the next world, for replay.
    pub fn start_trace(&mut self) {
        self.trace = Some(blake3::Hasher::new());
    }

    pub fn trace(&self) -> Option<String> {
        self.trace.as_ref().map(|hash| hash.finalize().to_hex().to_string())
    }

    /// Probability of the current leaf in an exact enumeration.
    pub fn mass(&self) -> Rational {
        self.mass
    }

    /// Product of all observation factors in this run.
    pub fn weight(&self) -> Num {
        self.lane.weight
    }

    /// Whether any factor so far was a number instead of an event.
    pub fn scored(&self) -> bool {
        self.lane.scored
    }

    /// Forgets the observations met, so that the next run is judged alone.
    pub fn clear_evidence(&mut self) {
        self.lane.observed.clear();
        self.lane.scored = false;
    }

    /// Observation sites reached so far, in order of first use.
    pub fn observed(&self) -> &[SiteId] {
        &self.lane.observed
    }

    /// The view and action of the decision, if this run reached it.
    pub fn acted(&self) -> Option<(&Val, &Val)> {
        self.lane.acted.as_ref().map(|(_, view, action)| (view, action))
    }

    pub fn take_verdict(&mut self) -> Option<Verdict> {
        self.lane.verdict.take()
    }

    /// Runs suspended code with extra arguments.
    pub fn run(&mut self, closure: &Closure, args: &[Val]) -> Run<Val> {
        let base = self.stack.len();
        self.stack.extend_from_slice(args);
        let code = &self.program.module.codes[closure.code.index()];
        self.stack.resize(base + code.slots.len(), Val::Unit);
        for (capture, value) in code.captures.iter().zip(closure.captured.iter()) {
            self.stack[base + capture.inner.index()] = value.clone();
        }
        self.execute(closure.code, base)
    }

    /// Runs a definition, which captures nothing.
    pub fn call(&mut self, code: CodeId, args: &[Val]) -> Run<Val> {
        self.run(&Closure { code, captured: Arc::from([]) }, args)
    }

    /// The action a plan takes at a view.
    pub fn follow(&mut self, plan: &Plan, view: &Val) -> Run<Val> {
        match plan {
            Plan::Table { views, actions } => views
                .iter()
                .position(|v| v == view)
                .map(|index| actions[index].clone())
                .ok_or_else(|| broken("a view outside the candidate table")),
            Plan::Rule { candidate, param } => {
                self.call(*candidate, &[param.clone(), view.clone()])
            }
        }
    }

    // ---- interpreter --------------------------------------------------

    fn pop(&mut self) -> Run<Val> {
        self.stack.pop().ok_or_else(|| broken("an empty stack"))
    }

    fn number(&mut self) -> Run<Num> {
        match self.pop()? {
            Val::Num(value) => Ok(value),
            _ => Err(broken("something else where a number belongs")),
        }
    }

    fn truth(&mut self) -> Run<bool> {
        match self.pop()? {
            Val::Bool(value) => Ok(value),
            _ => Err(broken("something else where a truth value belongs")),
        }
    }

    fn date(&mut self) -> Run<i64> {
        match self.pop()? {
            Val::Date(day) => Ok(day),
            _ => Err(broken("something else where a date belongs")),
        }
    }

    fn law(&mut self) -> Run<Arc<Dist>> {
        match self.pop()? {
            Val::Law(law) => Ok(law),
            _ => Err(broken("something else where a law belongs")),
        }
    }

    fn take_shared(&mut self, count: usize) -> Run<Arc<[Val]>> {
        let at = self.stack.len().checked_sub(count).ok_or_else(|| broken("a short stack"))?;
        Ok(self.stack.drain(at..).collect())
    }

    fn take(&mut self, count: usize) -> Run<Vec<Val>> {
        let at = self.stack.len().checked_sub(count).ok_or_else(|| broken("a short stack"))?;
        Ok(self.stack.split_off(at))
    }

    fn close(&self, code: CodeId, base: usize) -> Closure {
        let captures = &self.program.module.codes[code.index()].captures;
        let captured = captures.iter().map(|c| self.stack[base + c.outer.index()].clone());
        Closure { code, captured: captured.collect() }
    }

    /// Runs code whose arguments are on top of the stack.
    fn enter_block(&mut self, code: CodeId, outer: usize) -> Run<Val> {
        let block = &self.program.module.codes[code.index()];
        let base = self.stack.len() - block.params as usize;
        self.stack.resize(base + block.slots.len(), Val::Unit);
        for capture in &block.captures {
            let value = self.stack[outer + capture.outer.index()].clone();
            self.stack[base + capture.inner.index()] = value;
        }
        self.execute(code, base)
    }

    fn enter_call(&mut self, code: CodeId) -> Run<Val> {
        let shape = &self.program.module.codes[code.index()];
        let base = self.stack.len() - shape.params as usize;
        let slots = shape.slots.len();
        match self.begin(code, base)? {
            Begun::Known(answer, _) => Ok(answer.value()),
            Begun::Plain => {
                self.stack.resize(base + slots, Val::Unit);
                self.execute(code, base)
            }
            Begun::Fixed => {
                self.stack.resize(base + slots, Val::Unit);
                let value = self.execute(code, base)?;
                self.fixed[code.index()] = Some(value.clone());
                Ok(value)
            }
            Begun::Kept(pending) => {
                self.stack.resize(base + slots, Val::Unit);
                let value = self.execute(code, base)?;
                self.finish(code, *pending, Answer::One(value.clone()));
                Ok(value)
            }
        }
    }

    /// Starts a call whose arguments are the stack from `base`. A known value
    /// takes them.
    fn begin(&mut self, code: CodeId, base: usize) -> Run<Begun> {
        let facts = &self.program.facts[code.index()];
        // Nothing in it is ever watched, so a watched run misses nothing.
        if base == self.stack.len() && facts.fixed() {
            return Ok(match &self.fixed[code.index()] {
                Some(known) => Begun::Known(Answer::One(known.clone()), usize::MAX),
                None => Begun::Fixed,
            });
        }
        if !facts.repeatable() {
            return Ok(Begun::Plain);
        }
        let args = &self.stack[base..];
        let recording = self.lane.inside;
        let known =
            self.lane.calls.iter().position(|c| {
                c.code == code && (c.full || !recording) && c.args.as_slice() == args
            });
        if let Some(place) = known {
            let known = &self.lane.calls[place];
            self.lane.fitted.extend_from_slice(&known.fits);
            let result = known.result.clone();
            if let Some(watch) = &mut self.lane.watch {
                known.seen.iter().for_each(|s| watch.add(*s));
            }
            if let Some(beliefs) = &mut self.lane.beliefs {
                beliefs.extend_from_slice(&known.beliefs);
            }
            self.stack.truncate(base);
            return Ok(Begun::Known(result, place));
        }
        // A fit behind a call that another cell remembered is not announced in
        // this one. A row could not tell, so such a call runs.
        let cell = self.cell;
        let plain = self.lane.calls.iter().all(|c| c.cell == cell || c.fits.is_empty());
        let link = if plain && self.reuse.is_some() { self.link(code, base) } else { None };
        if let Some(link) = link
            // A row does not say what its sites produced.
            && self.lane.watch.is_none()
            && let Some(row) = self.answer(link)
        {
            for fit in row.fits.iter() {
                self.announce(link, fit)?;
            }
            if let Some(beliefs) = &mut self.lane.beliefs {
                beliefs.extend_from_slice(&row.beliefs);
            }
            let args = self.stack.split_off(base);
            let place = self.lane.calls.len();
            if place < KEPT {
                self.lane.calls.push(Called {
                    cell,
                    code,
                    args,
                    result: Answer::One(row.result.clone()),
                    seen: Vec::new(),
                    beliefs: row.beliefs.to_vec(),
                    fits: row.fits.to_vec(),
                    full: true,
                });
            }
            return Ok(Begun::Known(Answer::One(row.result), place));
        }
        let args = self.stack[base..].to_vec();
        // A row keeps its beliefs, whether or not anyone looks now.
        let believing = self.lane.beliefs.is_some();
        if link.is_some() {
            self.lane.beliefs.get_or_insert_default();
            self.lane.inside = true;
        }
        let pending = Pending {
            args,
            link,
            believing,
            before: self.lane.watch.as_mut().map(std::mem::take),
            recording,
            calls: self.lane.calls.len(),
            scope: self.lane.scope,
            beliefs: self.beliefs().len(),
            fitted: self.lane.fitted.len(),
        };
        // A scope of its own records every input the call reads.
        self.lane.new_scope();
        Ok(Begun::Kept(Box::new(pending)))
    }

    /// Remembers what a call gave.
    fn finish(&mut self, code: CodeId, pending: Pending, result: Answer) {
        let Pending { args, link, recording, .. } = pending;
        self.lane.scope = pending.scope;
        let beliefs = self.beliefs()[pending.beliefs..].to_vec();
        // This result stands for every call made on the way to it.
        self.lane.calls.truncate(pending.calls);
        let mut seen = Vec::new();
        if let (Some(watch), Some(before)) = (&mut self.lane.watch, pending.before) {
            seen = std::mem::replace(watch, before).seen;
            seen.iter().for_each(|s| watch.add(*s));
        }
        let mut fits: Vec<Arc<FitUse>> = Vec::new();
        for fit in &self.lane.fitted[pending.fitted..] {
            if !fits.iter().any(|known| Arc::ptr_eq(known, fit)) {
                fits.push(fit.clone());
            }
        }
        if let Some(link) = link {
            self.lane.inside = false;
            if !pending.believing {
                self.lane.beliefs = None;
            }
            let row = || Row {
                result: result.value(),
                beliefs: beliefs.as_slice().into(),
                fits: fits.as_slice().into(),
            };
            self.record(link, row);
        }
        if self.lane.calls.len() < KEPT {
            let (cell, full) = (self.cell, recording || link.is_some());
            self.lane.calls.push(Called { cell, code, args, result, seen, beliefs, fits, full });
        }
    }

    // ---- reuse ----------------------------------------------------------

    /// Lets groups of worlds run compiled code.
    pub fn set_kernels(&mut self, kernels: Option<&'p Kernels<'p>>) {
        self.kernels = kernels;
    }

    /// Answers repeatable calls from a bank of rows, and adds to it. Only for
    /// simulated populations without a trace, in which each world is entered
    /// once.
    pub fn set_bank(&mut self, bank: &'p Bank<'p>, worlds: usize) {
        self.reuse =
            Some(Reuse { bank, worlds, chunk: usize::MAX, links: Vec::new(), couples: Vec::new() });
    }

    /// Between worlds: finds rows for the calls seen so far when another chunk
    /// begins.
    fn arrive(&mut self, world: i64) {
        let chunk = world as usize / CHUNK;
        if self.reuse.as_ref().is_none_or(|r| r.chunk == chunk) {
            return;
        }
        self.harvest();
        let Some(reuse) = &mut self.reuse else { return };
        reuse.chunk = chunk;
        for link in &mut reuse.links {
            if self.program.facts[link.code.index()].random {
                link.chunk = reuse.bank.chunk(&link.vector, chunk, reuse.worlds);
            }
        }
        for couple in &mut reuse.couples {
            let (a, b) = couple.ends;
            let (a, b) = (&reuse.links[a].vector, &reuse.links[b].vector);
            couple.pairs = reuse.bank.pairs(a, b, chunk, reuse.worlds);
        }
    }

    /// Gives everything recorded to the bank.
    pub fn harvest(&mut self) {
        let Some(reuse) = &mut self.reuse else { return };
        for link in &mut reuse.links {
            if !link.fresh.is_empty() {
                reuse.bank.add(&link.vector, std::mem::take(&mut link.fresh), reuse.worlds);
            }
        }
        for couple in &mut reuse.couples {
            if !couple.fresh.is_empty() {
                let (a, b) = couple.ends;
                let (a, b) = (reuse.links[a].vector.id, reuse.links[b].vector.id);
                reuse.bank.agree(a, b, std::mem::take(&mut couple.fresh), reuse.worlds);
            }
        }
    }

    /// The link of an outermost recordable call.
    fn link(&mut self, code: CodeId, base: usize) -> Option<usize> {
        let reuse = self.reuse.as_mut()?;
        if self.lane.inside
            || !reuse.bank.wants(reuse.chunk)
            || !self.program.facts[code.index()].recordable()
        {
            return None;
        }
        let args = &self.stack[base..];
        let own = |link: &Link| {
            link.code == code && link.args.iter().zip(args).all(|(a, b)| crate::codec::same(a, b))
        };
        if let Some(found) = reuse.links.iter().position(own) {
            return Some(found);
        }
        if reuse.links.len() >= LINKS
            || reuse.links.iter().filter(|l| l.code == code).count() >= LINKS_PER_CODE
        {
            return None;
        }
        let vector = reuse.bank.vector(code, args, &self.scales)?;
        let chunk = if self.program.facts[code.index()].random { reuse.chunk } else { 0 };
        let chunk = reuse.bank.chunk(&vector, chunk, reuse.worlds);
        reuse.links.push(Link {
            code,
            args: args.to_vec(),
            vector,
            chunk,
            fresh: Vec::new(),
            steady: None,
            announced: Vec::new(),
        });
        Some(reuse.links.len() - 1)
    }

    /// The row of a call in this world, if using it here is sound.
    fn answer(&mut self, link: usize) -> Option<Row> {
        let steady = !self.program.facts[self.reuse.as_ref()?.links[link].code.index()].random;
        let at = if steady { 0 } else { self.lane.world as usize % CHUNK };
        let reuse = self.reuse.as_mut()?;
        let own = &reuse.links[link];
        let stored = own.chunk.get(at).and_then(Option::as_ref);
        let row = stored.or(own.steady.as_ref())?.clone();
        let facts = &self.program.facts;
        let code = own.code;
        if self.lane.loose.iter().any(|(family, cell)| {
            *cell == self.cell && facts[code.index()].families.contains(family)
        }) {
            return None;
        }
        for other in self.lane.held.iter().filter(|h| h.cell == self.cell && h.link != link) {
            if !facts[reuse.links[other.link].code.index()].meets(&facts[code.index()]) {
                continue;
            }
            let couple = reuse.couple(other.link, link);
            let pairs = &reuse.couples[couple].pairs;
            let at = self.lane.world as usize % CHUNK;
            if pairs[at / 64] >> (at % 64) & 1 == 0 {
                return None;
            }
        }
        let owed = !facts[code.index()].families.is_empty();
        self.lane.held.push(Held { link, cell: self.cell, owed });
        self.lane.owing |= owed;
        Some(row)
    }

    /// Notes that a call has really run here, next to every other held call.
    fn record(&mut self, link: usize, row: impl FnOnce() -> Row) {
        let (world, cell) = (self.lane.world as usize, self.cell);
        let Some(reuse) = &mut self.reuse else { return };
        let facts = &self.program.facts;
        let code = reuse.links[link].code;
        for other in self.lane.held.iter().filter(|h| h.cell == cell && h.link != link) {
            if !facts[reuse.links[other.link].code.index()].meets(&facts[code.index()]) {
                continue;
            }
            let place = reuse.couple(other.link, link);
            let couple = &mut reuse.couples[place];
            if couple.fresh.last() != Some(&world) {
                couple.fresh.push(world);
            }
        }
        self.lane.held.push(Held { link, cell, owed: false });
        let steady = !facts[code.index()].random;
        let (at, chunk) = if steady { (0, 0) } else { (world, world / CHUNK) };
        let own = &mut reuse.links[link];
        let known = own.chunk.get(at % CHUNK).is_some_and(Option::is_some)
            || own.fresh.iter().rev().take(LANES).any(|(known, _)| *known == at);
        if !known {
            let row = row();
            if reuse.bank.admit(chunk, &row) {
                if steady {
                    own.steady = Some(row.clone());
                }
                own.fresh.push((at, row));
            }
        }
    }

    /// Says that this cell uses a fit, as making it would have. Once per chunk
    /// is enough.
    fn announce(&mut self, link: usize, fit: &Arc<FitUse>) -> Run<()> {
        const KEPT: usize = 64;
        let cell = self.cell;
        let Some(reuse) = &mut self.reuse else { return Ok(()) };
        let announced = &mut reuse.links[link].announced;
        if announced.iter().any(|(known, at)| *at == cell && Arc::ptr_eq(known, fit)) {
            self.lane.fitted.push(fit.clone());
            return Ok(());
        }
        if announced.len() == KEPT {
            announced.clear();
        }
        announced.push((fit.clone(), cell));
        let log = Val::List(fit.log.clone());
        self.learn(fit.family, fit.site, fit.prior.clone(), log, fit.variance).map(|_| ())
    }

    /// Called before every draw that has a family. Answered calls that could
    /// have read the same address make their draws first, in order.
    fn touch(&mut self, family: u32) -> Run<()> {
        let Some(reuse) = &self.reuse else { return Ok(()) };
        if !self.lane.inside && !self.lane.loose.contains(&(family, self.cell)) {
            self.lane.loose.push((family, self.cell));
        }
        if !self.lane.owing {
            return Ok(());
        }
        let facts = &self.program.facts;
        let meets = |held: &Held| {
            held.owed && facts[reuse.links[held.link].code.index()].families.contains(&family)
        };
        if self.lane.held.iter().any(meets) { self.repay() } else { Ok(()) }
    }

    fn repay(&mut self) -> Run<()> {
        self.lane.owing = false;
        let inside = std::mem::replace(&mut self.lane.inside, true);
        let owed: Vec<(usize, u32)> = self
            .lane
            .held
            .iter_mut()
            .filter_map(|h| std::mem::take(&mut h.owed).then_some((h.link, h.cell)))
            .collect();
        // The call ran under another cell perhaps, and nobody watches this.
        let watch = self.lane.watch.take();
        let beliefs = self.lane.beliefs.take();
        let fitted = self.lane.fitted.len();
        // They would answer from what the calls gave.
        let calls = std::mem::take(&mut self.lane.calls);
        let (scope, cell) = (self.lane.scope, self.cell);
        let chosen = self.chosen.clone();
        for (link, cell) in owed {
            self.lane.new_scope();
            self.cell = cell;
            if let Some((then, _)) = self.cells.iter().find(|(_, number)| **number == cell) {
                self.chosen.clone_from(then);
            }
            let Some(reuse) = &self.reuse else { break };
            let own = &reuse.links[link];
            let (code, args) = (own.code, own.args.clone());
            self.call(code, &args)?;
        }
        self.lane.watch = watch;
        self.lane.beliefs = beliefs;
        self.lane.fitted.truncate(fitted);
        self.lane.calls = calls;
        self.lane.scope = scope;
        self.cell = cell;
        self.chosen = chosen;
        self.lane.inside = inside;
        Ok(())
    }

    /// Runs one code to its end. Its slots start at `base`, and everything from
    /// there up is gone afterwards. Checks return `Unit`.
    fn execute(&mut self, id: CodeId, base: usize) -> Run<Val> {
        let program = self.program;
        let code = &program.module.codes[id.index()];
        let floor = base + code.slots.len();
        let mut at = 0;
        while let Some(op) = code.ops.get(at) {
            at += 1;
            match op {
                Op::Const(index)
                    if self.inputs.mode == Mode::Sampled
                        && matches!(
                            code.ops.get(at),
                            Some(Op::Binary(_, Domain::Open | Domain::Real))
                        )
                        && let Some(x) = program.real[index.index()] =>
                {
                    self.stack.push(Val::Num(Num::Real(x)));
                }
                // Reads one field without holding the whole record.
                Op::Copy(slot) | Op::Peek(slot)
                    if let Some(Op::Field(index)) = code.ops.get(at)
                        && let Val::Product(fields) = &self.stack[base + slot.index()]
                        && let Some(field) = fields.get(*index as usize) =>
                {
                    let field = field.clone();
                    self.stack.push(field);
                    at += 1;
                }
                Op::Jump(to) => at = *to as usize,
                Op::JumpUnless(to) => {
                    if !self.truth()? {
                        at = *to as usize;
                    }
                }
                _ => self.step(op, id, base).map_err(|fault| match op.site() {
                    Some(site) => fault.at(site),
                    None => fault,
                })?,
            }
        }
        let result = if self.stack.len() > floor { self.pop()? } else { Val::Unit };
        self.stack.truncate(base);
        Ok(result)
    }

    fn step(&mut self, op: &Op, own: CodeId, base: usize) -> Run<()> {
        let program = self.program;
        let module = &program.module;
        let mode = self.inputs.mode;
        // What a site read, for the one who watches it.
        let mut source = 0;
        let result = match op {
            Op::Const(id) => self.constants[id.index()].clone(),
            Op::Now => Val::Date(self.inputs.now),
            Op::Pi => Val::Num(Num::Real(std::f64::consts::PI)),
            Op::Euler => Val::Num(Num::Real(std::f64::consts::E)),
            Op::Copy(slot) | Op::Peek(slot) => self.stack[base + slot.index()].clone(),
            Op::Move(slot) => std::mem::replace(&mut self.stack[base + slot.index()], Val::Unit),
            Op::Store(slot) => {
                let value = self.pop()?;
                self.stack[base + slot.index()] = value;
                return Ok(());
            }
            Op::Drop => {
                self.pop()?;
                return Ok(());
            }
            Op::Field(index) => match self.pop()? {
                Val::Product(fields) => fields
                    .get(*index as usize)
                    .cloned()
                    .ok_or_else(|| broken("a record without that field"))?,
                _ => return Err(broken("a field of something else")),
            },
            Op::Product { count, .. } => Val::Product(self.take_shared(*count as usize)?),
            Op::List(count) => Val::List(self.take_shared(*count as usize)?),
            Op::Variant { tag, count: 0 } => Val::Variant(*tag, None),
            Op::Variant { tag, count } => {
                Val::Variant(*tag, Some(self.take_shared(*count as usize)?))
            }
            Op::Unpack(parts) => {
                let whole = self.pop()?;
                let fields: &[Val] = match &whole {
                    Val::Product(fields) | Val::Variant(_, Some(fields)) => fields,
                    Val::By(parts) => parts.1.as_slice(),
                    _ => &[],
                };
                if fields.len() != parts.len() {
                    return Err(broken("a value with other parts"));
                }
                self.stack.extend_from_slice(fields);
                return Ok(());
            }
            Op::Test { slot, path, tag } => {
                let mut value = &self.stack[base + slot.index()];
                for index in path {
                    let fields: &[Val] = match value {
                        Val::Product(fields) | Val::Variant(_, Some(fields)) => fields,
                        Val::By(parts) => parts.1.as_slice(),
                        _ => &[],
                    };
                    value = fields
                        .get(*index as usize)
                        .ok_or_else(|| broken("a value with other parts"))?;
                }
                Val::Bool(match value {
                    Val::Bool(value) => u32::from(*value) == *tag,
                    Val::Variant(own, _) => own == tag,
                    Val::By(parts) => u32::from(parts.1.is_none()) == *tag,
                    _ => return Err(broken("a value without a tag")),
                })
            }
            Op::Jump(_) | Op::JumpUnless(_) => return Err(broken("a jump out of place")),
            Op::Call(code) => self.enter_call(*code)?,
            Op::Not => Val::Bool(!self.truth()?),
            Op::Negate(domain) => Val::Num(negate(self.number()?, *domain, mode)?),
            Op::Binary(op, domain) => {
                let (b, a) = (self.pop()?, self.pop()?);
                match (a, b) {
                    (Val::Num(a), Val::Num(b)) => match op {
                        Binary::Add
                        | Binary::Sub
                        | Binary::Mul
                        | Binary::Div
                        | Binary::Max
                        | Binary::Min
                        | Binary::Pow => Val::Num(arithmetic(*op, a, b, *domain, mode)?),
                        _ => Val::Bool(compare(*op, a, b, *domain, mode)?),
                    },
                    (Val::Date(a), Val::Date(b)) if *op == Binary::Max => Val::Date(a.max(b)),
                    (Val::Date(a), Val::Date(b)) if *op == Binary::Min => Val::Date(a.min(b)),
                    _ => return Err(broken("operands that are not numbers")),
                }
            }
            Op::Pure(op) => self.pure(*op)?,
            Op::Law(law, count) => {
                let args = self.take(*count as usize)?;
                laws::law(*law, args)?
            }
            Op::Event(Timing::Latent) => Val::Event(Timing::Latent, 0),
            Op::Event(timing) => Val::Event(*timing, self.date()?),
            Op::Narrow(ty) => {
                let value = self.pop()?;
                if self.satisfies(*ty, &value)? { Val::some(value) } else { Val::NONE }
            }
            Op::Mark(source) => {
                if self.scales.is_empty() {
                    return Ok(());
                }
                let value = self.pop()?;
                match (self.scales.iter().find(|(s, _)| s == source), value) {
                    (Some((_, factor)), Val::Num(value)) => {
                        let factor = Num::Rat(*factor);
                        let op = Binary::Mul;
                        Val::Num(arithmetic(op, value, factor, Domain::Rat, mode)?)
                    }
                    (_, value) => value,
                }
            }
            Op::Fold(step) => {
                let mut state = self.pop()?;
                let items = self.rows()?;
                for item in items.iter() {
                    self.stack.push(state);
                    self.stack.push(item.clone());
                    state = self.enter_block(*step, base)?;
                }
                state
            }
            Op::Scan(step) => {
                let mut state = self.pop()?;
                let items = self.rows()?;
                let mut states = Vec::with_capacity(items.len());
                for item in items.iter() {
                    self.stack.push(state);
                    self.stack.push(item.clone());
                    state = self.enter_block(*step, base)?;
                    states.push(state.clone());
                }
                Val::List(states.into())
            }
            Op::Map(step) => {
                let items = self.rows()?;
                let mut results = Vec::with_capacity(items.len());
                for item in items.iter() {
                    self.stack.push(item.clone());
                    results.push(self.enter_block(*step, base)?);
                }
                Val::List(results.into())
            }
            Op::Data(hook) => self.data[hook.index()].clone().ok_or_else(|| {
                Fault::new(Code::EData, Phase::Data, "A model read data that was not supplied.")
                    .context("hook", &module.hooks[hook.index()].id)
            })?,
            Op::Sample(site) => {
                let event = match self.pop()? {
                    Val::Event(timing, day) => (timing, day),
                    _ => return Err(broken("something else where a draw time belongs")),
                };
                let law = self.law()?;
                let key = self.pop()?;
                self.touch(program.families.sample[own.index()])?;
                self.locate(rng::SAMPLE, "", &module.codes[own.index()].namespace);
                self.key(&key, *site)?;
                self.draw(law, Some(event), Some(*site), None)?
            }
            Op::Believe(site) => {
                let law = self.law()?;
                let key = self.pop()?;
                self.touch(program.families.believe[own.index()])?;
                self.locate(rng::BELIEVE, "", &module.codes[own.index()].namespace);
                self.key(&key, *site)?;
                self.draw(law, None, Some(*site), Some(Group::Believe(*site)))?
            }
            Op::Ar1(site) => {
                let persistence = self.number()?;
                let (day, start) = (self.date()?, self.date()?);
                let key = self.pop()?;
                let (value, mark) = self.walk(own, *site, key, start, day, persistence)?;
                source = mark;
                Val::Num(Num::Real(value))
            }
            Op::Measure(sensor, site) => {
                let release = self.date()?;
                let hidden = self.pop()?;
                let key = self.pop()?;
                let family = program.families.sensor[sensor.index()];
                let sensor = &module.sensors[sensor.index()];
                self.stack.push(hidden);
                let law = match self.enter_call(sensor.kernel)? {
                    Val::Law(law) => law,
                    _ => return Err(broken("a sensor without a law")),
                };
                self.touch(family)?;
                self.locate(rng::SAMPLE, "omen/sensor:", &sensor.id);
                self.key(&key, *site)?;
                self.measure(law, release, *site)?
            }
            Op::Latent(id) => {
                let law = match &self.latents[id.index()] {
                    Some(law) => law.clone(),
                    None => {
                        let latent = &module.latents[id.index()];
                        let Val::Law(law) = self.call(latent.law, &[])? else {
                            return Err(broken("an uncertain constant without a law"));
                        };
                        self.latents[id.index()] = Some(law.clone());
                        law
                    }
                };
                self.locate(rng::BELIEVE, "omen/latent:", "");
                put_str(&module.latents[id.index()].id, self.stream.buffer());
                self.draw(law, None, None, Some(Group::Latent(*id)))?
            }
            Op::Scenario(axis, _) => match self.scenario[axis.index()] {
                Some(member) => Val::Variant(member, None),
                None => return Err(broken("a scenario that nothing chose")),
            },
            Op::Observe(site) => {
                let factor = match self.pop()? {
                    Val::Bool(true) => Num::ONE,
                    Val::Bool(false) => Num::ZERO,
                    Val::Num(value) if value.order(Num::ZERO).is_ge() => {
                        self.lane.scored = true;
                        value
                    }
                    Val::Num(_) => {
                        return Err(Fault::numeric("A likelihood weight is negative."));
                    }
                    _ => return Err(broken("an observation of something else")),
                };
                let domain = Domain::Open;
                self.lane.weight = arithmetic(Binary::Mul, self.lane.weight, factor, domain, mode)?;
                if !self.lane.observed.contains(site) {
                    self.lane.observed.push(*site);
                }
                Val::Unit
            }
            Op::Act(policy, _) => {
                let view = self.pop()?;
                self.pop()?;
                if self.lane.acted.is_some() {
                    let message = "A policy acted twice in one world.";
                    return Err(Fault::new(Code::EPolicy, Phase::Infer, message));
                }
                let action = match self.roles[policy.index()].clone() {
                    Role::Natural => self.natural(*policy, view.clone())?,
                    Role::Act(plan) | Role::Everywhere(plan) => self.follow(&plan, &view)?,
                };
                self.lane.acted = Some((*policy, view, action.clone()));
                action
            }
            Op::Shadow(policy, _) => {
                let view = self.pop()?;
                if self.lane.watch.is_some() {
                    source = fingerprint(&view);
                }
                match self.roles[policy.index()].clone() {
                    Role::Everywhere(plan) => self.follow(&plan, &view)?,
                    _ => self.natural(*policy, view)?,
                }
            }
            Op::Natural(policy, model) => {
                let role = std::mem::take(&mut self.roles[policy.index()]);
                let result = self.enter_block(*model, base);
                self.roles[policy.index()] = role;
                result?
            }
            Op::Oracle(model, _) => self.enter_block(*model, base)?,
            Op::Stratify(axis, model, _) => {
                let before = self.scenario[axis.index()];
                let mut table = Vec::new();
                for member in 0..module.axes[axis.index()].members.len() {
                    if self.focus[axis.index()].is_some_and(|only| only as usize != member) {
                        table.push(Val::Unit);
                        continue;
                    }
                    self.scenario[axis.index()] = Some(member as u32);
                    self.renumber();
                    table.push(self.enter_block(*model, base)?);
                }
                self.scenario[axis.index()] = before;
                self.renumber();
                Val::Strata(table.into())
            }
            Op::Prior(axis, model, site) => {
                let weights = self.pop()?;
                let members = module.axes[axis.index()].members.len() as i64;
                let members = (0..members).map(|m| Val::Num(Num::int(m))).collect();
                let law = match laws::law(Law::Categorical, vec![Val::List(members), weights])? {
                    Val::Law(law) => law,
                    _ => return Err(broken("a prior without a law")),
                };
                self.locate(rng::BELIEVE, "omen/prior:", "");
                put_str(&module.axes[axis.index()].id, self.stream.buffer());
                let group = Some(Group::Prior(*axis));
                let member = self.draw(law, None, Some(*site), group)?;
                let member = member.number().and_then(Num::to_i64).unwrap_or(0) as u32;
                let before = self.scenario[axis.index()].replace(member);
                let was = std::mem::replace(&mut self.bound[axis.index()], true);
                self.renumber();
                let result = self.enter_block(*model, base);
                self.scenario[axis.index()] = before;
                self.bound[axis.index()] = was;
                self.renumber();
                result?
            }
            Op::Update(family, site) => {
                let variance = if *family == Law::Normal { Some(self.number()?) } else { None };
                let log = self.pop()?;
                let prior = self.law()?;
                self.learn(*family, *site, prior, log, variance)?
            }
            Op::Reduce(reducer, model, site) => {
                let model = self.close(*model, base);
                self.ask(Query::Reduce(*reducer, model, *site))?
            }
            Op::Monotone(model) => {
                let grid = self.pop()?;
                let model = self.close(*model, base);
                self.ask(Query::Monotone(model, grid))?
            }
            Op::Belief(model, site) => {
                let day = self.date()?;
                let model = self.close(*model, base);
                self.ask(Query::Belief(model, day, *site))?
            }
            Op::Compare(id) | Op::ByPolicy(id) => {
                let comparison = &module.comparisons[id.index()];
                let grid = match comparison.search {
                    Search::Tables => None,
                    Search::Grid { .. } => Some(self.pop()?),
                };
                let model = self.close(comparison.model, base);
                self.ask(match op {
                    Op::Compare(_) => Query::Compare(*id, model, grid),
                    _ => Query::ByPolicy(*id, model, grid),
                })?
            }
            Op::Rank(rank) => {
                let laws = self.pop()?;
                let share = if *rank == Rank::CVaR { Some(self.number()?) } else { None };
                self.ask(Query::Rank(*rank, &laws, share))?
            }
            Op::Assert => {
                let holds = self.truth()?;
                self.lane.verdict = Some(if holds {
                    Verdict::Holds
                } else {
                    Verdict::Fails { actual: Val::Bool(false), expected: None }
                });
                return Ok(());
            }
            Op::AssertEq(expected) => {
                let actual = self.pop()?;
                let expected = self.constants[expected.index()].clone();
                self.lane.verdict = Some(if actual == expected {
                    Verdict::Holds
                } else {
                    Verdict::Fails { actual, expected: Some(expected) }
                });
                return Ok(());
            }
            Op::AssertWithin { target, tolerance } => {
                let operand = |machine: &mut Self, id: &Option<ConstId>| match id {
                    Some(id) => machine.constants[id.index()]
                        .number()
                        .ok_or_else(|| broken("a bound that is not a number")),
                    None => machine.number(),
                };
                let tolerance = operand(self, tolerance)?;
                let target = operand(self, target)?;
                let actual = self.number()?;
                self.lane.verdict = Some(Verdict::Within { actual, target, tolerance });
                return Ok(());
            }
            Op::Vacuous => {
                self.lane.verdict = Some(Verdict::Skipped);
                return Ok(());
            }
        };
        if self.lane.watch.is_some() {
            match op {
                Op::Sample(_) | Op::Believe(_) | Op::Measure(..) | Op::Latent(_) => {
                    self.lane.see(op, word(&self.stream.address().0), &result);
                }
                Op::Ar1(_) | Op::Act(..) | Op::Shadow(..) | Op::Update(..) => {
                    self.lane.see(op, source, &result);
                }
                _ => {}
            }
        }
        self.stack.push(result);
        Ok(())
    }

    fn ask(&mut self, query: Query<'_>) -> Run<Val> {
        self.engine.ask(query, &self.scenario, &self.scales)
    }

    fn natural(&mut self, policy: PolicyId, view: Val) -> Run<Val> {
        self.stack.push(view);
        self.enter_call(self.program.module.policies[policy.index()].natural)
    }

    fn learn(
        &mut self,
        family: Law,
        site: SiteId,
        prior: Arc<Dist>,
        log: Val,
        variance: Option<Num>,
    ) -> Run<Val> {
        let Val::List(log) = log else { return Err(broken("a log that is not a list")) };
        let cell = self.cell;
        let used = FitUse { site, family, prior, variance, log };
        if let Some(known) = self.fits.iter().find(|k| k.cell == cell && k.used.alike(&used)) {
            self.lane.fitted.push(known.used.clone());
            return Ok(known.posterior.clone());
        }
        let FitUse { prior, log, .. } = &used;
        // A dated log holds records, whose last field is the observation.
        let bare = |item: &Val| match item {
            Val::Product(fields) => fields.last().cloned().unwrap_or(Val::Unit),
            item => item.clone(),
        };
        let plain: Arc<[Val]> = log.iter().map(bare).collect();
        let scenario = &self.chosen;
        let fit = Fit { site, prior, family, variance, log: &plain, scenario };
        let posterior = Val::Law(self.engine.fit(fit)?);
        const KEPT: usize = 64;
        let used = Arc::new(used);
        self.lane.fitted.push(used.clone());
        if self.fits.len() < KEPT {
            self.fits.push(Known { used, cell, posterior: posterior.clone() });
        }
        Ok(posterior)
    }

    fn satisfies(&mut self, ty: TypeId, value: &Val) -> Run<bool> {
        match self.program.module.types[ty.index()].layout {
            Layout::Prob(_) => match value {
                Val::Num(p) => Ok(p.order(Num::ZERO).is_ge() && p.order(Num::ONE).is_le()),
                _ => Err(broken("a probability that is not a number")),
            },
            Layout::Refined { base, predicate } => Ok(self.satisfies(base, value)?
                && self.call(predicate, std::slice::from_ref(value))? == Val::Bool(true)),
            _ => Ok(true),
        }
    }

    // ---- draws --------------------------------------------------------

    /// Starts an address. `reserved` is a prefix no module path can have.
    fn locate(&mut self, stage: &str, reserved: &str, name: &str) {
        self.stream.begin(self.inputs.seed, stage, self.lane.world, reserved, name);
    }

    fn key(&mut self, key: &Val, site: SiteId) -> Run<()> {
        let ty = self.program.module.keys[site.index()].ok_or_else(|| broken("an unkeyed site"))?;
        encode_key(&self.program.module, ty, key, self.stream.buffer())
    }

    /// Reads the address built so far, making the draw the first time.
    fn draw(
        &mut self,
        law: Arc<Dist>,
        release: Option<(Timing, i64)>,
        site: Option<SiteId>,
        group: Option<Group>,
    ) -> Run<Val> {
        let address = self.stream.seal_from(&self.shared.digests, self.shared.at).0;
        let (cell, scope) = (self.cell, self.lane.scope);
        let alike = |law: &Arc<Dist>, known: &Draw| {
            (Arc::ptr_eq(&known.law, law) || known.law == *law) && known.release == release
        };
        if let Some(entry) = self.lane.memo.get_mut(&address) {
            let found = if let Some(known) = entry.iter_mut().find(|d| d.cells.has(cell)) {
                if !alike(&law, known) {
                    return Err(clash(address, known, law));
                }
                Some(known)
            } else {
                // Another scenario is another set of worlds, so it may differ.
                let mut same = entry.iter_mut().find(|d| alike(&law, d));
                if let Some(known) = &mut same {
                    known.cells.insert(cell);
                }
                same
            };
            if let Some(known) = found {
                let fresh = std::mem::replace(&mut known.scope, scope) != scope;
                let result = known.result.clone();
                if fresh {
                    self.believed(group, &address, &result);
                }
                return Ok(result);
            }
        }
        let result = match self.inputs.mode {
            Mode::Sampled => laws::draw(&law, &self.stream)?,
            Mode::Exact => self.branch(&law)?,
        };
        self.note(&address, &law, &result);
        self.believed(group, &address, &result);
        let cells = Cells::of(cell);
        self.remember(address, Draw { law, release, result: result.clone(), cells, site, scope });
        Ok(result)
    }

    fn remember(&mut self, address: [u8; 32], draw: Draw) {
        match self.lane.memo.entry(address) {
            Entry::Occupied(entry) => entry.into_mut().rest.push(draw),
            Entry::Vacant(entry) => {
                entry.insert(Uses { first: draw, rest: Vec::new() });
            }
        }
    }

    fn believed(&mut self, group: Option<Group>, address: &[u8; 32], result: &Val) {
        let (Some(kept), Some(group)) = (&mut self.lane.beliefs, group) else { return };
        let scalar = |value: &Val| match value {
            Val::Num(value) => Some(value.to_f64()),
            Val::Bool(value) => Some(f64::from(u8::from(*value))),
            Val::Variant(tag, None) => Some(f64::from(*tag)),
            _ => None,
        };
        let address = word(address);
        if let (Val::Product(parts), Group::Believe(site)) = (result, group) {
            let parts = parts.iter().zip(0..).filter_map(|(part, n)| Some((scalar(part)?, n)));
            let part = |(value, n)| Belief { group: Group::Part(site, n), address, value };
            return kept.extend(parts.map(part));
        }
        kept.extend(scalar(result).map(|value| Belief { group, address, value }));
    }

    fn note(&mut self, address: &[u8; 32], law: &Dist, result: &Val) {
        if let Some(trace) = &mut self.trace {
            let mut bytes = address.to_vec();
            laws::descriptor(law, &mut bytes);
            bytes.extend_from_slice(result.to_string().as_bytes());
            bytes.push(0);
            trace.update(&bytes);
        }
    }

    /// Takes the next branch of an exact enumeration.
    fn branch(&mut self, law: &Dist) -> Run<Val> {
        let Some(mut support) = laws::support(law)? else {
            let shown = Val::Law(Arc::new(law.clone())).to_string();
            let message = "An exact check cannot enumerate this law.";
            return Err(Fault::new(Code::EType, Phase::Vm, message).context("law", shown));
        };
        let count = support.len() as u32;
        if self.tape.next == self.tape.choices.len() {
            self.tape.choices.push((0, count));
        }
        let (choice, known) = self.tape.choices[self.tape.next];
        self.tape.next += 1;
        if known != count {
            return Err(broken("an enumeration that changed shape"));
        }
        let (value, mass) = support.swap_remove(choice as usize);
        self.mass = self.mass.mul(mass).ok_or_else(|| {
            Fault::new(Code::EBudget, Phase::Vm, "The probability of a branch outgrew 128 bits.")
                .context("limit", "2^127")
        })?;
        Ok(value)
    }

    /// A sensor reads one base draw per key. Its law may change with the hidden
    /// input, for example between compared policies.
    fn measure(&mut self, law: Arc<Dist>, release: i64, site: SiteId) -> Run<Val> {
        let release = Some((Timing::At, release));
        if self.inputs.mode == Mode::Exact {
            return self.coupled(law, release, site);
        }
        let base = Arc::new(Dist::Named(Law::Uniform01, Vec::new()));
        let u = match self.draw(base, release, Some(site), None)? {
            Val::Num(u) => u.to_f64(),
            _ => return Err(broken("noise that is not a number")),
        };
        laws::quantile(&law, u)
    }

    /// Exact sensor noise. One uniform drives every law read at this address, so
    /// a later law splits the interval that earlier ones left open.
    fn coupled(
        &mut self,
        law: Arc<Dist>,
        release: Option<(Timing, i64)>,
        site: SiteId,
    ) -> Run<Val> {
        let Some(support) = laws::support(&law)? else {
            let message = "An exact check cannot enumerate this law.";
            return Err(Fault::new(Code::EType, Phase::Vm, message).context("law", Val::Law(law)));
        };
        let overflow = || {
            Fault::new(Code::EBudget, Phase::Vm, "The probability of a branch outgrew 128 bits.")
                .context("limit", "2^127")
        };
        let address = self.stream.seal_from(&self.shared.digests, self.shared.at).0;
        let cell = self.cell;
        let entry = self.lane.memo.get(&address);
        let used = entry.and_then(|e| e.iter().find(|d| d.cells.has(cell)));
        if let Some(known) = used.filter(|d| d.release != release) {
            let message = "One draw address was used with two release dates in one world.";
            let mut fault = Fault::new(Code::EKey, Phase::Vm, message);
            fault.other = known.site;
            return Err(fault);
        }
        // The first use holds the interval that the reads so far left open.
        let (low, high) = match entry.map(|e| &e.first.result) {
            Some(Val::Product(ends)) => {
                let end = |i: usize| ends[i].number().expect("ends are numbers").exact();
                (end(0)?, end(1)?)
            }
            _ => (Rational::ZERO, Rational::ONE),
        };
        let width = high.sub(low).ok_or_else(overflow)?;
        let mut parts = Vec::new();
        let mut from = Rational::ZERO;
        for (value, mass) in support {
            let to = from.add(mass).ok_or_else(overflow)?;
            let (a, b) = (from.max(low), to.min(high));
            if a < b {
                let share = b.sub(a).and_then(|w| w.div(width)).ok_or_else(overflow)?;
                parts.push((value, share, a, b));
            }
            from = to;
        }
        let picks = (0..parts.len() as i64).map(|i| Val::Num(Num::int(i))).collect::<Vec<_>>();
        let index = if parts.len() == 1 {
            0
        } else {
            let shares = parts.iter().map(|p| Val::Num(Num::Rat(p.1))).collect::<Vec<_>>();
            let split = Dist::Named(
                Law::Categorical,
                vec![Val::List(picks.into()), Val::List(shares.into())],
            );
            self.branch(&split)?.number().and_then(Num::to_i64).unwrap_or(0) as usize
        };
        let (value, _, a, b) = parts.swap_remove(index);
        self.note(&address, &law, &value);
        let ends = Val::Product(Arc::from([Val::Num(Num::Rat(a)), Val::Num(Num::Rat(b))]));
        let scope = self.lane.scope;
        let unused = |law| {
            let cells = Cells::of(cell);
            Draw { law, release, result: Val::Unit, cells, site: Some(site), scope }
        };
        match self.lane.memo.get_mut(&address) {
            Some(entry) => {
                entry.first.result = ends;
                let same = entry.iter_mut().find(|d| d.release == release);
                if same.map(|known| known.cells.insert(cell)).is_none() {
                    entry.rest.push(unused(law));
                }
            }
            None => self.remember(address, Draw { result: ends, ..unused(law) }),
        }
        Ok(value)
    }

    /// One seekable innovation stream per process, extended in date order.
    fn walk(
        &mut self,
        own: CodeId,
        site: SiteId,
        key: Val,
        start: i64,
        day: i64,
        persistence: Num,
    ) -> Run<(f64, u64)> {
        if self.inputs.mode == Mode::Exact {
            let message = "An exact check cannot enumerate a Gaussian process.";
            return Err(Fault::new(Code::EType, Phase::Vm, message).context("law", "ar1"));
        }
        let rho = persistence.to_f64();
        if !(-1.0 < rho && rho < 1.0) {
            let message = "A persistence lies strictly between -1 and 1.";
            return Err(Fault::numeric(message).context("persistence", rho));
        }
        let Ok(wanted) = usize::try_from(day - start) else {
            let message = "A process was read before its start.";
            return Err(Fault::numeric(message).context("days", day - start));
        };
        const LONGEST: usize = 1 << 20;
        if wanted >= LONGEST {
            let message = "A process ran for too many days.";
            return Err(Fault::new(Code::EBudget, Phase::Vm, message)
                .context("limit", LONGEST)
                .context("usage", wanted));
        }
        let found = self.lane.paths.iter().position(|p| {
            p.start == start && p.persistence == persistence && p.namespace == own && p.key == key
        });
        let index = if let Some(index) = found {
            index
        } else {
            let namespace = &self.program.module.codes[own.index()].namespace;
            self.stream.buffer().clear();
            self.key(&key, site)?;
            let prefix = rng::ar1_prefix(
                self.inputs.seed,
                self.lane.world,
                namespace,
                self.stream.buffer(),
                start,
            );
            self.lane.paths.push(Path {
                namespace: own,
                key,
                start,
                persistence,
                values: Vec::with_capacity(wanted + 1),
                words: rng::Words::at(&prefix, 0),
                mark: word(blake3::hash(&prefix).as_bytes()),
                trace_prefix: self.trace.is_some().then_some(prefix),
            });
            self.lane.paths.len() - 1
        };
        let path = &mut self.lane.paths[index];
        if let Some(value) = path.values.get(wanted) {
            return Ok((*value, mix(path.mark, wanted as u64)));
        }
        let spread = (1.0 - rho * rho).sqrt();
        while path.values.len() <= wanted {
            let word = path.words.next().expect("unbounded innovation stream");
            let z = crate::math::normal_quantile(rng::unit_uniform(word));
            let next = path.values.last().map_or(z, |last| rho * last + spread * z);
            path.values.push(next);
        }
        let value = path.values[wanted];
        let mark = mix(path.mark, wanted as u64);
        if let Some(prefix) = &path.trace_prefix {
            let address = blake3::Hasher::new()
                .update(b"omen/ar1-trace/1")
                .update(prefix)
                .update(&(wanted as u64).to_le_bytes())
                .finalize();
            let law = Dist::Named(Law::Normal, vec![Val::Num(persistence)]);
            self.note(address.as_bytes(), &law, &Val::Num(Num::Real(value)));
        }
        Ok((value, mark))
    }

    // ---- pure operations ----------------------------------------------

    fn shifted(day: i64, by: Num, sign: i64) -> Run<Val> {
        let Some(days) = by.to_i64() else {
            let message = "A date moves by a whole number of days.";
            return Err(Fault::numeric(message).context("days", Val::Num(by)));
        };
        // About a million years either way.
        const FARTHEST: i64 = 400_000_000;
        let day = days.checked_mul(sign).and_then(|d| day.checked_add(d));
        match day.filter(|d| d.abs() <= FARTHEST) {
            Some(day) => Ok(Val::Date(day)),
            None => Err(Fault::numeric("A date left the supported calendar.")),
        }
    }

    fn rows(&mut self) -> Run<Arc<[Val]>> {
        match self.pop()? {
            Val::List(items) => Ok(items),
            _ => Err(broken("a loop over something else")),
        }
    }

    fn pure(&mut self, op: Pure) -> Run<Val> {
        let mode = self.inputs.mode;
        let open = |op, a, b| arithmetic(op, a, b, Domain::Open, mode).map(Val::Num);
        Ok(match op {
            Pure::DateAdd | Pure::DateSub => {
                let by = self.number()?;
                Self::shifted(self.date()?, by, if op == Pure::DateAdd { 1 } else { -1 })?
            }
            Pure::DateDiff => {
                let (b, a) = (self.date()?, self.date()?);
                Val::Num(Num::int(a - b))
            }
            Pure::Same | Pure::Differs => {
                let (b, a) = (self.pop()?, self.pop()?);
                Val::Bool((a == b) == (op == Pure::Same))
            }
            Pure::Before | Pure::NotAfter | Pure::LaterDate => {
                let (b, a) = (self.date()?, self.date()?);
                Val::Bool(match op {
                    Pure::Before => a < b,
                    Pure::NotAfter => a <= b,
                    _ => a > b,
                })
            }
            Pure::AfterTax => {
                let (rate, gross) = (self.number()?, self.number()?);
                let kept = arithmetic(Binary::Sub, Num::ONE, rate, Domain::Open, mode)?;
                open(Binary::Mul, gross, kept)?
            }
            Pure::Weekdays => {
                let days = self.pop()?;
                let (to, from) = (self.date()?, self.date()?);
                let Val::List(days) = days else { return Err(broken("weekdays of something")) };
                let mut wanted = [false; 7];
                for day in days.iter() {
                    match day {
                        Val::Variant(tag, _) => wanted[*tag as usize % 7] = true,
                        _ => return Err(broken("a weekday of another kind")),
                    }
                }
                const LONGEST: i64 = 1 << 20;
                if to - from >= LONGEST {
                    let message = "A calendar range is too long.";
                    return Err(Fault::new(Code::EBudget, Phase::Vm, message)
                        .context("limit", LONGEST)
                        .context("usage", to - from));
                }
                // 1970-01-01 was a Thursday.
                let picked = (from..=to).filter(|d| wanted[(d + 3).rem_euclid(7) as usize]);
                Val::List(picked.map(Val::Date).collect())
            }
            Pure::By => {
                let (option, bound) = (self.pop()?, self.pop()?);
                let value = match option {
                    Val::Variant(1, Some(args)) => Some(args[0].clone()),
                    Val::Variant(0, None) => None,
                    _ => return Err(broken("a bound on something else")),
                };
                let inside = |value: &Val| match (value, &bound) {
                    (Val::Date(a), Val::Date(b)) => a <= b,
                    (Val::Num(a), Val::Num(b)) => a.order(*b).is_le(),
                    _ => false,
                };
                let value = value.filter(inside);
                Val::By(Arc::new((bound, value)))
            }
            Pure::Reached => match self.pop()? {
                Val::By(parts) => Val::Bool(parts.1.is_some()),
                _ => return Err(broken("an unbounded result")),
            },
            Pure::AsOfCut => {
                let day = self.date()?;
                match self.pop()? {
                    Val::Series(versions) => as_of_cut(&versions, day),
                    _ => return Err(broken("a cut of something else")),
                }
            }
            Pure::Simplex => match self.pop()? {
                Val::List(weights) => laws::simplex(&weights, mode)?,
                _ => return Err(broken("weights that are not a list")),
            },
            Pure::Mean => Val::Num(laws::mean(&*self.law()?, mode)?),
            Pure::Best => {
                let study = self.pop()?;
                self.ask(Query::Best(&study))?
            }
            Pure::ScoreOf => {
                let study = self.pop()?;
                self.ask(Query::Score(&study))?
            }
            Pure::ValueOfWaiting => {
                let (b, a) = (self.pop()?, self.pop()?);
                self.ask(Query::Waiting(&a, &b))?
            }
            Pure::Exp
            | Pure::Ln
            | Pure::Sqrt
            | Pure::NormalCdf
            | Pure::NormalIcdf
            | Pure::Abs
            | Pure::Floor
            | Pure::Ceil
            | Pure::Round
            | Pure::ToInt
            | Pure::Sum
            | Pure::Len
            | Pure::Year
            | Pure::Month
            | Pure::Day
            | Pure::Weekday
            | Pure::Months
            | Pure::Concat
            | Pure::Get
            | Pure::At
            | Pure::Window
            | Pure::UniformIndex
            | Pure::WeightedIndex
            | Pure::Blocks
            | Pure::Joined => {
                let at = self
                    .stack
                    .len()
                    .checked_sub(op.operands() as usize)
                    .ok_or_else(|| broken("a short stack"))?;
                let value = functions::apply(op, &self.stack[at..], mode)?;
                self.stack.truncate(at);
                value
            }
        })
    }
}

/// Versions known by a day: the latest of each observation, without deletions,
/// ordered by event and ID. Hidden versions leave no trace in the result.
fn as_of_cut(versions: &[crate::Version], day: i64) -> Val {
    let mut latest: std::collections::BTreeMap<&str, &crate::Version> = Default::default();
    for version in versions.iter().filter(|v| v.event <= day && v.available <= day) {
        let order = |v: &crate::Version| (v.available, v.revision);
        let entry = latest.entry(&version.id).or_insert(version);
        if order(version) > order(entry) {
            *entry = version;
        }
    }
    let mut visible: Vec<_> = latest.into_values().filter(|v| v.value.is_some()).collect();
    visible.sort_by(|a, b| (a.event, &a.id).cmp(&(b.event, &b.id)));
    let records = visible.into_iter().map(|v| {
        Val::Product(Arc::from([
            Val::Str(v.id.clone()),
            Val::Date(v.event),
            Val::Date(v.available),
            v.value.clone().expect("deletions were dropped"),
        ]))
    });
    Val::List(records.collect())
}

/// Encodes a key as rule 3 of the stochastic semantics prescribes. The type
/// names enums, which values do not.
fn encode_key(module: &Module, ty: TypeId, key: &Val, out: &mut Vec<u8>) -> Run<()> {
    let named = |out: &mut Vec<u8>, ty: &str, variant: &str| {
        out.push(4);
        put_str(ty, out);
        put_str(variant, out);
    };
    match (key, &module.types[ty.index()].layout) {
        (_, Layout::Refined { base, .. }) => return encode_key(module, *base, key, out),
        (Val::Str(text), _) => put_str(text, out),
        (Val::Num(value), _) => {
            let value = value.to_i64().ok_or_else(|| {
                Fault::new(Code::EKey, Phase::Vm, "A key holds a number that is not an integer.")
            })?;
            out.push(2);
            out.extend_from_slice(&value.to_le_bytes());
        }
        (Val::Date(day), _) => {
            out.push(3);
            out.extend_from_slice(&day.to_le_bytes());
        }
        (Val::Bool(value), _) => named(out, "Bool", if *value { "true" } else { "false" }),
        (Val::Unit, _) => {
            out.push(5);
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        (Val::Variant(tag, None), Layout::Enum { name, variants }) => {
            let (variant, _) =
                variants.get(*tag as usize).ok_or_else(|| broken("an unknown enum member"))?;
            named(out, name, variant);
        }
        (Val::Variant(tag, None), Layout::Weekday) => {
            let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
            named(out, "Weekday", names[*tag as usize % 7]);
        }
        (Val::Product(items), Layout::Tuple(types)) => {
            out.push(5);
            out.extend_from_slice(&(items.len() as u32).to_le_bytes());
            for (item, ty) in items.iter().zip(types) {
                encode_key(module, *ty, item, out)?;
            }
        }
        _ => return Err(Fault::new(Code::EKey, Phase::Vm, "A draw key has no stable encoding.")),
    }
    Ok(())
}
