//! Stretches of pure code that an executor may compile.
//!
//! When a group of worlds keeps coming to the same instruction, the code from
//! there on is followed once with symbols in place of numbers: calls are
//! inlined, records exist only here, and where lanes part both sides run under
//! masks. That ends at the first instruction which draws, loops or needs a shape
//! that a column does not have. What is left is a [`Plan`] between the values it
//! reads and the ones it leaves.
//!
//! The values of the group show which shapes to expect. A region keeps every
//! assumption it made as a test of its inputs, and a group that differs takes
//! the interpreter or another region.

use super::*;
use crate::executor::WorldExecutor;
use crate::num::arithmetic;
use crate::plan::{
    Arith, Check, Column, Frame, Function, Id, Kernel, Limit, Number, PORTS, Plan, Relation, Step,
};
use crate::program::Program;
use crate::wide::whole;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

/// Regions for one instruction, by the shapes that arrive there.
const SHAPES: usize = 8;

/// A region does at least this many operations on numbers.
const WORTH: usize = 3;

/// Longest plan, and most instructions followed for one.
const LONGEST: usize = 1024;
const FOLLOWED: usize = 8 * LONGEST;

/// How often an instruction may fail to start a region.
const TRIES: u32 = 4;

/// Deepest call inside a region.
const DEPTH: usize = 16;

/// Regions of one program under one executor, shared by all workers.
pub struct Kernels<'e> {
    executor: &'e dyn WorldExecutor,
    /// Where a region may start, by code and in order.
    points: Vec<Vec<Point>>,
}

pub(super) struct Point {
    pub(super) at: usize,
    ready: [OnceLock<Region>; SHAPES],
    /// Groups that found no region.
    missed: AtomicU32,
    /// Whether someone is making one, and how often that failed.
    making: Mutex<u32>,
}

impl<'e> Kernels<'e> {
    pub fn new(program: &Program, executor: &'e dyn WorldExecutor) -> Kernels<'e> {
        let module = &program.module;
        // Operations on numbers from an instruction to the next that no region
        // can hold, and for whole codes that have no such instruction.
        let mut whole: Vec<Option<usize>> = Vec::with_capacity(module.codes.len());
        let mut points = Vec::with_capacity(module.codes.len());
        for code in &module.codes {
            let weigh = |op: &Op| -> Option<usize> {
                Some(match op {
                    Op::Binary(..) | Op::Negate(_) => 1,
                    Op::Pure(pure) => function(*pure)
                        .map(|_| 1)
                        .or_else(|| matches!(pure, Pure::AfterTax | Pure::Abs).then_some(2))?,
                    Op::Call(id) => {
                        let facts = &program.facts[id.index()];
                        let plain = module.codes[id.index()].params == 0 && facts.fixed();
                        let known = whole.get(id.index()).copied().flatten();
                        if plain { 0 } else { known.filter(|_| !facts.repeatable())? }
                    }
                    Op::Const(_)
                    | Op::Copy(_)
                    | Op::Peek(_)
                    | Op::Move(_)
                    | Op::Store(_)
                    | Op::Drop
                    | Op::Field(_)
                    | Op::Product { .. }
                    | Op::Variant { .. }
                    | Op::Unpack(_)
                    | Op::Test { .. }
                    | Op::Jump(_)
                    | Op::JumpUnless(_)
                    | Op::Not
                    | Op::Mark(_) => 0,
                    _ => return None,
                })
            };
            let mut own = Vec::new();
            let (mut start, mut weight, mut all) = (0, 0, Some(0));
            for (at, op) in code.ops.iter().enumerate() {
                match weigh(op) {
                    Some(more) => {
                        weight += more;
                        all = all.map(|all| all + more);
                    }
                    None => {
                        if weight >= WORTH {
                            own.push(Point::new(start));
                        }
                        (start, weight, all) = (at + 1, 0, None);
                    }
                }
            }
            if weight >= WORTH {
                own.push(Point::new(start));
            }
            whole.push(all);
            points.push(own);
        }
        Kernels { executor, points }
    }

    pub(super) fn points(&self, code: CodeId) -> &[Point] {
        &self.points[code.index()]
    }
}

impl Point {
    fn new(at: usize) -> Point {
        Point {
            at,
            ready: [const { OnceLock::new() }; SHAPES],
            missed: AtomicU32::new(0),
            making: Mutex::new(0),
        }
    }
}

/// Where a value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Root {
    Slot(u32),
    /// From the bottom of the operands.
    Operand(u32),
    /// A constant declaration.
    Fixed(CodeId),
}

/// A part of a value from outside.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Place {
    root: Root,
    path: Vec<u32>,
}

/// What a region takes for granted about the numbers at a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need {
    /// Only its binary64 matters.
    Any,
    /// No live lane is exact.
    Real,
    /// Every live lane is an integer below 2^53.
    Whole,
}

#[derive(Debug)]
enum Guard {
    /// Every lane has the same tag, or another one.
    Tag { place: usize, path: Vec<u32>, tag: u32, holds: bool },
    /// A product, or the arguments of one variant, of this many parts.
    Width { place: usize, count: usize },
    /// The source keeps its value.
    Unscaled(SourceId),
}

/// How to build a value that a region leaves.
#[derive(Debug)]
enum Out {
    Place(usize),
    Const(Val),
    Column(usize, Exact<usize>),
    One(usize, bool),
    Bits(usize),
    Product(Vec<Out>),
    Variant(u32, Vec<Out>),
    /// The first where the bits are set.
    Pick(usize, Box<(Out, Out)>),
}

pub(super) struct Region {
    shape: Shape,
    plan: Plan,
    kernel: Box<dyn Kernel>,
}

/// What a region is besides its plan.
struct Shape {
    /// The instruction after it.
    end: usize,
    places: Vec<Place>,
    numbers: Vec<(usize, Need)>,
    /// Truth values that are where a value has a tag.
    masks: Vec<(usize, Vec<u32>, u32)>,
    guards: Vec<Guard>,
    slots: Vec<(usize, Out)>,
    operands: Vec<Out>,
}

/// What became of a try.
#[derive(PartialEq, Eq)]
enum Ran {
    Done,
    /// Some lane needs the interpreter.
    Refused,
    /// The region is for other shapes.
    Other,
}

// ---- looking at values ----------------------------------------------------

