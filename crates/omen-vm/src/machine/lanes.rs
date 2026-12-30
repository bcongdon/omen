//! Runs up to 64 worlds together.
//!
//! Every lane keeps its own ledger of draws, calls, evidence and beliefs, and
//! passes through the same instructions in the same order as it would alone. An
//! instruction works on all live lanes before the next one starts. Where lanes
//! part, those at the lowest instruction go first, and since jumps only lead
//! forward the others catch up at the join.
//!
//! Effects, laws and rare values take the path of one world, lane by lane, so
//! there is a single definition of each. Any fault gives the whole group up:
//! its worlds then run one by one, and the first fault is found as ever.

use super::*;
use crate::plan::Column;
use crate::rng::Digests;
use crate::wide::{self, Go, Stop, Table, Wide, each};
use std::rc::Rc;

mod regions;

pub use regions::Kernels;

/// Lanes that wait at a later instruction.
struct Group {
    at: usize,
    live: u64,
    /// Their operands.
    tail: Vec<Wide>,
}

/// The operand stack of a group of worlds, and which lanes filled each slot.
#[derive(Default)]
pub(super) struct Shared {
    stack: Vec<Wide>,
    filled: Vec<u64>,
    #[expect(clippy::vec_box, reason = "a lane changes places with the current one")]
    lanes: Vec<Box<Lane>>,
    /// The lane that works alone right now.
    pub(super) at: usize,
    /// Addresses that the lanes are about to read.
    pub(super) digests: Digests,
    /// Lists that every lane reads at its own place.
    tables: Vec<(Arc<[Val]>, Rc<Table>)>,
    /// Room for what a region computes.
    columns: Vec<Column>,
}

const SHORT: Stop = Stop::Unfit("a short stack");

