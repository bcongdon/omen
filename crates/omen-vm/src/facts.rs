//! What each code may do, found once per module.

use omen_mir::{CodeId, Layout, Module, Op, Rank};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// Draws or observes in the current world, so its value varies by world.
    pub random: bool,
    /// Reads a policy or sees a decision.
    pub guided: bool,
    /// Observes, or asks a question about all worlds.
    pub special: bool,
    /// Loops, fits or walks a process: worth remembering within a world.
    pub heavy: bool,
    /// Scenario axes that must be chosen before it runs.
    pub axes: BTreeSet<u32>,
    /// Hooks it can read.
    pub hooks: BTreeSet<u32>,
    /// Every source that may be scaled, including nested helpers.
    pub marks: BTreeSet<u32>,
    /// Calls with a ledger, a fit or ownership cannot be reused by value.
    pub needs_replay: bool,
}

impl Facts {
    /// Whether one world always gives one value for the same arguments,
    /// whatever the policy or scenario.
    pub fn repeatable(&self) -> bool {
        self.heavy && !self.guided && !self.special && self.axes.is_empty()
    }

    /// Whether it is a plain constant such as a table: every world, policy and
    /// scenario gives one value, which only a scaled source can change.
    pub fn fixed(&self) -> bool {
        !self.random && !self.heavy && !self.guided && !self.special && self.axes.is_empty()
    }

    /// Adds what running `inner` in the same world does.
    fn include(&mut self, inner: &Facts) {
        self.random |= inner.random;
        self.include_apart(inner);
    }

    /// Adds what asking about `inner` over its own worlds does.
    fn include_apart(&mut self, inner: &Facts) {
        self.guided |= inner.guided;
        self.special |= inner.special;
        self.heavy |= inner.heavy;
        self.axes.extend(&inner.axes);
        self.hooks.extend(&inner.hooks);
        self.marks.extend(&inner.marks);
        self.needs_replay |= inner.needs_replay;
    }
}

/// Code refers only to earlier code, so one pass suffices.
pub fn facts(module: &Module) -> Vec<Facts> {
    let mut all: Vec<Facts> = Vec::with_capacity(module.codes.len());
    for code in &module.codes {
        let mut own = Facts::default();
        let of = |id: CodeId| &all[id.index()];
        own.needs_replay = code.slots.iter().chain(&code.result).any(|u| *u != omen_mir::Use::Free);
        for (at, op) in code.ops.iter().enumerate() {
            // Only ordinary free values and AR(1) paths can cross sweeps
            // without replaying effects. Exclude nested predicates too.
            own.needs_replay |= matches!(
                op,
                Op::Sample(_)
                    | Op::Believe(_)
                    | Op::Latent(_)
                    | Op::Measure(..)
                    | Op::Update(..)
                    | Op::Oracle(..)
                    | Op::Narrow(_)
                    | Op::Move(_)
                    | Op::Peek(_)
                    | Op::Product { usage: omen_mir::Use::Linear | omen_mir::Use::Affine, .. }
            );
            match op {
                Op::Mark(source) => {
                    own.marks.insert(source.0);
                }
                Op::Call(id) | Op::Oracle(id, _) => own.include(of(*id)),
                Op::Fold(id) | Op::Scan(id) | Op::Map(id) => {
                    own.include(of(*id));
                    own.heavy = true;
                }
                Op::Sample(_) | Op::Believe(_) => own.random = true,
                Op::Ar1(_) => {
                    own.random = true;
                    own.heavy = true;
                }
                Op::Measure(sensor, _) => {
                    own.include(of(module.sensors[sensor.index()].kernel));
                    own.random = true;
                }
                Op::Latent(id) => {
                    own.include(of(module.latents[id.index()].law));
                    own.random = true;
                }
                Op::Observe(_) => {
                    own.random = true;
                    own.special = true;
                }
                Op::Update(..) => own.heavy = true,
                Op::Data(hook) => {
                    own.hooks.insert(hook.0);
                }
                Op::Scenario(axis, _) => {
                    own.axes.insert(axis.0);
                }
                Op::Stratify(axis, id, _) | Op::Prior(axis, id, _) => {
                    let mut inner = of(*id).clone();
                    inner.axes.remove(&axis.0);
                    own.include(&inner);
                    own.special = true;
                    own.random |= matches!(op, Op::Prior(..));
                }
                Op::Act(policy, _) | Op::Shadow(policy, _) => {
                    own.include(of(module.policies[policy.index()].natural));
                    own.guided = true;
                }
                Op::Natural(_, id) => {
                    own.include(of(*id));
                    own.guided = true;
                }
                Op::Reduce(_, id, _) | Op::Monotone(id) | Op::Belief(id, _) => {
                    own.include_apart(of(*id));
                    own.special = true;
                }
                Op::Compare(id) => {
                    let comparison = &module.comparisons[id.index()];
                    let mut inner = of(comparison.model).clone();
                    // A robust rule settles every open scenario itself.
                    let robust = matches!(
                        code.ops.get(at + 1),
                        Some(Op::Rank(Rank::Maximin | Rank::MinimaxRegret | Rank::EAdmissible(_)))
                    );
                    if robust {
                        inner.axes.clear();
                    }
                    if let omen_mir::Search::Grid { candidate, .. } = comparison.search {
                        inner.include_apart(of(candidate));
                    }
                    own.include_apart(&inner);
                    own.special = true;
                }
                Op::Narrow(ty) => {
                    if let Layout::Refined { predicate, .. } = module.types[ty.index()].layout {
                        own.include(of(predicate));
                    }
                }
                _ => {}
            }
        }
        all.push(own);
    }
    all
}