#[derive(Clone, Copy)]
enum Found<'a> {
    Wide(&'a Wide),
    /// The same in every lane.
    Val(&'a Val),
}

fn part(value: &Val, part: u32) -> Option<&Val> {
    let parts: &[Val] = match value {
        Val::Product(parts) | Val::Variant(_, Some(parts)) => parts,
        Val::By(parts) => parts.1.as_slice(),
        _ => &[],
    };
    parts.get(part as usize)
}

fn tag_of(value: &Val, path: &[u32]) -> Option<u32> {
    let mut value = value;
    for index in path {
        value = part(value, *index)?;
    }
    Some(match value {
        Val::Bool(value) => u32::from(*value),
        Val::Variant(tag, _) => *tag,
        Val::By(parts) => u32::from(parts.1.is_none()),
        _ => return None,
    })
}

fn find<'a>(root: &'a Wide, path: &[u32]) -> Option<Found<'a>> {
    let mut at = root;
    let mut path = path.iter();
    loop {
        match at {
            Wide::Same(value) => {
                return path.try_fold(value, |value, index| part(value, *index)).map(Found::Val);
            }
            Wide::Product(parts) => match path.next() {
                Some(index) => at = parts.get(*index as usize)?,
                None => return Some(Found::Wide(at)),
            },
            _ => return path.next().is_none().then_some(Found::Wide(at)),
        }
    }
}

impl Found<'_> {
    fn wide(self) -> Wide {
        match self {
            Found::Wide(wide) => wide.clone(),
            Found::Val(value) => Wide::Same(value.clone()),
        }
    }

    /// How many parts it has, if that is the same in every lane.
    fn width(self) -> Option<usize> {
        match self {
            Found::Wide(Wide::Product(parts)) => Some(parts.len()),
            Found::Val(Val::Product(parts)) => Some(parts.len()),
            Found::Val(Val::Variant(_, args)) => Some(args.as_ref().map_or(0, |args| args.len())),
            _ => None,
        }
    }
}

/// The input of a plan at a place, if it is what the region needs there.
fn number<'a>(found: Found<'a>, same: bool, need: Need, live: u64) -> Option<Number<'a>> {
    match found {
        Found::Val(Val::Num(value)) if same => {
            let fits = match (need, value) {
                (Need::Any, _) | (Need::Real, Num::Real(_)) => true,
                (Need::Whole, Num::Rat(value)) => whole(*value),
                _ => false,
            };
            fits.then(|| Number::One(value.to_f64()))
        }
        Found::Wide(Wide::Num(all)) if !same => {
            let (exact, odd) = all.exactness();
            let fits = match need {
                Need::Any => true,
                Need::Real => exact & live == 0,
                Need::Whole => exact & live == live && !odd,
            };
            fits.then_some(Number::All(&all.x))
        }
        _ => None,
    }
}

fn function(op: Pure) -> Option<Function> {
    Some(match op {
        Pure::Abs => Function::Abs,
        Pure::Floor => Function::Floor,
        Pure::Ceil => Function::Ceil,
        Pure::Round => Function::Round,
        Pure::Sqrt => Function::Sqrt,
        Pure::Exp => Function::Exp,
        Pure::Ln => Function::Ln,
        Pure::NormalCdf => Function::NormalCdf,
        Pure::NormalIcdf => Function::NormalIcdf,
        _ => return None,
    })
}

// ---- running ----------------------------------------------------------------

/// Where a frame of the interpreter is.
#[derive(Clone, Copy)]
pub(super) struct Spot {
    pub(super) code: CodeId,
    pub(super) base: usize,
    /// The bottom of its operands.
    pub(super) floor: usize,
    /// The bottom of its fill masks.
    pub(super) slots: usize,
    pub(super) live: u64,
    /// The first instruction where other lanes wait.
    pub(super) next: usize,
}

impl Machine<'_> {
    /// Runs the code from a point on in one go, and gives the instruction after
    /// it. `None` leaves everything to the interpreter.
    pub(super) fn leap(&mut self, point: &Point, spot: Spot) -> Option<usize> {
        let known = |machine: &mut Self| -> Option<Option<usize>> {
            for region in point.ready.iter().map_while(OnceLock::get) {
                if region.shape.end <= spot.next {
                    match machine.region(region, spot) {
                        Ran::Done => return Some(Some(region.shape.end)),
                        Ran::Refused => return Some(None),
                        Ran::Other => {}
                    }
                }
            }
            None
        };
        if let Some(end) = known(self) {
            return end;
        }
        let kernels = self.kernels?;
        let missed = point.missed.fetch_add(1, Ordering::Relaxed) + 1;
        if !missed.is_multiple_of(kernels.executor.patience()) {
            return None;
        }
        let mut failed = point.making.try_lock().ok()?;
        // Someone may have made it in the meantime.
        if let Some(end) = known(self) {
            return end;
        }
        let free = point.ready.iter().find(|place| place.get().is_none())?;
        if *failed == TRIES {
            return None;
        }
        let made = trace(self, point.at, spot).and_then(|(shape, plan)| {
            let kernel = kernels.executor.compile(&plan)?;
            Some(Region { shape, plan, kernel })
        });
        match made {
            Some(region) => {
                let _ = free.set(region);
                known(self).flatten()
            }
            None => {
                *failed += 1;
                None
            }
        }
    }

    /// The value of a constant declaration.
    fn fixed_value(&mut self, code: CodeId, live: u64) -> Option<Val> {
        if let Some(value) = &self.fixed[code.index()] {
            return Some(value.clone());
        }
        let first = live.trailing_zeros() as usize;
        self.on(first, |machine| machine.enter_call(code)).ok()
    }

    /// Runs a region if it is for the values that are here.
    fn region(&mut self, region: &Region, spot: Spot) -> Ran {
        let Region { shape: region, plan, kernel } = region;
        let Spot { base, floor, slots, live, .. } = spot;
        let mut fixed: Vec<(CodeId, Wide)> = Vec::new();
        for place in &region.places {
            if let Root::Fixed(code) = place.root
                && !fixed.iter().any(|(known, _)| *known == code)
            {
                let Some(value) = self.fixed_value(code, live) else { return Ran::Other };
                fixed.push((code, Wide::Same(value)));
            }
        }
        let mut columns = std::mem::take(&mut self.shared.columns);
        let (mut ones, mut bits) = ([0.0; PORTS], [0; PORTS]);
        columns.resize(columns.len().max(plan.columns.len()), [0.0; LANES]);
        let find = |place: usize| -> Option<Found<'_>> {
            let Place { root, path } = &region.places[place];
            let root = match root {
                Root::Slot(slot) => &self.shared.stack[base + *slot as usize],
                Root::Operand(at) => self.shared.stack.get(floor + *at as usize)?,
                Root::Fixed(code) => &fixed.iter().find(|(known, _)| known == code)?.1,
            };
            find(root, path)
        };
        let mut run = || -> Option<bool> {
            for guard in &region.guards {
                let holds = match guard {
                    Guard::Tag { place, path, tag, holds } => match find(*place)? {
                        Found::Val(value) => (tag_of(value, path)? == *tag) == *holds,
                        Found::Wide(_) => false,
                    },
                    Guard::Width { place, count } => find(*place)?.width()? == *count,
                    Guard::Unscaled(source) => !self.scales.iter().any(|(s, _)| s == source),
                };
                if !holds {
                    return None;
                }
            }
            let mut numbers = [Number::One(0.0); PORTS];
            for ((out, (place, need)), same) in
                numbers.iter_mut().zip(&region.numbers).zip(&plan.numbers)
            {
                *out = number(find(*place)?, *same, *need, live)?;
            }
            let mut masks = [0; PORTS];
            for (out, (place, path, tag)) in masks.iter_mut().zip(&region.masks) {
                *out = match find(*place)? {
                    Found::Wide(value) => value.tagged(path, *tag, live)?,
                    Found::Val(_) => return None,
                };
            }
            // A part that is not there must not come up after the run.
            let there = |out: &Out| out.places().all(|place| find(place).is_some());
            if !region.slots.iter().map(|(_, out)| out).chain(&region.operands).all(there) {
                return None;
            }
            let mut frame = Frame {
                live,
                numbers: &numbers[..plan.numbers.len()],
                masks: &masks[..plan.masks],
                columns: &mut columns[..plan.columns.len()],
                ones: &mut ones[..plan.ones.len()],
                bits: &mut bits[..plan.bits.len()],
            };
            Some(kernel.run(&mut frame))
        };
        let ran = run();
        if ran != Some(true) {
            self.shared.columns = columns;
            return if ran.is_some() { Ran::Refused } else { Ran::Other };
        }
        let build = Build { find: &find, columns: &columns, ones: &ones, bits: &bits, live };
        let stored: Vec<Wide> = region.slots.iter().map(|(_, out)| build.wide(out)).collect();
        let left: Vec<Wide> = region.operands.iter().map(|out| build.wide(out)).collect();
        self.shared.columns = columns;
        for ((slot, _), value) in region.slots.iter().zip(stored) {
            self.store(base, slots, *slot, value, live);
        }
        self.shared.stack.truncate(floor);
        self.shared.stack.extend(left);
        Ran::Done
    }
}