impl Machine<'_> {
    /// Starts fresh worlds, one per lane, and gives their mask. The first is a
    /// multiple of 64 or shares its block of 64 with all the others.
    pub fn enter_lanes(&mut self, first: i64, count: usize) -> u64 {
        debug_assert!(count > 0 && first as usize / LANES == (first as usize + count - 1) / LANES);
        self.stack.clear();
        self.tape.next = 0;
        self.mass = Rational::ONE;
        self.bound.fill(false);
        self.shared.stack.clear();
        self.shared.filled.clear();
        let lanes = &mut self.shared.lanes;
        lanes.resize_with(lanes.len().max(count), || Box::new(Lane::new()));
        for (lane, world) in lanes.iter_mut().zip(first..).take(count) {
            lane.beliefs = self.lane.beliefs.is_some().then(Vec::new);
            lane.watch = self.lane.watch.is_some().then(Watch::default);
            lane.enter(world);
        }
        self.arrive(first);
        if count == LANES { u64::MAX } else { (1 << count) - 1 }
    }

    /// Starts another run in the worlds of some lanes, which keep their draws.
    pub fn reset_lanes(&mut self, live: u64) {
        each(live).for_each(|lane| self.shared.lanes[lane].reset());
        self.stack.clear();
    }

    /// Does something in the world of one lane.
    pub fn on<T>(&mut self, lane: usize, work: impl FnOnce(&mut Self) -> T) -> T {
        std::mem::swap(&mut self.lane, &mut self.shared.lanes[lane]);
        self.shared.at = lane;
        let result = work(self);
        std::mem::swap(&mut self.lane, &mut self.shared.lanes[lane]);
        result
    }

    /// Runs suspended code in the live lanes. After an error the lanes are
    /// spoiled, and their worlds have to start again.
    pub fn run_lanes(&mut self, closure: &Closure, args: &[Wide], live: u64) -> Go<Wide> {
        let base = self.shared.stack.len();
        self.shared.stack.extend_from_slice(args);
        let code = &self.program.module.codes[closure.code.index()];
        self.shared.stack.resize(base + code.slots.len(), Wide::UNIT);
        for (capture, value) in code.captures.iter().zip(closure.captured.iter()) {
            self.shared.stack[base + capture.inner.index()] = Wide::Same(value.clone());
        }
        let result = self.flow(closure.code, base, live);
        if result.is_err() {
            // A call that stopped halfway leaves its lane in disorder.
            self.shared.lanes.clear();
            self.shared.stack.clear();
            self.shared.filled.clear();
            self.stack.clear();
        }
        result
    }

    pub fn call_lanes(&mut self, code: CodeId, args: &[Wide], live: u64) -> Go<Wide> {
        self.run_lanes(&Closure { code, captured: Arc::from([]) }, args, live)
    }

    /// The action a plan takes at the view of each live lane.
    pub fn follow_lanes(&mut self, plan: &Plan, view: &Wide, live: u64) -> Go<Wide> {
        match plan {
            Plan::Table { .. } => {
                if let Wide::Same(view) = view {
                    return Ok(Wide::Same(self.follow(plan, view)?));
                }
                let mut actions = wide::lanes(0, |_| Val::Unit);
                for lane in each(live) {
                    actions[lane] = self.follow(plan, &view.lane(lane))?;
                }
                Ok(Wide::gather(live, &|lane| &actions[lane]))
            }
            Plan::Rule { candidate, param } => {
                self.call_lanes(*candidate, &[Wide::Same(param.clone()), view.clone()], live)
            }
        }
    }

    // ---- control -----------------------------------------------------------

    fn take_wide(&mut self) -> Go<Wide> {
        self.shared.stack.pop().ok_or(SHORT)
    }

    fn take_all(&mut self, count: usize) -> Go<Vec<Wide>> {
        let at = self.shared.stack.len().checked_sub(count).ok_or(SHORT)?;
        Ok(self.shared.stack.split_off(at))
    }

    /// Runs one code to its end in the live lanes, like `execute` in one.
    fn flow(&mut self, id: CodeId, base: usize, all: u64) -> Go<Wide> {
        let program = self.program;
        let code = &program.module.codes[id.index()];
        let floor = base + code.slots.len();
        let slots = self.shared.filled.len();
        self.shared.filled.resize(slots + code.slots.len(), 0);
        self.shared.filled[slots..slots + code.params as usize].fill(all);
        for capture in &code.captures {
            self.shared.filled[slots + capture.inner.index()] = all;
        }
        let (mut at, mut live) = (0, all);
        let mut waiting: Vec<Group> = Vec::new();
        // The lowest instruction where someone waits.
        let mut next = usize::MAX;
        let mut points = self.kernels.map_or(&[][..], |kernels| kernels.points(id)).iter();
        let mut point = points.next();
        loop {
            while at >= next {
                let lowest = waiting.iter().position(|w| w.at == next).ok_or(SHORT)?;
                let group = waiting.swap_remove(lowest);
                if group.at == at {
                    self.join(floor, &group, live)?;
                    live |= group.live;
                } else {
                    let tail = self.shared.stack.split_off(floor);
                    waiting.push(Group { at, live, tail });
                    self.shared.stack.extend(group.tail);
                    (at, live) = (group.at, group.live);
                }
                next = waiting.iter().map(|w| w.at).min().unwrap_or(usize::MAX);
            }
            while point.is_some_and(|point| point.at < at) {
                point = points.next();
            }
            if let Some(start) = point.filter(|point| point.at == at) {
                point = points.next();
                let spot = regions::Spot { code: id, base, floor, slots, live, next };
                if let Some(end) = self.leap(start, spot) {
                    at = end;
                    continue;
                }
            }
            let Some(op) = code.ops.get(at) else { break };
            at += 1;
            match op {
                Op::Const(index)
                    if matches!(
                        code.ops.get(at),
                        Some(Op::Binary(_, Domain::Open | Domain::Real))
                    ) && let Some(x) = program.real[index.index()] =>
                {
                    self.shared.stack.push(Wide::Same(Val::Num(Num::Real(x))));
                }
                Op::Copy(slot) | Op::Peek(slot) => {
                    let value = &self.shared.stack[base + slot.index()];
                    // Reads one field without holding the whole record.
                    let field = match code.ops.get(at) {
                        Some(Op::Field(index)) => value.field(*index as usize, live),
                        _ => None,
                    };
                    let value = match field {
                        Some(field) => {
                            at += 1;
                            field
                        }
                        None => value.clone(),
                    };
                    self.shared.stack.push(value);
                }
                Op::Move(slot) => {
                    let place = &mut self.shared.stack[base + slot.index()];
                    let value = if live == all {
                        std::mem::replace(place, Wide::UNIT)
                    } else {
                        place.clone()
                    };
                    self.shared.stack.push(value);
                }
                Op::Store(slot) => {
                    let value = self.take_wide()?;
                    self.store(base, slots, slot.index(), value, live);
                }
                Op::Jump(to) => at = *to as usize,
                Op::JumpUnless(to) => {
                    let truth = self
                        .take_wide()?
                        .truth()
                        .ok_or(Stop::Unfit("a truth value of another shape"))?;
                    let (stay, leave) = (truth & live, !truth & live);
                    if stay == 0 {
                        at = *to as usize;
                    } else if leave != 0 {
                        let (to, tail) = (*to as usize, self.shared.stack[floor..].to_vec());
                        waiting.push(Group { at: to, live: leave, tail });
                        next = next.min(to);
                        live = stay;
                    }
                }
                _ => self.wide_step(op, id, base, live)?,
            }
        }
        let result = if self.shared.stack.len() > floor { self.take_wide()? } else { Wide::UNIT };
        self.shared.stack.truncate(base);
        self.shared.filled.truncate(slots);
        Ok(result)
    }

    /// Fills a slot in the live lanes and leaves it to the others.
    fn store(&mut self, base: usize, slots: usize, slot: usize, value: Wide, live: u64) {
        let filled = &mut self.shared.filled[slots + slot];
        let kept = *filled & !live;
        *filled |= live;
        let place = &mut self.shared.stack[base + slot];
        *place = match kept {
            0 => value,
            _ => Wide::blend(place, &value, live, live | kept),
        };
    }

    /// Lets lanes that waited here go on with the current ones.
    fn join(&mut self, floor: usize, group: &Group, live: u64) -> Go<()> {
        let own = &mut self.shared.stack[floor..];
        if own.len() != group.tail.len() {
            return Err(Stop::Unfit("an instruction out of place"));
        }
        for (own, other) in own.iter_mut().zip(&group.tail) {
            *own = Wide::blend(own, other, group.live, live | group.live);
        }
        Ok(())
    }

    /// Like `enter_block`.
    fn wide_block(&mut self, code: CodeId, outer: usize, live: u64) -> Go<Wide> {
        let block = &self.program.module.codes[code.index()];
        let base = self.shared.stack.len() - block.params as usize;
        self.shared.stack.resize(base + block.slots.len(), Wide::UNIT);
        for capture in &block.captures {
            let value = self.shared.stack[outer + capture.outer.index()].clone();
            self.shared.stack[base + capture.inner.index()] = value;
        }
        self.flow(code, base, live)
    }

    /// Like `enter_call`. Each lane looks for its own known result first.
    fn wide_call(&mut self, code: CodeId, live: u64) -> Go<Wide> {
        let shape = &self.program.module.codes[code.index()];
        let base = self.shared.stack.len() - shape.params as usize;
        let slots = shape.slots.len();
        let facts = &self.program.facts[code.index()];
        if shape.params == 0 && facts.fixed() {
            let first = live.trailing_zeros() as usize;
            return Ok(Wide::Same(self.on(first, |machine| machine.enter_call(code))?));
        }
        if !facts.repeatable() {
            self.shared.stack.resize(base + slots, Wide::UNIT);
            return self.flow(code, base, live);
        }
        let args = self.shared.stack.split_off(base);
        // Where each lane remembers the call that answers this one.
        let mut places = [usize::MAX; LANES];
        let mut known: [Option<Answer>; LANES] = [const { None }; LANES];
        let mut pending: [Option<Box<Pending>>; LANES] = [const { None }; LANES];
        let mut left = 0;
        for lane in each(live) {
            let begun = self.on(lane, |machine| {
                let base = machine.stack.len();
                machine.stack.extend(args.iter().map(|arg| arg.lane(lane)));
                let begun = machine.begin(code, base);
                machine.stack.truncate(base);
                begun
            })?;
            match begun {
                Begun::Known(answer, place) => {
                    known[lane] = Some(answer);
                    places[lane] = place;
                }
                Begun::Kept(kept) => {
                    pending[lane] = Some(kept);
                    left |= 1 << lane;
                }
                Begun::Plain | Begun::Fixed => return Err(Stop::Unfit("a call of another kind")),
            }
        }
        let known = self.recall(live & !left, known, &places);
        if left == 0 {
            return Ok(known);
        }
        self.shared.stack.extend(args);
        self.shared.stack.resize(base + slots, Wide::UNIT);
        let result = self.flow(code, base, left)?;
        for lane in each(left) {
            if let Some(kept) = pending[lane].take() {
                let answer = Answer::Lane(result.clone(), lane);
                self.on(lane, |machine| machine.finish(code, *kept, answer));
            }
        }
        if left == live {
            return Ok(result);
        }
        Ok(Wide::blend(&known, &result, left, live))
    }

    /// Joins what lanes remember. They often computed it together, and else it
    /// is joined once for all of its later uses.
    fn recall(
        &mut self,
        live: u64,
        known: [Option<Answer>; LANES],
        places: &[usize; LANES],
    ) -> Wide {
        let Some(first) = each(live).next() else { return Wide::UNIT };
        if let Some(Answer::Lane(wide, _)) = &known[first] {
            let own = |lane: usize| matches!(&known[lane], Some(Answer::Lane(w, at)) if *at == lane && w.shares(wide));
            if each(live).all(own) {
                return wide.clone();
            }
        }
        let known = wide::lanes(live, |lane| known[lane].as_ref().map_or(Val::Unit, Answer::value));
        let joined = Wide::gather(live, &|lane| &known[lane]);
        for lane in each(live) {
            if let Some(call) = self.shared.lanes[lane].calls.get_mut(places[lane]) {
                call.result = Answer::Lane(joined.clone(), lane);
            }
        }
        joined
    }

    // ---- instructions --------------------------------------------------------

    /// Runs one instruction as each lane would alone, or once if nothing it
    /// reads differs.
    fn apart(&mut self, op: &Op, own: CodeId, count: usize, live: u64, once: bool) -> Go<()> {
        let operands = self.take_all(count)?;
        let alone = |machine: &mut Self, lane: usize| -> Run<Option<Val>> {
            let base = machine.stack.len();
            machine.stack.extend(operands.iter().map(|operand| operand.lane(lane)));
            machine.step(op, own, base)?;
            Ok((machine.stack.len() > base).then(|| machine.stack.pop()).flatten())
        };
        if once && operands.iter().all(Wide::is_same) {
            let first = live.trailing_zeros() as usize;
            let value = self.on(first, |machine| alone(machine, first))?;
            self.shared.stack.extend(value.map(Wide::Same));
            return Ok(());
        }
        self.address(op, own, &operands, live);
        let mut results = wide::lanes(0, |_| Val::Unit);
        let mut given = false;
        for lane in each(live) {
            if let Some(value) = self.on(lane, |machine| alone(machine, lane))? {
                results[lane] = value;
                given = true;
            }
        }
        self.shared.digests.clear();
        if given {
            self.shared.stack.push(Wide::gather(live, &|lane| &results[lane]));
        }
        Ok(())
    }

    /// Finds the addresses of a draw for all lanes at once, where they are of one
    /// length. A lane still builds its own, and uses only a digest of that.
    fn address(&mut self, op: &Op, own: CodeId, operands: &[Wide], live: u64) {
        let module = &self.program.module;
        let namespace = &module.codes[own.index()].namespace;
        let (stage, reserved, name, site) = match op {
            Op::Sample(site) => (rng::SAMPLE, "", namespace.as_str(), Some(*site)),
            Op::Believe(site) => (rng::BELIEVE, "", namespace.as_str(), Some(*site)),
            Op::Measure(sensor, site) => {
                let id = &module.sensors[sensor.index()].id;
                (rng::SAMPLE, "omen/sensor:", id.as_str(), Some(*site))
            }
            Op::Latent(_) => (rng::BELIEVE, "omen/latent:", "", None),
            _ => return,
        };
        let mut digests = std::mem::take(&mut self.shared.digests);
        digests.clear();
        let mut fits = true;
        for (count, lane) in each(live).enumerate() {
            let world = self.shared.lanes[lane].world;
            if count > 0 && operands.first().is_none_or(Wide::is_same) {
                digests.again(lane, stage, world);
                continue;
            }
            self.stream.begin(self.inputs.seed, stage, world, reserved, name);
            fits &= match (op, site) {
                (Op::Latent(id), _) => {
                    put_str(&module.latents[id.index()].id, self.stream.buffer());
                    true
                }
                (_, Some(site)) => self.key(&operands[0].lane(lane), site).is_ok(),
                _ => false,
            };
            fits &= fits && digests.add(lane, &self.stream);
            if !fits {
                break;
            }
        }
        if fits {
            digests.find()
        } else {
            digests.clear()
        }
        self.shared.digests = digests;
    }

    /// Asks about all worlds of a block that captures slots of this frame.
    fn asking(
        &mut self,
        op: &Op,
        (own, base): (CodeId, usize),
        model: CodeId,
        count: usize,
        live: u64,
    ) -> Go<()> {
        let module = &self.program.module;
        let slots = module.codes[own.index()].slots.len();
        let captures = &module.codes[model.index()].captures;
        let operands = self.take_all(count)?;
        let alone = |machine: &mut Self, lane: usize| -> Run<Val> {
            let frame = machine.stack.len();
            machine.stack.resize(frame + slots, Val::Unit);
            for capture in captures {
                let at = capture.outer.index();
                machine.stack[frame + at] = machine.shared.stack[base + at].lane(lane);
            }
            machine.stack.extend(operands.iter().map(|operand| operand.lane(lane)));
            machine.step(op, own, frame)?;
            let value = machine.pop()?;
            machine.stack.truncate(frame);
            Ok(value)
        };
        let held = |c: &Capture| self.shared.stack[base + c.outer.index()].is_same();
        let value = if captures.iter().all(held) && operands.iter().all(Wide::is_same) {
            let first = live.trailing_zeros() as usize;
            Wide::Same(self.on(first, |machine| alone(machine, first))?)
        } else {
            let mut results = wide::lanes(0, |_| Val::Unit);
            for lane in each(live) {
                results[lane] = self.on(lane, |machine| alone(machine, lane))?;
            }
            Wide::gather(live, &|lane| &results[lane])
        };
        self.shared.stack.push(value);
        Ok(())
    }

    fn wide_step(&mut self, op: &Op, own: CodeId, base: usize, live: u64) -> Go<()> {
        let module = &self.program.module;
        let value = match op {
            Op::Const(id) => Wide::Same(self.constants[id.index()].clone()),
            Op::Drop => {
                self.take_wide()?;
                return Ok(());
            }
            Op::Field(index) => self
                .take_wide()?
                .field(*index as usize, live)
                .ok_or(Stop::Unfit("a field of another shape"))?,
            Op::Product { count, .. } => Wide::product(self.take_all(*count as usize)?),
            Op::List(count) => Wide::list(self.take_all(*count as usize)?),
            Op::Variant { tag, count } => Wide::variant(*tag, self.take_all(*count as usize)?),
            Op::Unpack(parts) => {
                let whole = self.take_wide()?;
                let fields = match whole.unpack(live) {
                    Some(fields) if fields.len() == parts.len() => fields,
                    // Lanes with different variants meet at one pattern.
                    _ => return Err(Stop::Unfit("a pattern over several variants")),
                };
                self.shared.stack.extend(fields);
                return Ok(());
            }
            Op::Test { slot, path, tag } => {
                let value = &self.shared.stack[base + slot.index()];
                match value.tagged(path, *tag, live) {
                    Some(lanes) if lanes & live == 0 => Wide::Same(Val::Bool(false)),
                    Some(lanes) if lanes & live == live => Wide::Same(Val::Bool(true)),
                    Some(lanes) => Wide::Bool(lanes),
                    None => return Err(Stop::Unfit("a tag of another shape")),
                }
            }
            Op::Call(code) => self.wide_call(*code, live)?,
            Op::Not => {
                let value = self
                    .take_wide()?
                    .truth()
                    .ok_or(Stop::Unfit("a truth value of another shape"))?;
                Wide::Bool(!value)
            }
            Op::Negate(domain) => match self.take_wide()? {
                Wide::Same(Val::Num(value)) => {
                    Wide::Same(Val::Num(negate(value, *domain, Mode::Sampled)?))
                }
                value => wide::opposite(&value, *domain, live)?,
            },
            Op::Binary(op, domain) => {
                let (b, a) = (self.take_wide()?, self.take_wide()?);
                match (op, a.dates(), b.dates()) {
                    (Binary::Max, Some(a), Some(b)) => a.zip(b, i64::max),
                    (Binary::Min, Some(a), Some(b)) => a.zip(b, i64::min),
                    (_, None, None) => match op {
                        Binary::Add
                        | Binary::Sub
                        | Binary::Mul
                        | Binary::Div
                        | Binary::Max
                        | Binary::Min
                        | Binary::Pow => wide::calculate(*op, *domain, &a, &b, live)?,
                        _ => wide::contrast(*op, *domain, &a, &b, live)?,
                    },
                    _ => return Err(Stop::Unfit("operands of another shape")),
                }
            }
            Op::Pure(pure) => return self.wide_pure(op, *pure, own, live),
            Op::Mark(source) => {
                let Some((_, factor)) = self.scales.iter().find(|(s, _)| s == source) else {
                    return Ok(());
                };
                let factor = Wide::Same(Val::Num(Num::Rat(*factor)));
                let value = self.take_wide()?;
                if value.dates().is_some() {
                    self.shared.stack.push(value);
                    return self.apart(op, own, 1, live, true);
                }
                wide::calculate(Binary::Mul, Domain::Rat, &value, &factor, live)?
            }
            Op::Fold(step) | Op::Scan(step) => {
                let kept = matches!(op, Op::Scan(_));
                let mut state = self.take_wide()?;
                let items = self.take_wide()?;
                let (count, lengths) = lengths(&items, live)?;
                let mut states = Vec::with_capacity(if kept { count } else { 0 });
                for at in 0..count {
                    let (item, own) = item(&items, &lengths, at, live);
                    self.shared.stack.push(state.clone());
                    self.shared.stack.push(item);
                    let new = self.wide_block(*step, base, own)?;
                    state = if own == live { new } else { Wide::blend(&state, &new, own, live) };
                    if kept {
                        states.push(state.clone());
                    }
                }
                if kept { shorten(states, &lengths, live) } else { state }
            }
            Op::Map(step) => {
                let items = self.take_wide()?;
                let (count, lengths) = lengths(&items, live)?;
                let mut results = Vec::with_capacity(count);
                for at in 0..count {
                    let (item, own) = item(&items, &lengths, at, live);
                    self.shared.stack.push(item);
                    results.push(self.wide_block(*step, base, own)?);
                }
                shorten(results, &lengths, live)
            }
            Op::Act(policy, _) => {
                let view = self.take_wide()?;
                self.take_wide()?;
                if each(live).any(|lane| self.shared.lanes[lane].acted.is_some()) {
                    return Err(Stop::Fault);
                }
                let action = match self.roles[policy.index()].clone() {
                    Role::Natural => self.wide_natural(*policy, view.clone(), live)?,
                    Role::Act(plan) | Role::Everywhere(plan) => {
                        self.follow_lanes(&plan, &view, live)?
                    }
                };
                for lane in each(live) {
                    let own = &mut self.shared.lanes[lane];
                    let action = action.lane(lane);
                    own.see(op, 0, &action);
                    own.acted = Some((*policy, view.lane(lane), action));
                }
                action
            }
            Op::Shadow(policy, _) => {
                let view = self.take_wide()?;
                let action = match self.roles[policy.index()].clone() {
                    Role::Everywhere(plan) => self.follow_lanes(&plan, &view, live)?,
                    _ => self.wide_natural(*policy, view.clone(), live)?,
                };
                for lane in each(live) {
                    let own = &mut self.shared.lanes[lane];
                    if own.watch.is_some() {
                        own.see(op, fingerprint(&view.lane(lane)), &action.lane(lane));
                    }
                }
                action
            }
            Op::Natural(policy, model) => {
                let role = std::mem::take(&mut self.roles[policy.index()]);
                let result = self.wide_block(*model, base, live);
                self.roles[policy.index()] = role;
                result?
            }
            Op::Oracle(model, _) => self.wide_block(*model, base, live)?,
            Op::Stratify(axis, model, _) => {
                let before = self.scenario[axis.index()];
                let mut table = Vec::new();
                for member in 0..module.axes[axis.index()].members.len() {
                    if self.focus[axis.index()].is_some_and(|only| only as usize != member) {
                        table.push(Wide::UNIT);
                        continue;
                    }
                    self.scenario[axis.index()] = Some(member as u32);
                    self.renumber();
                    // On an error the caller chooses the scenario again.
                    table.push(self.wide_block(*model, base, live)?);
                }
                self.scenario[axis.index()] = before;
                self.renumber();
                let of = |lane: usize| Val::Strata(table.iter().map(|w| w.lane(lane)).collect());
                if table.iter().all(Wide::is_same) {
                    Wide::Same(of(0))
                } else {
                    Wide::Each(Arc::new(wide::lanes(live, of)))
                }
            }
            // It would number the cells of each lane apart.
            Op::Prior(..) => return Err(Stop::Unfit("a prior over scenarios")),
            Op::Now | Op::Pi | Op::Euler | Op::Data(_) => {
                return self.apart(op, own, 0, live, true);
            }
            Op::Scenario(..) => {
                // A site that someone may watch counts once per lane.
                return self.apart(op, own, 0, live, true);
            }
            Op::Law(_, count) => return self.apart(op, own, *count as usize, live, true),
            Op::Event(Timing::Latent) => Wide::Same(Val::Event(Timing::Latent, 0)),
            Op::Event(_) | Op::Narrow(_) => return self.apart(op, own, 1, live, false),
            Op::Sample(_) => return self.apart(op, own, 3, live, false),
            Op::Believe(_) => return self.apart(op, own, 2, live, false),
            Op::Ar1(_) => return self.apart(op, own, 4, live, false),
            Op::Measure(..) => return self.apart(op, own, 3, live, false),
            Op::Latent(_) => return self.apart(op, own, 0, live, false),
            Op::Observe(_) | Op::Assert | Op::AssertEq(_) => {
                return self.apart(op, own, 1, live, false);
            }
            Op::AssertWithin { target, tolerance } => {
                let count = 1 + usize::from(target.is_none()) + usize::from(tolerance.is_none());
                return self.apart(op, own, count, live, false);
            }
            Op::Vacuous => return self.apart(op, own, 0, live, false),
            Op::Update(family, _) => {
                let count = if *family == Law::Normal { 3 } else { 2 };
                return self.apart(op, own, count, live, false);
            }
            Op::Rank(rank) => {
                let count = if *rank == Rank::CVaR { 2 } else { 1 };
                return self.apart(op, own, count, live, true);
            }
            Op::Reduce(_, model, _) => return self.asking(op, (own, base), *model, 0, live),
            Op::Monotone(model) | Op::Belief(model, _) => {
                return self.asking(op, (own, base), *model, 1, live);
            }
            Op::Compare(id) | Op::ByPolicy(id) => {
                let comparison = &module.comparisons[id.index()];
                let count = usize::from(comparison.search != Search::Tables);
                return self.asking(op, (own, base), comparison.model, count, live);
            }
            Op::Copy(_)
            | Op::Peek(_)
            | Op::Move(_)
            | Op::Store(_)
            | Op::Jump(_)
            | Op::JumpUnless(_) => return Err(Stop::Unfit("an instruction out of place")),
        };
        self.shared.stack.push(value);
        Ok(())
    }

    fn wide_natural(&mut self, policy: PolicyId, view: Wide, live: u64) -> Go<Wide> {
        self.shared.stack.push(view);
        self.wide_call(self.program.module.policies[policy.index()].natural, live)
    }

    fn wide_pure(&mut self, op: &Op, pure: Pure, own: CodeId, live: u64) -> Go<()> {
        let count = pure.operands() as usize;
        let at = self.shared.stack.len().checked_sub(count).ok_or(SHORT)?;
        let operands = &self.shared.stack[at..];
        if !operands.iter().all(Wide::is_same)
            && let Some(value) = columns(pure, operands, live, &mut self.shared.tables)?
        {
            self.shared.stack.truncate(at);
            self.shared.stack.push(value);
            return Ok(());
        }
        self.apart(op, own, count, live, true)
    }
}

