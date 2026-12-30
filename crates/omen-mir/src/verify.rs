//! Verifies modules and graphs before anything runs them.
//!
//! The module checks are independent of the compiler that produced it, because
//! a virtual machine may receive one from elsewhere.

use crate::module::*;
use std::collections::BTreeSet;

/// Checks a whole module and lists every defect.
pub fn module(module: &Module) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();
    if module.format != FORMAT {
        return Err(vec![format!("format {} is not {FORMAT}", module.format)]);
    }
    tables(module, &mut problems);
    // Code reads the tables by index, so stop if they are unsound.
    if problems.is_empty() {
        for (index, code) in module.codes.iter().enumerate() {
            let mut walk = Walk { module, code, own: index, problems: Vec::new() };
            let found = walk.run();
            if let Some((stack, result)) = found {
                if stack != code.stack || (code.result.is_some() && Some(result) != code.result) {
                    walk.problems.push("declares a different stack or result".into());
                }
            }
            problems.extend(walk.problems.into_iter().map(|p| format!("`{}`: {p}", code.name)));
        }
    }
    if problems.is_empty() {
        comparisons(module, &mut problems);
    }
    if problems.is_empty() { Ok(()) } else { Err(problems) }
}

/// Stack depth and result of code still being built.
pub(crate) fn measure(module: &Module, code: &Code) -> Option<(u32, Use)> {
    let mut walk = Walk { module, code, own: module.codes.len(), problems: Vec::new() };
    walk.run()
}

fn unique<'a>(ids: impl Iterator<Item = &'a String>, what: &str, problems: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            problems.push(format!("two {what} are named `{id}`"));
        }
    }
}

fn tables(module: &Module, problems: &mut Vec<String>) {
    unique(module.policies.iter().map(|p| &p.id), "policies", problems);
    unique(module.sensors.iter().map(|s| &s.id), "sensors", problems);
    unique(module.hooks.iter().map(|h| &h.id), "hooks", problems);
    unique(module.axes.iter().map(|a| &a.id), "scenarios", problems);
    unique(module.latents.iter().map(|l| &l.id), "uncertain constants", problems);
    unique(module.sources.iter().map(|s| &s.id), "sources", problems);
    unique(module.sites.iter(), "sites", problems);
    unique(module.roots.iter().map(|r| &r.id), "roots", problems);
    let mut need = |fine: bool, what: String| {
        if !fine {
            problems.push(what);
        }
    };
    let ty = |t: &TypeId| t.index() < module.types.len();
    let arity = |c: CodeId, n: u32| module.codes.get(c.index()).is_some_and(|c| c.params == n);
    // Definitions are closed: they take parameters and capture nothing.
    let closed = |c: CodeId, n: u32| arity(c, n) && module.codes[c.index()].captures.is_empty();
    for (index, entry) in module.types.iter().enumerate() {
        let earlier = |t: &TypeId| t.index() < index;
        let policy = |p: &PolicyId| p.index() < module.policies.len();
        let fine = match &entry.layout {
            Layout::Refined { base, predicate } => earlier(base) && closed(*predicate, 1),
            Layout::List(a) | Layout::Vec(a, _) | Layout::Option(a) | Layout::Dist(a) => earlier(a),
            Layout::Series(a) | Layout::Record(a) | Layout::Peek(a) => earlier(a),
            Layout::Map(a, b) | Layout::By(a, b) => earlier(a) && earlier(b),
            Layout::Tuple(items) => items.iter().all(earlier),
            Layout::Struct { fields, .. } => fields.iter().all(|(_, t)| earlier(t)),
            Layout::Enum { variants, .. } => variants.iter().all(|(_, a)| a.iter().all(earlier)),
            Layout::Strata(axis, a) => axis.index() < module.axes.len() && earlier(a),
            Layout::Study(p) | Layout::Table(p) => policy(p),
            _ => true,
        };
        need(fine, format!("type `{}` refers forward", entry.schema));
    }
    for code in &module.codes {
        let fits = code.params as usize <= code.slots.len();
        need(fits, format!("`{}` has more parameters than slots", code.name));
    }
    let source = |s: SourceId| s.index() < module.sources.len();
    for policy in &module.policies {
        let fine = closed(policy.natural, 1)
            && ty(&policy.view)
            && ty(&policy.action)
            && source(policy.source);
        need(fine, format!("policy `{}` is malformed", policy.id));
    }
    for sensor in &module.sensors {
        let fine = closed(sensor.kernel, 1) && !sensor.rationale.trim().is_empty();
        need(fine, format!("sensor `{}` is malformed", sensor.id));
    }
    for hook in &module.hooks {
        let fixture = hook.fixture.is_none_or(|f| f.index() < module.constants.len());
        need(
            ty(&hook.ty) && source(hook.source) && fixture,
            format!("hook `{}` is malformed", hook.id),
        );
    }
    for latent in &module.latents {
        need(closed(latent.law, 0), format!("constant `{}` is malformed", latent.id));
    }
    for guard in &module.guards {
        need(closed(*guard, 0), "a run-date guard is malformed".into());
    }
    for root in &module.roots {
        let report = root.kind == RootKind::Report;
        let fine = closed(root.code, 0)
            && root.result.as_ref().is_some_and(ty) == report
            && module.codes[root.code.index()].result.is_some() == report;
        need(fine, format!("root `{}` is malformed", root.id));
    }
    need(module.keys.len() == module.sites.len(), "the key table has the wrong length".into());
    for credal in &module.credals {
        let cells = credal
            .axes
            .iter()
            .try_fold(1usize, |n, a| n.checked_mul(module.axes.get(a.index())?.members.len()));
        let fine = !credal.axes.is_empty()
            && source(credal.source)
            && credal.bounds.iter().all(|b| Some(b.coefficients.len()) == cells);
        need(fine, format!("credal set `{}` is malformed", credal.id));
    }
    for (index, comparison) in module.comparisons.iter().enumerate() {
        let candidate = match comparison.search {
            Search::Tables => true,
            Search::Grid { candidate, param } => closed(candidate, 2) && ty(&param),
        };
        let sites = comparison.acts.iter().chain(&comparison.shadows).chain([&comparison.site]);
        let fine = arity(comparison.model, 0)
            && ty(&comparison.outcome)
            && comparison.policy.index() < module.policies.len()
            && candidate
            && sites.into_iter().all(|s| s.index() < module.sites.len());
        need(fine, format!("comparison {index} is malformed"));
    }
}