impl Out {
    fn places(&self) -> Box<dyn Iterator<Item = usize> + '_> {
        match self {
            Out::Place(place) => Box::new(std::iter::once(*place)),
            Out::Product(parts) | Out::Variant(_, parts) => {
                Box::new(parts.iter().flat_map(Out::places))
            }
            Out::Pick(_, sides) => Box::new(sides.0.places().chain(sides.1.places())),
            Out::Const(_) | Out::Column(..) | Out::One(..) | Out::Bits(_) => {
                Box::new(std::iter::empty())
            }
        }
    }
}

struct Build<'a> {
    find: &'a dyn Fn(usize) -> Option<Found<'a>>,
    columns: &'a [Column],
    ones: &'a [f64],
    bits: &'a [u64],
    live: u64,
}

impl Build<'_> {
    fn wide(&self, out: &Out) -> Wide {
        let all = |parts: &[Out]| parts.iter().map(|part| self.wide(part)).collect::<Vec<_>>();
        match out {
            Out::Place(place) => (self.find)(*place).map_or(Wide::UNIT, Found::wide),
            Out::Const(value) => Wide::Same(value.clone()),
            Out::Column(at, exact) => {
                let exact = match exact {
                    Exact::No => 0,
                    Exact::Yes => u64::MAX,
                    Exact::Some(bits) => self.bits[*bits],
                };
                Wide::column(&self.columns[*at], exact)
            }
            Out::One(at, false) => Wide::Same(Val::Num(Num::Real(self.ones[*at]))),
            Out::One(at, true) => Wide::Same(Val::Num(Num::int(self.ones[*at] as i64))),
            Out::Bits(at) => Wide::Bool(self.bits[*at]),
            Out::Product(parts) => Wide::product(all(parts)),
            Out::Variant(tag, parts) => Wide::variant(*tag, all(parts)),
            Out::Pick(bits, sides) => {
                let (yes, no) = (self.wide(&sides.0), self.wide(&sides.1));
                Wide::blend(&no, &yes, self.bits[*bits], self.live)
            }
        }
    }
}

// ---- following --------------------------------------------------------------

/// Which lanes hold an exact integer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exact<T> {
    No,
    Yes,
    Some(T),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Truth {
    Known(bool),
    Mask(Id),
}

#[derive(Clone, Debug)]
enum Sym {
    Place(usize),
    Const(Val),
    Number(Id, Exact<Id>),
    Mask(Id),
    Product(Rc<[Sym]>),
    Variant(u32, Rc<[Sym]>),
    /// The first where the mask is set.
    Pick(Id, Rc<(Sym, Sym)>),
}

/// Lanes that reach an instruction. `None` for all.
type Path = Option<Id>;

#[derive(Clone)]
struct Scene {
    slots: Vec<Option<Sym>>,
    stack: Vec<Sym>,
    path: Path,
}

/// How much a region held when its lanes were last together.
struct Cut {
    end: usize,
    scene: Scene,
    places: usize,
    numbers: usize,
    masks: usize,
    guards: usize,
    checks: usize,
}

struct Tracer<'m, 'p> {
    machine: &'m mut Machine<'p>,
    spot: Spot,
    fixed: Vec<(CodeId, Wide)>,
    places: Vec<Place>,
    numbers: Vec<(usize, Need)>,
    /// Whether each is one number for all lanes.
    kinds: Vec<bool>,
    masks: Vec<(usize, Vec<u32>, u32)>,
    guards: Vec<Guard>,
    checks: Vec<Check>,
    steps: Vec<Step>,
    same: Vec<bool>,
    known: HashMap<Step, Id>,
    /// Instructions followed so far.
    followed: usize,
    cut: Option<Cut>,
}