/// The wide form of a pure operation. `None` leaves it to the lanes.
fn columns(
    op: Pure,
    operands: &[Wide],
    live: u64,
    tables: &mut Vec<(Arc<[Val]>, Rc<Table>)>,
) -> Go<Option<Wide>> {
    const REAL: Domain = Domain::Open;
    let real = |x: f64| Wide::Same(Val::Num(Num::Real(x)));
    Ok(match (op, operands) {
        (Pure::DateAdd | Pure::DateSub, [date, by]) => {
            let (Some(date), Some(by)) = (date.dates(), wide::whole_numbers(by, live)) else {
                return Ok(None);
            };
            let sign = if op == Pure::DateAdd { 1 } else { -1 };
            // The scalar machine reports what leaves the calendar.
            const FARTHEST: i64 = 400_000_000;
            let mut days = [0; LANES];
            for lane in each(live) {
                days[lane] = date.at(lane) + sign * by[lane];
                if days[lane].abs() > FARTHEST {
                    return Err(Stop::Fault);
                }
            }
            Some(Wide::Date(Arc::new(days)))
        }
        (Pure::DateDiff, [a, b]) => match (a.dates(), b.dates()) {
            (Some(a), Some(b)) => Some(wide::counts(|lane| a.at(lane) - b.at(lane), live)),
            _ => None,
        },
        (Pure::Before | Pure::NotAfter | Pure::LaterDate, [a, b]) => match (a.dates(), b.dates()) {
            (Some(a), Some(b)) => Some(match op {
                Pure::Before => a.test(b, |a, b| a < b),
                Pure::NotAfter => a.test(b, |a, b| a <= b),
                _ => a.test(b, |a, b| a > b),
            }),
            _ => None,
        },
        (Pure::Same | Pure::Differs, [a, b]) => {
            let same = wide::equal(a, b, live);
            Some(Wide::Bool(if op == Pure::Same { same } else { !same }))
        }
        (Pure::Year | Pure::Month | Pure::Day, [date]) => date.dates().map(|date| {
            let part = |lane| {
                let (year, month, day) = omen_types::civil_from_days(date.at(lane));
                match op {
                    Pure::Year => year,
                    Pure::Month => month,
                    _ => day,
                }
            };
            wide::counts(part, live)
        }),
        (Pure::AfterTax, [gross, rate]) => {
            let kept = wide::calculate(Binary::Sub, REAL, &real(1.0), rate, live)?;
            Some(wide::calculate(Binary::Mul, REAL, gross, &kept, live)?)
        }
        (Pure::By, [bound, option]) => wide::bounded(bound, option, live),
        (Pure::Reached, [result]) => result.tagged(&[], 0, live).map(Wide::Bool),
        (
            Pure::Exp | Pure::Ln | Pure::Sqrt | Pure::NormalCdf | Pure::NormalIcdf,
            [x @ Wide::Num(_)],
        ) => Some(wide::apply(x, live, |x| functions::transcendental(op, x, Mode::Sampled))?),
        (Pure::Abs, [x]) => wide::rounded(x, f64::abs),
        (Pure::Floor, [x]) => wide::rounded(x, f64::floor),
        (Pure::Ceil, [x]) => wide::rounded(x, f64::ceil),
        (Pure::Round, [x]) => wide::rounded(x, functions::nearest),
        (Pure::ToInt, [x]) => wide::integral(x, live),
        (Pure::Len, [Wide::List(items)]) => {
            Some(Wide::Same(Val::Num(Num::int(items.len() as i64))))
        }
        (Pure::Sum, [Wide::List(items)]) => {
            let mut total = Wide::Same(Val::Num(Num::ZERO));
            // A lane adds exactly only while all of its items are exact.
            let domain = match wide::exactness(items, live) {
                Some(true) => Domain::Rat,
                Some(false) => Domain::Open,
                None => return Ok(None),
            };
            for item in items.iter() {
                total = wide::calculate(Binary::Add, domain, &total, item, live)?;
            }
            Some(total)
        }
        (Pure::At | Pure::Get, [items, index]) => {
            let (Some(length), Some(index)) = (items.length(), wide::whole_numbers(index, live))
            else {
                return Ok(None);
            };
            let inside = |lane: usize| usize::try_from(index[lane]).is_ok_and(|i| i < length);
            let found =
                each(live).filter(|lane| inside(*lane)).fold(0, |all, lane| all | 1 << lane);
            if found != live && op == Pure::At {
                return Err(Stop::Fault);
            }
            let value = match table(items, tables) {
                Some(table) => table.pick(&wide::places(&index, found), 0, found),
                None => pick(items, |lane| index[lane] as usize, found),
            };
            Some(if op == Pure::At { value } else { wide::option(value, found, live) })
        }
        (Pure::Joined, [lists, Wide::Same(Val::Num(count))]) => {
            let count = count.to_i64().and_then(|count| usize::try_from(count).ok());
            let (Some(blocks), Some(count)) = (lists.length(), count) else { return Ok(None) };
            let mut all = Vec::with_capacity(count);
            for block in 0..blocks {
                let block = lists.part(block);
                let Some(length) = block.length() else { return Ok(None) };
                all.extend((0..length.min(count - all.len())).map(|at| block.part(at)));
            }
            if all.len() < count {
                return Err(Stop::Fault);
            }
            Some(Wide::list(all))
        }
        (Pure::Window, [items, start, count]) => {
            let Wide::Same(Val::Num(count)) = count else { return Ok(None) };
            let count = count.to_i64().and_then(|count| usize::try_from(count).ok());
            let (Some(length), Some(start), Some(count)) =
                (items.length(), wide::whole_numbers(start, live), count)
            else {
                return Ok(None);
            };
            let fits = |lane: usize| {
                usize::try_from(start[lane])
                    .is_ok_and(|from| from.checked_add(count).is_some_and(|end| end <= length))
            };
            if !each(live).all(fits) {
                return Err(Stop::Fault);
            }
            let table = table(items, tables);
            let places = wide::places(&start, live);
            let item = |at: usize| match &table {
                Some(table) => table.pick(&places, at, live),
                None => pick(items, |lane| start[lane] as usize + at, live),
            };
            Some(Wide::list((0..count).map(item).collect()))
        }
        _ => None,
    })
}