/// Recomputes which sites each comparison controls.
fn comparisons(module: &Module, problems: &mut Vec<String>) {
    for comparison in &module.comparisons {
        let site = &module.sites[comparison.site.index()];
        let (acts, shadows) = policy_sites(module, comparison.model, comparison.policy);
        if acts != comparison.acts || shadows != comparison.shadows {
            problems.push(format!("the comparison at `{site}` lists the wrong policy sites"));
        }
        if acts.is_empty() {
            problems.push(format!("the comparison at `{site}` has no act to replace"));
        }
        let policy = &module.policies[comparison.policy.index()];
        if comparison.theory == Theory::Fdt || !shadows.is_empty() {
            let (inner_acts, inner) = policy_sites(module, policy.natural, comparison.policy);
            if !(inner_acts.is_empty() && inner.is_empty()) {
                problems.push(format!("policy `{}` consults itself", policy.id));
            }
        }
    }
}

/// Act and shadow sites of a policy reachable from some code.
pub(crate) fn policy_sites(
    module: &Module,
    from: CodeId,
    policy: PolicyId,
) -> (Vec<SiteId>, Vec<SiteId>) {
    let (mut acts, mut shadows) = (BTreeSet::new(), BTreeSet::new());
    for code in reachable(module, from) {
        for op in &module.codes[code.index()].ops {
            match op {
                Op::Act(p, site) if *p == policy => {
                    acts.insert(*site);
                }
                Op::Shadow(p, site) if *p == policy => {
                    shadows.insert(*site);
                }
                _ => {}
            }
        }
    }
    (acts.into_iter().collect(), shadows.into_iter().collect())
}

/// Code that running `from` may run, except through nested comparisons.
pub(crate) fn reachable(module: &Module, from: CodeId) -> BTreeSet<CodeId> {
    let mut found = BTreeSet::from([from]);
    let mut queue = vec![from];
    while let Some(id) = queue.pop() {
        for op in &module.codes[id.index()].ops {
            let next = match op {
                Op::Call(code) => vec![*code],
                Op::Act(p, _) | Op::Shadow(p, _) => {
                    module.policies.get(p.index()).map(|p| p.natural).into_iter().collect()
                }
                Op::Measure(s, _) => {
                    module.sensors.get(s.index()).map(|s| s.kernel).into_iter().collect()
                }
                Op::Latent(l) => module.latents.get(l.index()).map(|l| l.law).into_iter().collect(),
                Op::Compare(c) => {
                    module.comparisons.get(c.index()).map(|c| c.model).into_iter().collect()
                }
                op => op.block().map(|(code, _)| code).into_iter().collect::<Vec<_>>(),
            };
            queue.extend(next.into_iter().filter(|c| found.insert(*c)));
        }
    }
    found
}