/// Follows the code from `at` with the shapes that are there now.
fn trace(machine: &mut Machine<'_>, at: usize, spot: Spot) -> Option<(Shape, Plan)> {
    let program = machine.program;
    let code = &program.module.codes[spot.code.index()];
    let filled = machine.shared.filled[spot.slots..].to_vec();
    let operands = machine.shared.stack.len().checked_sub(spot.floor)?;
    let mut tracer = Tracer {
        machine,
        spot,
        fixed: Vec::new(),
        places: Vec::new(),
        numbers: Vec::new(),
        kinds: Vec::new(),
        masks: Vec::new(),
        guards: Vec::new(),
        checks: Vec::new(),
        steps: Vec::new(),
        same: Vec::new(),
        known: HashMap::new(),
        followed: 0,
        cut: None,
    };
    // Verified code never reads a slot that some way here left empty.
    let slot = |(slot, filled): (usize, &u64)| {
        (filled & spot.live == spot.live).then(|| tracer.place(Root::Slot(slot as u32), Vec::new()))
    };
    let slots = filled.iter().enumerate().map(slot).collect();
    let stack = (0..operands).map(|at| tracer.place(Root::Operand(at as u32), Vec::new()));
    let stack = stack.collect();
    let scene = Scene { slots, stack, path: None };
    // It ends early at whatever a region cannot hold.
    let _ = tracer.follow(spot.code, scene, at, 0);
    let cut = tracer.cut.take()?;
    tracer.finish(code, cut)
}

impl Tracer<'_, '_> {
    fn place(&mut self, root: Root, path: Vec<u32>) -> Sym {
        let place = Place { root, path };
        let known = self.places.iter().position(|p| *p == place);
        Sym::Place(known.unwrap_or_else(|| {
            self.places.push(place);
            self.places.len() - 1
        }))
    }

    fn part_of(&mut self, place: usize, part: usize) -> Sym {
        let Place { root, path } = &self.places[place];
        let (root, mut path) = (*root, path.clone());
        path.push(part as u32);
        self.place(root, path)
    }