/// A uniform list by column, which is worth the work since tables are read again
/// and again.
fn table(items: &Wide, tables: &mut Vec<(Arc<[Val]>, Rc<Table>)>) -> Option<Rc<Table>> {
    const KEPT: usize = 16;
    let Wide::Same(Val::List(items)) = items else { return None };
    if let Some((_, table)) = tables.iter().find(|(known, _)| Arc::ptr_eq(known, items)) {
        return Some(table.clone());
    }
    if tables.len() == KEPT {
        tables.clear();
    }
    let table = Rc::new(Table::of(items));
    tables.push((items.clone(), table.clone()));
    Some(table)
}

/// An item of a list by lane. Every index is inside.
fn pick(items: &Wide, index: impl Fn(usize) -> usize, live: u64) -> Wide {
    match items {
        Wide::Same(Val::List(items)) => Wide::gather(live, &|lane| &items[index(lane)]),
        Wide::List(items) => {
            let mut left = live;
            let mut all = Wide::UNIT;
            // Lanes that read the same item share its column.
            while left != 0 {
                let at = index(left.trailing_zeros() as usize);
                let own =
                    each(left).filter(|lane| index(*lane) == at).fold(0, |all, l| all | 1 << l);
                let before = live & !left;
                all = Wide::blend(&all, &items[at], own, before | own);
                left &= !own;
            }
            all
        }
        _ => Wide::UNIT,
    }
}