/// Operand stack and local contents at one instruction.
#[derive(Clone, Debug, PartialEq)]
struct State {
    stack: Vec<Use>,
    /// Whether each slot holds a value.
    full: Vec<bool>,
}

struct Walk<'m> {
    module: &'m Module,
    code: &'m Code,
    /// Index of this code. It may refer only to earlier ones.
    own: usize,
    problems: Vec<String>,
}

type Step<T> = Result<T, String>;

impl Walk<'_> {
    fn run(&mut self) -> Option<(u32, Use)> {
        let count = self.code.ops.len();
        let mut full = vec![false; self.code.slots.len()];
        if self.code.params as usize > full.len() {
            self.problems.push("has more parameters than slots".into());
            return None;
        }
        full[..self.code.params as usize].fill(true);
        for capture in &self.code.captures {
            match self.code.slots.get(capture.inner.index()) {
                Some(Use::Free) => full[capture.inner.index()] = true,
                _ => self.problems.push("captures a resource".into()),
            }
        }
        let mut states: Vec<Option<State>> = vec![None; count + 1];
        states[0] = Some(State { stack: Vec::new(), full });
        let mut deepest = 0;
        for at in 0..count {
            let Some(mut state) = states[at].clone() else {
                self.problems.push(format!("instruction {at} is unreachable"));
                return None;
            };
            let op = &self.code.ops[at];
            if let Err(problem) = self.step(op, &mut state) {
                self.problems.push(format!("instruction {at} ({op:?}): {problem}"));
                return None;
            }
            deepest = deepest.max(state.stack.len());
            let targets = match op {
                Op::Jump(to) => vec![*to as usize],
                Op::JumpUnless(to) => vec![at + 1, *to as usize],
                _ => vec![at + 1],
            };
            for to in targets {
                if to <= at || to > count {
                    self.problems.push(format!("instruction {at} jumps to {to}"));
                    return None;
                }
                if let Err(problem) = self.meet(&mut states[to], &state) {
                    self.problems.push(format!("paths into instruction {to} disagree: {problem}"));
                    return None;
                }
            }
        }
        let Some(end) = states.pop().flatten() else {
            self.problems.push("never ends".into());
            return None;
        };
        for (slot, usage) in self.code.slots.iter().enumerate() {
            if end.full[slot] && *usage == Use::Linear {
                self.problems.push(format!("slot {slot} still holds a resource at the end"));
            }
        }
        match end.stack.as_slice() {
            [result] => Some((deepest as u32, *result)),
            [] => {
                if self.code.result.is_some() && self.own < self.module.codes.len() {
                    self.problems.push("ends without a result".into());
                }
                Some((deepest as u32, Use::Free))
            }
            _ => {
                self.problems.push("leaves extra values on the stack".into());
                None
            }
        }
    }

    fn meet(&self, known: &mut Option<State>, new: &State) -> Step<()> {
        let Some(known) = known else {
            *known = Some(new.clone());
            return Ok(());
        };
        if known.stack != new.stack {
            return Err("stacks differ".into());
        }
        for (slot, usage) in self.code.slots.iter().enumerate() {
            if known.full[slot] != new.full[slot] {
                if *usage == Use::Linear {
                    return Err(format!("slot {slot} holds a resource on one path only"));
                }
                // Readable only if both paths filled it.
                known.full[slot] = false;
            }
        }
        Ok(())
    }

    fn step(&self, op: &Op, state: &mut State) -> Step<()> {
        let module = self.module;
        let pop = |state: &mut State| state.stack.pop().ok_or("the stack is empty".to_string());
        let free = |state: &mut State| match pop(state)? {
            Use::Free => Ok(()),
            _ => Err("uses a resource as plain data".to_string()),
        };
        let exists = |index: usize, len: usize, what: &str| {
            if index < len { Ok(()) } else { Err(format!("no such {what}")) }
        };
        let site = |s: &SiteId| exists(s.index(), module.sites.len(), "site");
        let keyed = |s: &SiteId| match module.keys.get(s.index()) {
            Some(Some(ty)) => exists(ty.index(), module.types.len(), "key type"),
            _ => Err("draws without a key type".to_string()),
        };
        let slot = |state: &State, slot: Slot| -> Step<Use> {
            let usage = *self.code.slots.get(slot.index()).ok_or("no such slot")?;
            if state.full[slot.index()] { Ok(usage) } else { Err("the slot is empty".into()) }
        };
        // Blocks run many times, so they borrow only plain values.
        let block = |state: &State, id: CodeId, params: u32| -> Step<()> {
            if id.index() >= self.own {
                return Err("runs code that is not earlier".into());
            }
            let code = &module.codes[id.index()];
            if code.params != params {
                return Err("passes the wrong number of values".into());
            }
            for capture in &code.captures {
                if slot(state, capture.outer)? != Use::Free {
                    return Err("captures a resource".into());
                }
            }
            Ok(())
        };
        let replayed = |id: CodeId| match module.codes[id.index()].result {
            Some(Use::Free) => Ok(()),
            _ => Err("a replayed model returns a resource".to_string()),
        };
        let push = |state: &mut State, usage: Use| state.stack.push(usage);
        match op {
            Op::Const(id) => {
                exists(id.index(), module.constants.len(), "constant")?;
                push(state, Use::Free);
            }
            Op::Now | Op::Pi | Op::Euler => push(state, Use::Free),
            Op::Copy(at) => match slot(state, *at)? {
                Use::Free => push(state, Use::Free),
                _ => return Err("copies a resource".into()),
            },
            Op::Move(at) => {
                let usage = slot(state, *at)?;
                state.full[at.index()] = false;
                push(state, usage);
            }
            Op::Store(at) => {
                let usage = *self.code.slots.get(at.index()).ok_or("no such slot")?;
                if state.full[at.index()] && usage == Use::Linear {
                    return Err("overwrites a resource".into());
                }
                if pop(state)? > usage {
                    return Err("stores a resource in a plain slot".into());
                }
                state.full[at.index()] = true;
            }
            Op::Drop => {
                if pop(state)? == Use::Linear {
                    return Err("discards a resource".into());
                }
            }
            Op::Peek(at) => {
                slot(state, *at)?;
                push(state, Use::Free);
            }
            Op::Field(_) => {
                free(state)?;
                push(state, Use::Free);
            }
            Op::Product { count, .. } | Op::List(count) | Op::Variant { count, .. } => {
                let mut widest = match op {
                    Op::Product { usage, .. } => *usage,
                    _ => Use::Free,
                };
                for _ in 0..*count {
                    widest = widest.max(pop(state)?);
                }
                push(state, widest);
            }
            Op::Unpack(parts) => {
                let whole = pop(state)?;
                if parts.iter().any(|p| *p > whole) {
                    return Err("finds a resource inside plain data".into());
                }
                state.stack.extend(parts);
            }
            Op::Test { slot: at, .. } => {
                slot(state, *at)?;
                push(state, Use::Free);
            }
            Op::Jump(_) => {}
            Op::JumpUnless(_) => free(state)?,
            Op::Call(id) => {
                if id.index() >= self.own {
                    return Err("calls code that is not earlier".into());
                }
                let code = &module.codes[id.index()];
                if !code.captures.is_empty() {
                    return Err("calls a block".into());
                }
                for param in (0..code.params as usize).rev() {
                    if pop(state)? > code.slots[param] {
                        return Err("passes a resource as plain data".into());
                    }
                }
                push(state, code.result.ok_or("calls a check")?);
            }
            Op::Not | Op::Negate(_) => {
                free(state)?;
                push(state, Use::Free);
            }
            Op::Binary(..) => {
                free(state)?;
                free(state)?;
                push(state, Use::Free);
            }
            Op::Pure(op) => {
                (0..op.operands()).try_for_each(|_| free(state))?;
                push(state, Use::Free);
            }
            Op::Law(_, count) => {
                (0..*count).try_for_each(|_| free(state))?;
                push(state, Use::Free);
            }
            Op::Event(timing) => {
                if *timing != Timing::Latent {
                    free(state)?;
                }
                push(state, Use::Free);
            }
            Op::Narrow(ty) => {
                exists(ty.index(), module.types.len(), "type")?;
                free(state)?;
                push(state, Use::Free);
            }
            Op::Mark(source) => {
                exists(source.index(), module.sources.len(), "source")?;
                free(state)?;
                push(state, Use::Free);
            }
            Op::Fold(step) => {
                let start = pop(state)?;
                let list = pop(state)?;
                block(state, *step, 2)?;
                let code = &module.codes[step.index()];
                let result = code.result.ok_or("folds over a check")?;
                if start > code.slots[0] || result > code.slots[0] || list > code.slots[1] {
                    return Err("passes a resource as plain data".into());
                }
                push(state, start.max(result));
            }
            Op::Monotone(step) => {
                free(state)?;
                block(state, *step, 1)?;
                replayed(*step)?;
                push(state, Use::Free);
            }
            Op::Data(hook) => {
                exists(hook.index(), module.hooks.len(), "hook")?;
                push(state, Use::Free);
            }
            Op::Sample(at) => {
                keyed(at)?;
                (0..3).try_for_each(|_| free(state))?;
                push(state, Use::Free);
            }
            Op::Believe(at) => {
                keyed(at)?;
                (0..2).try_for_each(|_| free(state))?;
                push(state, Use::Free);
            }
            Op::Ar1(at) => {
                keyed(at)?;
                (0..4).try_for_each(|_| free(state))?;
                push(state, Use::Free);
            }
            Op::Measure(sensor, at) => {
                keyed(at)?;
                exists(sensor.index(), module.sensors.len(), "sensor")?;
                if module.sensors[sensor.index()].kernel.index() >= self.own {
                    return Err("measures with a later sensor".into());
                }
                (0..3).try_for_each(|_| free(state))?;
                push(state, Use::Free);
            }
            Op::Latent(id) => {
                exists(id.index(), module.latents.len(), "uncertain constant")?;
                if module.latents[id.index()].law.index() >= self.own {
                    return Err("reads a later constant".into());
                }
                push(state, Use::Free);
            }
            Op::Scenario(axis, at) => {
                site(at)?;
                exists(axis.index(), module.axes.len(), "scenario")?;
                push(state, Use::Free);
            }
            Op::Observe(at) => {
                site(at)?;
                free(state)?;
                push(state, Use::Free);
            }
            Op::Act(policy, at) | Op::Shadow(policy, at) => {
                site(at)?;
                exists(policy.index(), module.policies.len(), "policy")?;
                if module.policies[policy.index()].natural.index() >= self.own {
                    return Err("consults a later policy".into());
                }
                free(state)?;
                if matches!(op, Op::Act(..)) {
                    free(state)?;
                }
                push(state, Use::Free);
            }
            Op::Update(family, at) => {
                site(at)?;
                let count = if *family == Law::Normal { 3 } else { 2 };
                (0..count).try_for_each(|_| free(state))?;
                push(state, Use::Free);
            }
            Op::Reduce(_, model, at) | Op::Oracle(model, at) => {
                site(at)?;
                block(state, *model, 0)?;
                replayed(*model)?;
                push(state, Use::Free);
            }
            Op::Belief(model, at) | Op::Prior(_, model, at) => {
                site(at)?;
                free(state)?;
                block(state, *model, 0)?;
                replayed(*model)?;
                push(state, Use::Free);
            }
            Op::Stratify(axis, model, at) => {
                site(at)?;
                exists(axis.index(), module.axes.len(), "scenario")?;
                block(state, *model, 0)?;
                replayed(*model)?;
                push(state, Use::Free);
            }
            Op::Natural(policy, model) => {
                exists(policy.index(), module.policies.len(), "policy")?;
                block(state, *model, 0)?;
                replayed(*model)?;
                push(state, Use::Free);
            }
            Op::Compare(id) => {
                exists(id.index(), module.comparisons.len(), "comparison")?;
                let comparison = &module.comparisons[id.index()];
                if let Search::Grid { candidate, .. } = comparison.search {
                    if candidate.index() >= self.own {
                        return Err("searches later code".into());
                    }
                    free(state)?;
                }
                block(state, comparison.model, 0)?;
                replayed(comparison.model)?;
                push(state, Use::Free);
            }
            Op::Rank(rank) => {
                if let Rank::EAdmissible(Some(credal)) = rank {
                    exists(credal.index(), module.credals.len(), "credal set")?;
                }
                free(state)?;
                if *rank == Rank::CVaR {
                    free(state)?;
                }
                push(state, Use::Free);
            }
            Op::Assert => free(state)?,
            Op::AssertEq(expected) => {
                exists(expected.index(), module.constants.len(), "constant")?;
                free(state)?;
            }
            Op::AssertWithin { target, tolerance } => {
                free(state)?;
                for operand in [target, tolerance] {
                    match operand {
                        Some(id) => exists(id.index(), module.constants.len(), "constant")?,
                        None => free(state)?,
                    }
                }
            }
            Op::Vacuous => {}
        }
        Ok(())
    }
}