    /// What is at a place in this group.
    fn look(&self, place: usize) -> Option<Found<'_>> {
        let Place { root, path } = &self.places[place];
        let shared = &self.machine.shared;
        let root = match root {
            Root::Slot(slot) => &shared.stack[self.spot.base + *slot as usize],
            Root::Operand(at) => shared.stack.get(self.spot.floor + *at as usize)?,
            Root::Fixed(code) => &self.fixed.iter().find(|(known, _)| known == code)?.1,
        };
        find(root, path)
    }

    fn step(&mut self, mut step: Step) -> Option<Id> {
        if let Some(known) = self.known.get(&step) {
            return Some(*known);
        }
        if self.steps.len() == LONGEST {
            return None;
        }
        let same = match step {
            Step::Number(at) => self.kinds[at as usize],
            Step::Mask(_) => false,
            _ => step.operands().all(|id| self.same[*id as usize]),
        };
        let id = self.steps.len() as Id;
        self.steps.push(step);
        self.same.push(same);
        self.known.insert(step, id);
        Some(id)
    }

    fn constant(&mut self, value: f64) -> Option<Id> {
        self.step(Step::Const(value.to_bits()))
    }

    fn check(&mut self, value: Id, path: Path, limit: Limit) {
        let check = Check { value, path, limit };
        if !self.checks.contains(&check) {
            self.checks.push(check);
        }
    }

    // ---- numbers ---------------------------------------------------------

    fn is_number(&self, sym: &Sym) -> bool {
        match sym {
            Sym::Place(place) => {
                matches!(
                    self.look(*place),
                    Some(Found::Val(Val::Num(_)) | Found::Wide(Wide::Num(_)))
                )
            }
            Sym::Const(value) => matches!(value, Val::Num(_)),
            Sym::Number(..) => true,
            Sym::Pick(_, sides) => self.is_number(&sides.0) && self.is_number(&sides.1),
            _ => false,
        }
    }

    /// The input for a place, with the least it has to be.
    fn input(&mut self, place: usize) -> Option<usize> {
        if let Some(known) = self.numbers.iter().position(|(p, _)| *p == place) {
            return Some(known);
        }
        let same = match self.look(place)? {
            Found::Val(Val::Num(_)) => true,
            Found::Wide(Wide::Num(_)) => false,
            _ => return None,
        };
        self.numbers.push((place, Need::Any));
        self.kinds.push(same);
        (self.numbers.len() <= PORTS).then(|| self.numbers.len() - 1)
    }

    /// A number as binary64.
    fn number(&mut self, sym: &Sym) -> Option<Id> {
        match sym {
            Sym::Place(place) => {
                let input = self.input(*place)?;
                self.step(Step::Number(input as u32))
            }
            Sym::Const(Val::Num(value)) => self.constant(value.to_f64()),
            Sym::Number(id, _) => Some(*id),
            Sym::Pick(mask, sides) => {
                let (yes, no) = (self.number(&sides.0)?, self.number(&sides.1)?);
                self.step(Step::Select { mask: *mask, yes, no })
            }
            _ => None,
        }
    }

    /// Which lanes of a number are exact. `None` where a region cannot say.
    fn exact(&mut self, sym: &Sym) -> Option<Exact<Id>> {
        match sym {
            Sym::Place(place) => {
                let input = self.input(*place)?;
                let (same, live) = (self.kinds[input], self.spot.live);
                let is = |need| number(self.look(*place)?, same, need, live);
                let need = match self.numbers[input].1 {
                    Need::Any if is(Need::Real).is_some() => Need::Real,
                    Need::Any => is(Need::Whole).map(|_| Need::Whole)?,
                    known => known,
                };
                self.numbers[input].1 = need;
                Some(if need == Need::Real { Exact::No } else { Exact::Yes })
            }
            Sym::Const(Val::Num(Num::Real(_))) => Some(Exact::No),
            Sym::Const(Val::Num(Num::Rat(value))) => whole(*value).then_some(Exact::Yes),
            Sym::Number(_, exact) => Some(*exact),
            Sym::Pick(mask, sides) => {
                let (yes, no) = (self.exact(&sides.0)?, self.exact(&sides.1)?);
                self.join_exact(*mask, yes, no)
            }
            _ => None,
        }
    }

    fn join_exact(&mut self, mask: Id, yes: Exact<Id>, no: Exact<Id>) -> Option<Exact<Id>> {
        if yes == no {
            return Some(yes);
        }
        let own = |tracer: &mut Self, exact: Exact<Id>| match exact {
            Exact::No => tracer.step(Step::Fill(false)),
            Exact::Yes => tracer.step(Step::Fill(true)),
            Exact::Some(mask) => Some(mask),
        };
        let (yes, no) = (own(self, yes)?, own(self, no)?);
        self.choose(mask, yes, no).map(Exact::Some)
    }

    /// A mask that is `yes` where `mask` is set.
    fn choose(&mut self, mask: Id, yes: Id, no: Id) -> Option<Id> {
        if yes == no {
            return Some(yes);
        }
        let yes = self.step(Step::And(yes, mask))?;
        let no = self.step(Step::Without(no, mask))?;
        self.step(Step::Or(yes, no))
    }

    fn calculate(&mut self, op: Binary, domain: Domain, a: Sym, b: Sym, path: Path) -> Option<Sym> {
        if let (Sym::Const(Val::Num(a)), Sym::Const(Val::Num(b))) = (&a, &b) {
            let value = arithmetic(op, *a, *b, domain, Mode::Sampled).ok()?;
            return Some(Sym::Const(Val::Num(value)));
        }
        if !self.is_number(&a) || !self.is_number(&b) {
            return None;
        }
        let exact = self.both_exact(domain, &a, &b)?;
        let arith = match op {
            Binary::Add => Arith::Add,
            Binary::Sub => Arith::Sub,
            Binary::Mul => Arith::Mul,
            Binary::Div if !exact => Arith::Div,
            Binary::Max => Arith::Max,
            Binary::Min => Arith::Min,
            _ => return None,
        };
        let (a, b) = (self.number(&a)?, self.number(&b)?);
        let mut value = self.step(Step::Arith(arith, a, b))?;
        if !matches!(arith, Arith::Max | Arith::Min) {
            // Division by zero gives no finite number either.
            self.check(value, path, if exact { Limit::Whole } else { Limit::Finite });
        }
        if exact && arith == Arith::Mul {
            // An exact zero has no sign.
            let zero = self.constant(0.0)?;
            value = self.step(Step::Arith(Arith::Add, value, zero))?;
        }
        Some(Sym::Number(value, if exact { Exact::Yes } else { Exact::No }))
    }

    /// Whether an operation keeps its operands exact in every lane.
    fn both_exact(&mut self, domain: Domain, a: &Sym, b: &Sym) -> Option<bool> {
        if matches!(domain, Domain::Open | Domain::Real) {
            return Some(false);
        }
        let (a, b) = (self.exact(a), self.exact(b));
        match (domain, a, b) {
            (_, Some(Exact::Yes), Some(Exact::Yes)) => Some(true),
            (Domain::Rat, Some(Exact::No), _) | (Domain::Rat, _, Some(Exact::No)) => Some(false),
            _ => None,
        }
    }

    fn contrast(&mut self, op: Binary, domain: Domain, a: Sym, b: Sym) -> Option<Sym> {
        if !self.is_number(&a) || !self.is_number(&b) {
            return None;
        }
        self.both_exact(domain, &a, &b)?;
        let relation = match op {
            Binary::Lt => Relation::Lt,
            Binary::Le => Relation::Le,
            Binary::Gt => Relation::Gt,
            Binary::Ge => Relation::Ge,
            Binary::Eq => Relation::Eq,
            Binary::Ne => Relation::Ne,
            _ => return None,
        };
        let (a, b) = (self.number(&a)?, self.number(&b)?);
        self.step(Step::Test(relation, a, b)).map(Sym::Mask)
    }

    fn negate(&mut self, domain: Domain, a: Sym) -> Option<Sym> {
        let exact = self.both_exact(domain, &a, &a)?;
        let a = self.number(&a)?;
        let mut value = self.step(Step::Apply(Function::Negate, a))?;
        if exact {
            let zero = self.constant(0.0)?;
            value = self.step(Step::Arith(Arith::Add, value, zero))?;
        }
        Some(Sym::Number(value, if exact { Exact::Yes } else { Exact::No }))
    }

    fn pure(&mut self, op: Pure, scene: &mut Scene) -> Option<Sym> {
        if op == Pure::AfterTax {
            let (rate, gross) = (scene.stack.pop()?, scene.stack.pop()?);
            let one = Sym::Const(Val::Num(Num::Real(1.0)));
            let kept = self.calculate(Binary::Sub, Domain::Open, one, rate, scene.path)?;
            return self.calculate(Binary::Mul, Domain::Open, gross, kept, scene.path);
        }
        let function = function(op)?;
        let a = scene.stack.pop()?;
        if !self.is_number(&a) {
            return None;
        }
        let keeps =
            matches!(function, Function::Abs | Function::Floor | Function::Ceil | Function::Round);
        let exact = if keeps { self.exact(&a)? } else { Exact::No };
        let a = self.number(&a)?;
        let value = self.step(Step::Apply(function, a))?;
        if !keeps {
            self.check(value, scene.path, Limit::Finite);
        }
        Some(Sym::Number(value, exact))
    }

    // ---- truth values and shapes ------------------------------------------

    fn mask(&mut self, truth: Truth) -> Option<Id> {
        match truth {
            Truth::Known(value) => self.step(Step::Fill(value)),
            Truth::Mask(mask) => Some(mask),
        }
    }

    fn not(&mut self, truth: Truth) -> Option<Truth> {
        Some(match truth {
            Truth::Known(value) => Truth::Known(!value),
            Truth::Mask(mask) => Truth::Mask(match self.steps[mask as usize] {
                Step::Not(inner) => inner,
                _ => self.step(Step::Not(mask))?,
            }),
        })
    }

    /// Where a value has a tag at a path. Truth values have the tags 0 and 1.
    fn test(&mut self, sym: &Sym, path: &[u32], tag: u32) -> Option<Truth> {
        match sym {
            Sym::Place(place) => {
                let live = self.spot.live;
                match self.look(*place)? {
                    Found::Val(value) => {
                        let holds = tag_of(value, path)? == tag;
                        let path = path.to_vec();
                        self.guards.push(Guard::Tag { place: *place, path, tag, holds });
                        Some(Truth::Known(holds))
                    }
                    Found::Wide(value) => {
                        value.tagged(path, tag, live)?;
                        let own = (*place, path.to_vec(), tag);
                        let known = self.masks.iter().position(|m| *m == own);
                        let at = known.unwrap_or_else(|| {
                            self.masks.push(own);
                            self.masks.len() - 1
                        });
                        if at >= PORTS {
                            return None;
                        }
                        self.step(Step::Mask(at as u32)).map(Truth::Mask)
                    }
                }
            }
            Sym::Const(value) => Some(Truth::Known(tag_of(value, path)? == tag)),
            Sym::Mask(mask) if path.is_empty() => match tag {
                0 => self.not(Truth::Mask(*mask)),
                _ => Some(Truth::Mask(*mask)),
            },
            Sym::Variant(own, _) if path.is_empty() => Some(Truth::Known(*own == tag)),
            Sym::Product(parts) | Sym::Variant(_, parts) => {
                let (first, rest) = path.split_first()?;
                self.test(parts.get(*first as usize)?, rest, tag)
            }
            Sym::Pick(mask, sides) => {
                let yes = self.test(&sides.0, path, tag)?;
                let no = self.test(&sides.1, path, tag)?;
                if yes == no {
                    return Some(yes);
                }
                let (yes, no) = (self.mask(yes)?, self.mask(no)?);
                self.choose(*mask, yes, no).map(Truth::Mask)
            }
            Sym::Number(..) | Sym::Mask(_) => None,
        }
    }

    fn truth(&mut self, sym: &Sym) -> Option<Truth> {
        self.is_truth(sym).then_some(())?;
        self.test(sym, &[], 1)
    }

    fn is_truth(&self, sym: &Sym) -> bool {
        match sym {
            Sym::Place(place) => {
                matches!(
                    self.look(*place),
                    Some(Found::Val(Val::Bool(_)) | Found::Wide(Wide::Bool(_)))
                )
            }
            Sym::Const(value) => matches!(value, Val::Bool(_)),
            Sym::Mask(_) => true,
            Sym::Pick(_, sides) => self.is_truth(&sides.0) && self.is_truth(&sides.1),
            _ => false,
        }
    }

    /// All parts of a product or variant.
    fn parts(&mut self, sym: &Sym, count: usize) -> Option<Vec<Sym>> {
        let all = match sym {
            Sym::Product(parts) | Sym::Variant(_, parts) => parts.to_vec(),
            Sym::Const(Val::Product(parts) | Val::Variant(_, Some(parts))) => {
                parts.iter().cloned().map(Sym::Const).collect()
            }
            Sym::Const(Val::Variant(_, None)) => Vec::new(),
            Sym::Place(place) => {
                (self.look(*place)?.width()? == count).then_some(())?;
                self.guards.push(Guard::Width { place: *place, count });
                (0..count).map(|part| self.part_of(*place, part)).collect()
            }
            Sym::Pick(mask, sides) => {
                let (yes, no) = (self.parts(&sides.0, count)?, self.parts(&sides.1, count)?);
                let pairs = yes.into_iter().zip(no);
                pairs.map(|(yes, no)| self.join(*mask, yes, no)).collect::<Option<_>>()?
            }
            _ => return None,
        };
        (all.len() == count).then_some(all)
    }

    fn field(&mut self, sym: &Sym, part: usize) -> Option<Sym> {
        match sym {
            Sym::Product(parts) => parts.get(part).cloned(),
            Sym::Const(Val::Product(parts)) => parts.get(part).cloned().map(Sym::Const),
            Sym::Place(place) => {
                (part < self.look(*place)?.width()?).then(|| self.part_of(*place, part))
            }
            Sym::Pick(mask, sides) => {
                let (yes, no) = (self.field(&sides.0, part)?, self.field(&sides.1, part)?);
                self.join(*mask, yes, no)
            }
            _ => None,
        }
    }

    /// `yes` where the mask is set, and else `no`.
    fn join(&mut self, mask: Id, yes: Sym, no: Sym) -> Option<Sym> {
        if alike(&yes, &no) {
            return Some(yes);
        }
        let inside = match (&yes, &no) {
            (Sym::Product(a), Sym::Product(b)) if a.len() == b.len() => Some((None, a, b)),
            (Sym::Variant(t, a), Sym::Variant(u, b)) if t == u && a.len() == b.len() => {
                Some((Some(*t), a, b))
            }
            _ => None,
        };
        if let Some((tag, a, b)) = inside {
            let pairs = a.iter().zip(b.iter());
            let parts: Rc<[Sym]> =
                pairs.map(|(a, b)| self.join(mask, a.clone(), b.clone())).collect::<Option<_>>()?;
            return Some(tag.map_or(Sym::Product(parts.clone()), |tag| Sym::Variant(tag, parts)));
        }
        if self.is_truth(&yes) && self.is_truth(&no) {
            let (yes, no) = (self.truth(&yes)?, self.truth(&no)?);
            let (yes, no) = (self.mask(yes)?, self.mask(no)?);
            return self.choose(mask, yes, no).map(Sym::Mask);
        }
        if self.is_number(&yes)
            && self.is_number(&no)
            && let (Some(a), Some(b)) = (self.exact(&yes), self.exact(&no))
        {
            let exact = self.join_exact(mask, a, b)?;
            let (yes, no) = (self.number(&yes)?, self.number(&no)?);
            let value = self.step(Step::Select { mask, yes, no })?;
            return Some(Sym::Number(value, exact));
        }
        Some(Sym::Pick(mask, Rc::new((yes, no))))
    }

    // ---- control -----------------------------------------------------------

    /// The lanes of two paths, if together they are the ones that once parted,
    /// and what told them apart: the second has it.
    fn whole(&self, a: Path, b: Path) -> Option<(Path, Id, bool)> {
        let (a, b) = (a?, b?);
        let (one, other) = (self.steps[a as usize], self.steps[b as usize]);
        match (one, other) {
            (Step::Without(p, c), Step::And(q, d)) if p == q && c == d => Some((Some(p), c, true)),
            (Step::And(p, c), Step::Without(q, d)) if p == q && c == d => Some((Some(p), c, false)),
            (Step::Not(c), _) if c == b => Some((None, c, true)),
            (_, Step::Not(c)) if c == a => Some((None, c, false)),
            _ => None,
        }
    }

    /// Joins all scenes that are at one instruction.
    fn meet(&mut self, mut scenes: Vec<Scene>) -> Option<Scene> {
        while scenes.len() > 1 {
            let count = scenes.len();
            let pairs = (0..count).flat_map(|a| (a + 1..count).map(move |b| (a, b)));
            let fit = |(a, b): (usize, usize)| {
                self.whole(scenes[a].path, scenes[b].path).map(|found| (a, b, found))
            };
            let found = pairs.into_iter().find_map(fit);
            let (a, b, path, mask, second) = match found {
                Some((a, b, (path, mask, second))) => (a, b, path, mask, second),
                None => {
                    let (a, b) = (scenes[0].path?, scenes[1].path?);
                    (0, 1, Some(self.step(Step::Or(a, b))?), b, true)
                }
            };
            let other = scenes.swap_remove(b);
            let one = std::mem::replace(
                &mut scenes[a],
                Scene { slots: Vec::new(), stack: Vec::new(), path },
            );
            let (yes, no) = if second { (other, one) } else { (one, other) };
            (yes.stack.len() == no.stack.len()).then_some(())?;
            let mut slots = Vec::with_capacity(yes.slots.len());
            for pair in yes.slots.into_iter().zip(no.slots) {
                slots.push(match pair {
                    (Some(yes), Some(no)) => Some(self.join(mask, yes, no)?),
                    // Nobody reads what only some lanes have.
                    (one, other) => one.or(other),
                });
            }
            let mut stack = Vec::with_capacity(yes.stack.len());
            for (yes, no) in yes.stack.into_iter().zip(no.stack) {
                stack.push(self.join(mask, yes, no)?);
            }
            scenes[a] = Scene { slots, stack, path };
        }
        scenes.pop()
    }

    /// Follows a code to its end, as `flow` runs it, and gives its result.
    fn follow(&mut self, id: CodeId, mut scene: Scene, mut at: usize, depth: usize) -> Option<Sym> {
        let program = self.machine.program;
        let code = &program.module.codes[id.index()];
        let mut waiting: Vec<(usize, Scene)> = Vec::new();
        loop {
            if let Some(next) = waiting.iter().map(|w| w.0).min().filter(|next| at >= *next) {
                waiting.push((at, scene));
                let here = waiting.extract_if(.., |w| w.0 == next).map(|w| w.1).collect();
                (at, scene) = (next, self.meet(here)?);
                continue;
            }
            if depth == 0 && waiting.is_empty() && scene.path.is_none() {
                self.cut = Some(Cut {
                    end: at,
                    scene: scene.clone(),
                    places: self.places.len(),
                    numbers: self.numbers.len(),
                    masks: self.masks.len(),
                    guards: self.guards.len(),
                    checks: self.checks.len(),
                });
            }
            let Some(op) = code.ops.get(at) else { break };
            self.followed += 1;
            (self.followed < FOLLOWED).then_some(())?;
            at += 1;
            let value = match op {
                Op::Const(index) => Sym::Const(self.machine.constants[index.index()].clone()),
                Op::Copy(slot) | Op::Peek(slot) | Op::Move(slot) => {
                    scene.slots[slot.index()].clone()?
                }
                Op::Store(slot) => {
                    let value = scene.stack.pop()?;
                    scene.slots[slot.index()] = Some(value);
                    continue;
                }
                Op::Drop => {
                    scene.stack.pop()?;
                    continue;
                }
                Op::Field(part) => {
                    let value = scene.stack.pop()?;
                    self.field(&value, *part as usize)?
                }
                Op::Product { count, .. } => {
                    let from = scene.stack.len().checked_sub(*count as usize)?;
                    Sym::Product(scene.stack.split_off(from).into())
                }
                Op::Variant { tag, count: 0 } => Sym::Const(Val::Variant(*tag, None)),
                Op::Variant { tag, count } => {
                    let from = scene.stack.len().checked_sub(*count as usize)?;
                    Sym::Variant(*tag, scene.stack.split_off(from).into())
                }
                Op::Unpack(parts) => {
                    let value = scene.stack.pop()?;
                    let parts = self.parts(&value, parts.len())?;
                    scene.stack.extend(parts);
                    continue;
                }
                Op::Test { slot, path, tag } => {
                    let value = scene.slots[slot.index()].clone()?;
                    match self.test(&value, path, *tag)? {
                        Truth::Known(value) => Sym::Const(Val::Bool(value)),
                        Truth::Mask(mask) => Sym::Mask(mask),
                    }
                }
                Op::Jump(to) => {
                    at = *to as usize;
                    continue;
                }
                Op::JumpUnless(to) => {
                    let value = scene.stack.pop()?;
                    match self.truth(&value)? {
                        Truth::Known(true) => {}
                        Truth::Known(false) => at = *to as usize,
                        Truth::Mask(mask) => {
                            let leave = match scene.path {
                                None => match self.not(Truth::Mask(mask))? {
                                    Truth::Mask(mask) => mask,
                                    Truth::Known(_) => return None,
                                },
                                Some(path) => self.step(Step::Without(path, mask))?,
                            };
                            let stay = match scene.path {
                                None => mask,
                                Some(path) => self.step(Step::And(path, mask))?,
                            };
                            waiting
                                .push((*to as usize, Scene { path: Some(leave), ..scene.clone() }));
                            scene.path = Some(stay);
                        }
                    }
                    continue;
                }
                Op::Call(callee) => self.call(*callee, &mut scene, depth)?,
                Op::Not => {
                    let value = scene.stack.pop()?;
                    let truth = self.truth(&value)?;
                    match self.not(truth)? {
                        Truth::Known(value) => Sym::Const(Val::Bool(value)),
                        Truth::Mask(mask) => Sym::Mask(mask),
                    }
                }
                Op::Negate(domain) => {
                    let value = scene.stack.pop()?;
                    self.is_number(&value).then_some(())?;
                    self.negate(*domain, value)?
                }
                Op::Binary(op, domain) => {
                    let (b, a) = (scene.stack.pop()?, scene.stack.pop()?);
                    match op {
                        Binary::Lt
                        | Binary::Le
                        | Binary::Gt
                        | Binary::Ge
                        | Binary::Eq
                        | Binary::Ne => self.contrast(*op, *domain, a, b)?,
                        _ => self.calculate(*op, *domain, a, b, scene.path)?,
                    }
                }
                Op::Pure(pure) => self.pure(*pure, &mut scene)?,
                Op::Mark(source) => {
                    self.machine.scales.iter().all(|(scaled, _)| scaled != source).then_some(())?;
                    self.guards.push(Guard::Unscaled(*source));
                    continue;
                }
                _ => return None,
            };
            scene.stack.push(value);
        }
        Some(scene.stack.pop().unwrap_or(Sym::Const(Val::Unit)))
    }

    fn call(&mut self, id: CodeId, scene: &mut Scene, depth: usize) -> Option<Sym> {
        let program = self.machine.program;
        let (code, facts) = (&program.module.codes[id.index()], &program.facts[id.index()]);
        if code.params == 0 && facts.fixed() {
            if !self.fixed.iter().any(|(known, _)| *known == id) {
                let value = self.machine.fixed_value(id, self.spot.live)?;
                self.fixed.push((id, Wide::Same(value)));
            }
            return Some(self.place(Root::Fixed(id), Vec::new()));
        }
        if facts.repeatable() || !code.captures.is_empty() || depth == DEPTH {
            return None;
        }
        let from = scene.stack.len().checked_sub(code.params as usize)?;
        let mut slots: Vec<Option<Sym>> =
            scene.stack.split_off(from).into_iter().map(Some).collect();
        slots.resize(code.slots.len(), None);
        self.follow(id, Scene { slots, stack: Vec::new(), path: scene.path }, 0, depth + 1)
    }

    // ---- the plan ------------------------------------------------------------

    fn finish(mut self, code: &omen_mir::Code, cut: Cut) -> Option<(Shape, Plan)> {
        // Whatever came after the cut goes, and so may what only it assumed.
        self.numbers.truncate(cut.numbers);
        self.kinds.truncate(cut.numbers);
        self.masks.truncate(cut.masks);
        self.guards.truncate(cut.guards);
        self.checks.truncate(cut.checks);
        let mut plan =
            Plan { numbers: self.kinds.clone(), masks: self.masks.len(), ..Plan::default() };
        let mut slots = Vec::new();
        if cut.end < code.ops.len() {
            let read = read_later(code, &self.machine.program.module, cut.end);
            for (slot, value) in cut.scene.slots.iter().enumerate() {
                let Some(value) = value else { continue };
                let own =
                    |place: &Place| place.root == Root::Slot(slot as u32) && place.path.is_empty();
                let kept = matches!(value, Sym::Place(place) if own(&self.places[*place]));
                if !kept && read.as_ref().is_none_or(|read| read.contains(&slot)) {
                    slots.push((slot, self.out(value, &mut plan)?));
                }
            }
        }
        let operands = cut.scene.stack.iter().map(|value| self.out(value, &mut plan));
        let operands = operands.collect::<Option<Vec<Out>>>()?;
        self.places.truncate(cut.places);
        // Sums, differences and products of what is not finite are not finite.
        let covered = |check: &Check| {
            check.limit == Limit::Finite && self.checks.iter().any(|later| {
                let step = self.steps[later.value as usize];
                let carries = matches!(step, Step::Arith(Arith::Add | Arith::Sub | Arith::Mul, a, b)
                        if a == check.value || b == check.value);
                carries && later.path == check.path
            })
        };
        plan.checks = self.checks.iter().filter(|check| !covered(check)).copied().collect();
        self.keep(&mut plan);
        let works =
            |step: &&Step| matches!(step, Step::Arith(..) | Step::Apply(..) | Step::Test(..));
        if plan.steps.iter().filter(works).count() < WORTH {
            return None;
        }
        let Tracer { places, numbers, masks, guards, .. } = self;
        let end = cut.end;
        Some((Shape { end, places, numbers, masks, guards, slots, operands }, plan))
    }

    fn out(&self, value: &Sym, plan: &mut Plan) -> Option<Out> {
        fn port(all: &mut Vec<Id>, id: Id) -> Option<usize> {
            let known = all.iter().position(|known| *known == id);
            let at = known.unwrap_or_else(|| {
                all.push(id);
                all.len() - 1
            });
            (at < PORTS).then_some(at)
        }
        Some(match value {
            Sym::Place(place) => Out::Place(*place),
            Sym::Const(value) => Out::Const(value.clone()),
            Sym::Number(id, exact) => match exact {
                Exact::No | Exact::Yes if self.same[*id as usize] => {
                    Out::One(port(&mut plan.ones, *id)?, *exact == Exact::Yes)
                }
                Exact::No => Out::Column(port(&mut plan.columns, *id)?, Exact::No),
                Exact::Yes => Out::Column(port(&mut plan.columns, *id)?, Exact::Yes),
                Exact::Some(mask) => {
                    let mask = Exact::Some(port(&mut plan.bits, *mask)?);
                    Out::Column(port(&mut plan.columns, *id)?, mask)
                }
            },
            Sym::Mask(mask) => Out::Bits(port(&mut plan.bits, *mask)?),
            Sym::Product(parts) => {
                Out::Product(parts.iter().map(|p| self.out(p, plan)).collect::<Option<_>>()?)
            }
            Sym::Variant(tag, parts) => {
                Out::Variant(*tag, parts.iter().map(|p| self.out(p, plan)).collect::<Option<_>>()?)
            }
            Sym::Pick(mask, sides) => {
                let mask = port(&mut plan.bits, *mask)?;
                Out::Pick(mask, Box::new((self.out(&sides.0, plan)?, self.out(&sides.1, plan)?)))
            }
        })
    }

    /// Moves the steps that something needs into the plan.
    fn keep(&self, plan: &mut Plan) {
        let mut used = vec![false; self.steps.len()];
        let checked = plan.checks.iter().flat_map(|check| [Some(check.value), check.path]);
        let given = plan.columns.iter().chain(&plan.ones).chain(&plan.bits).copied();
        checked.flatten().chain(given).for_each(|id| used[id as usize] = true);
        for (at, step) in self.steps.iter().enumerate().rev() {
            if used[at] {
                step.clone().operands().for_each(|id| used[*id as usize] = true);
            }
        }
        let mut places = vec![0; self.steps.len()];
        for (at, step) in self.steps.iter().enumerate().filter(|(at, _)| used[*at]) {
            places[at] = plan.steps.len() as Id;
            let mut step = *step;
            step.operands().for_each(|id| *id = places[*id as usize]);
            plan.steps.push(step);
            plan.same.push(self.same[at]);
        }
        let given = plan.columns.iter_mut().chain(&mut plan.ones).chain(&mut plan.bits);
        given.for_each(|id| *id = places[*id as usize]);
        for check in &mut plan.checks {
            check.value = places[check.value as usize];
            check.path = check.path.map(|path| places[path as usize]);
        }
    }
}