/// The longest list of the live lanes, and each length if they differ.
fn lengths(items: &Wide, live: u64) -> Go<(usize, Option<[usize; LANES]>)> {
    if let Some(length) = items.length() {
        return Ok((length, None));
    }
    let Wide::Each(all) = items else { return Err(Stop::Unfit("a list of another shape")) };
    let mut lengths = [0; LANES];
    for lane in each(live) {
        let Val::List(items) = &all[lane] else {
            return Err(Stop::Unfit("a list of another shape"));
        };
        lengths[lane] = items.len();
    }
    Ok((lengths.into_iter().max().unwrap_or(0), Some(lengths)))
}

/// An item and the lanes that have one there.
fn item(items: &Wide, lengths: &Option<[usize; LANES]>, at: usize, live: u64) -> (Wide, u64) {
    match (items, lengths) {
        (Wide::Each(all), Some(lengths)) => {
            let own = each(live).filter(|lane| at < lengths[*lane]).fold(0, |all, l| all | 1 << l);
            let of = |lane: usize| match &all[lane] {
                Val::List(items) => &items[at],
                _ => &Val::Unit,
            };
            (Wide::gather(own, &of), own)
        }
        _ => (items.part(at), live),
    }
}

/// A list with one entry per item, as long as each lane's own.
fn shorten(all: Vec<Wide>, lengths: &Option<[usize; LANES]>, live: u64) -> Wide {
    let Some(lengths) = lengths else { return Wide::list(all) };
    let own = |lane: usize| {
        Val::List(all[..lengths[lane]].iter().map(|value| value.lane(lane)).collect())
    };
    Wide::Each(Arc::new(wide::lanes(live, own)))
}