fn alike(a: &Sym, b: &Sym) -> bool {
    let all = |a: &Rc<[Sym]>, b: &Rc<[Sym]>| {
        Rc::ptr_eq(a, b) || a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| alike(a, b))
    };
    match (a, b) {
        (Sym::Place(a), Sym::Place(b)) => a == b,
        (Sym::Const(a), Sym::Const(b)) => crate::codec::same(a, b),
        (Sym::Number(a, x), Sym::Number(b, y)) => a == b && x == y,
        (Sym::Mask(a), Sym::Mask(b)) => a == b,
        (Sym::Product(a), Sym::Product(b)) => all(a, b),
        (Sym::Variant(t, a), Sym::Variant(u, b)) => t == u && all(a, b),
        (Sym::Pick(m, a), Sym::Pick(n, b)) => m == n && Rc::ptr_eq(a, b),
        _ => false,
    }
}

/// Slots that the code reads from an instruction on. `None` for perhaps all.
fn read_later(code: &omen_mir::Code, module: &omen_mir::Module, from: usize) -> Option<Vec<usize>> {
    let mut read = Vec::new();
    for op in &code.ops[from..] {
        match op {
            Op::Copy(slot) | Op::Move(slot) | Op::Peek(slot) => read.push(slot.index()),
            Op::Test { slot, .. } => read.push(slot.index()),
            Op::Compare(_) => return None,
            _ => {
                if let Some((block, _)) = op.block() {
                    let captures = &module.codes[block.index()].captures;
                    read.extend(captures.iter().map(|capture| capture.outer.index()));
                }
            }
        }
    }
    Some(read)
}
