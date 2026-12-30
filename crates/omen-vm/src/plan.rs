//! Straight-line programs over 64 lanes.
//!
//! A [`Plan`] is what a stretch of verified code does to numbers and truth
//! values once its calls are inlined and its branches are masks. Every lane
//! computes every step, and what a lane would not have reached is neither used
//! nor checked. A step is one strict IEEE operation or one function of
//! [`Function`], so any order of lanes and any register gives the same bits.

use crate::functions::nearest;
use crate::math;
use crate::wide::{LANES, each};
use std::cell::RefCell;

/// A step by its place.
pub type Id = u32;

/// Sixty-four numbers, one per lane.
pub type Column = [f64; LANES];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    /// `if a >= b { a } else { b }`.
    Max,
    /// `if a <= b { a } else { b }`.
    Min,
}

impl Arith {
    #[inline(always)]
    fn of(self, a: f64, b: f64) -> f64 {
        match self {
            Arith::Add => a + b,
            Arith::Sub => a - b,
            Arith::Mul => a * b,
            Arith::Div => a / b,
            Arith::Max => {
                if a >= b {
                    a
                } else {
                    b
                }
            }
            Arith::Min => {
                if a <= b {
                    a
                } else {
                    b
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Relation {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Function {
    Negate,
    Abs,
    Floor,
    Ceil,
    Round,
    Sqrt,
    Exp,
    Ln,
    NormalCdf,
    NormalIcdf,
}

impl Function {
    /// The value, and NaN outside the domain.
    pub fn apply(self, x: f64) -> f64 {
        match self {
            Function::Negate => -x,
            Function::Abs => x.abs(),
            Function::Floor => x.floor(),
            Function::Ceil => x.ceil(),
            Function::Round => nearest(x),
            Function::Sqrt => x.sqrt(),
            // A lane that does not count may hold anything.
            _ if !x.is_finite() => f64::NAN,
            Function::Exp => math::exp(x),
            Function::Ln if x > 0.0 => math::ln(x),
            Function::NormalCdf => math::normal_cdf(x),
            Function::NormalIcdf if x > 0.0 && x < 1.0 => math::normal_quantile(x),
            Function::Ln | Function::NormalIcdf => f64::NAN,
        }
    }
}

/// Operands are earlier steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    /// The bits of a number.
    Const(u64),
    /// A number from outside.
    Number(u32),
    /// Truth values from outside.
    Mask(u32),
    Arith(Arith, Id, Id),
    Apply(Function, Id),
    Test(Relation, Id, Id),
    /// Truth values, one for every lane.
    Fill(bool),
    And(Id, Id),
    /// The first and not the second.
    Without(Id, Id),
    Or(Id, Id),
    Not(Id),
    Select {
        mask: Id,
        yes: Id,
        no: Id,
    },
}

impl Step {
    pub fn is_mask(&self) -> bool {
        matches!(
            self,
            Step::Mask(_)
                | Step::Test(..)
                | Step::Fill(_)
                | Step::And(..)
                | Step::Without(..)
                | Step::Or(..)
                | Step::Not(_)
        )
    }

    pub(crate) fn operands(&mut self) -> impl Iterator<Item = &mut Id> {
        let all = match self {
            Step::Const(_) | Step::Number(_) | Step::Mask(_) | Step::Fill(_) => [None, None, None],
            Step::Apply(_, a) | Step::Not(a) => [Some(a), None, None],
            Step::Arith(_, a, b)
            | Step::Test(_, a, b)
            | Step::And(a, b)
            | Step::Without(a, b)
            | Step::Or(a, b) => [Some(a), Some(b), None],
            Step::Select { mask, yes, no } => [Some(mask), Some(yes), Some(no)],
        };
        all.into_iter().flatten()
    }
}

/// What a number has to be in every lane that reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// Else the world has a fault.
    Finite,
    /// Smaller than 2^53, else binary64 is not enough.
    Whole,
}

impl Limit {
    /// Magnitudes have to stay below it. NaN does not.
    pub fn bound(self) -> f64 {
        match self {
            Limit::Finite => f64::INFINITY,
            Limit::Whole => crate::wide::WHOLE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Check {
    pub value: Id,
    /// The lanes that reach it. `None` for all.
    pub path: Option<Id>,
    pub limit: Limit,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Steps with one value for all lanes.
    pub same: Vec<bool>,
    /// For each number from outside, whether it is one for all lanes.
    pub numbers: Vec<bool>,
    /// How many masks come from outside.
    pub masks: usize,
    pub checks: Vec<Check>,
    /// Numbers to give as columns.
    pub columns: Vec<Id>,
    /// Numbers to give once, each the same in all lanes.
    pub ones: Vec<Id>,
    /// Truth values to give.
    pub bits: Vec<Id>,
}

/// Most numbers and masks from outside, and most results of a kind.
pub const PORTS: usize = 32;

#[derive(Clone, Copy, Debug)]
pub enum Number<'a> {
    One(f64),
    All(&'a Column),
}

/// Everything one run of a kernel reads and writes. Each slice is as long as the
/// plan says, and each number is of the kind it says.
pub struct Frame<'a> {
    pub live: u64,
    pub numbers: &'a [Number<'a>],
    pub masks: &'a [u64],
    pub columns: &'a mut [Column],
    pub ones: &'a mut [f64],
    pub bits: &'a mut [u64],
}

impl Frame<'_> {
    /// Whether it is one that a plan describes.
    pub fn fits(&self, plan: &Plan) -> bool {
        self.numbers.len() == plan.numbers.len()
            && self.numbers.iter().zip(&plan.numbers).all(|(n, same)| match n {
                Number::One(_) => *same,
                Number::All(_) => !*same,
            })
            && self.masks.len() == plan.masks
            && self.columns.len() == plan.columns.len()
            && self.ones.len() == plan.ones.len()
            && self.bits.len() == plan.bits.len()
    }
}

/// A plan that is ready to run.
pub trait Kernel: Send + Sync {
    /// Gives `false` if some check failed in a live lane. The results then mean
    /// nothing.
    fn run(&self, frame: &mut Frame<'_>) -> bool;
}

/// Runs a plan step by step in loops over columns. It needs no compiler and is
/// what one has to equal.
pub struct Loops(pub Plan);

#[derive(Clone, Copy)]
enum Held {
    One(f64),
    /// A column from outside.
    Given(u32),
    /// A column of this run.
    Own(u32),
    Mask(u64),
}

thread_local! {
    static SCRATCH: RefCell<(Vec<Column>, Vec<Held>)> = const { RefCell::new((Vec::new(), Vec::new())) };
}

impl Kernel for Loops {
    fn run(&self, frame: &mut Frame<'_>) -> bool {
        assert!(frame.fits(&self.0), "a frame for another plan");
        SCRATCH.with_borrow_mut(|(columns, held)| self.walk(frame, columns, held))
    }
}

impl Loops {
    fn walk(&self, frame: &mut Frame<'_>, own: &mut Vec<Column>, held: &mut Vec<Held>) -> bool {
        let plan = &self.0;
        held.clear();
        if own.len() < plan.steps.len() {
            own.resize(plan.steps.len(), [0.0; LANES]);
        }
        for (at, step) in plan.steps.iter().enumerate() {
            let (before, after) = own.split_at_mut(at);
            let out = &mut after[0];
            let side = |id: Id| match held[id as usize] {
                Held::One(x) => Number::One(x),
                Held::Given(place) => frame.numbers[place as usize],
                Held::Own(place) => Number::All(&before[place as usize]),
                Held::Mask(_) => unreachable!("a mask is no number"),
            };
            let mask = |id: Id| match held[id as usize] {
                Held::Mask(lanes) => lanes,
                _ => unreachable!("a number is no mask"),
            };
            let column = Held::Own(at as u32);
            let value = match *step {
                Step::Const(bits) => Held::One(f64::from_bits(bits)),
                Step::Number(place) => match frame.numbers[place as usize] {
                    Number::One(x) => Held::One(x),
                    Number::All(_) => Held::Given(place),
                },
                Step::Mask(place) => Held::Mask(frame.masks[place as usize]),
                Step::Arith(op, a, b) => match (side(a), side(b)) {
                    (Number::One(a), Number::One(b)) => Held::One(op.of(a, b)),
                    (a, b) => {
                        // One loop per operation, which the compiler widens.
                        match op {
                            Arith::Add => zip(out, a, b, |a, b| a + b),
                            Arith::Sub => zip(out, a, b, |a, b| a - b),
                            Arith::Mul => zip(out, a, b, |a, b| a * b),
                            Arith::Div => zip(out, a, b, |a, b| a / b),
                            Arith::Max => zip(out, a, b, |a, b| Arith::Max.of(a, b)),
                            Arith::Min => zip(out, a, b, |a, b| Arith::Min.of(a, b)),
                        }
                        column
                    }
                },
                Step::Apply(function, a) => match side(a) {
                    Number::One(x) => Held::One(function.apply(x)),
                    Number::All(all) => {
                        match function {
                            Function::Negate => map(out, all, |x| -x),
                            Function::Abs => map(out, all, f64::abs),
                            Function::Sqrt => map(out, all, f64::sqrt),
                            _ => map(out, all, |x| function.apply(x)),
                        }
                        column
                    }
                },
                Step::Test(relation, a, b) => Held::Mask(match relation {
                    Relation::Lt => test(side(a), side(b), |a, b| a < b),
                    Relation::Le => test(side(a), side(b), |a, b| a <= b),
                    Relation::Gt => test(side(a), side(b), |a, b| a > b),
                    Relation::Ge => test(side(a), side(b), |a, b| a >= b),
                    Relation::Eq => test(side(a), side(b), |a, b| a == b),
                    Relation::Ne => test(side(a), side(b), |a, b| a != b),
                }),
                Step::Fill(value) => Held::Mask(if value { u64::MAX } else { 0 }),
                Step::And(a, b) => Held::Mask(mask(a) & mask(b)),
                Step::Without(a, b) => Held::Mask(mask(a) & !mask(b)),
                Step::Or(a, b) => Held::Mask(mask(a) | mask(b)),
                Step::Not(a) => Held::Mask(!mask(a)),
                Step::Select { mask: lanes, yes, no } if plan.same[at] => {
                    held[if mask(lanes) == 0 { no } else { yes } as usize]
                }
                Step::Select { mask: lanes, yes, no } => {
                    let lanes = mask(lanes);
                    let chosen: Column = std::array::from_fn(|lane| {
                        f64::from_bits((lanes >> lane & 1).wrapping_neg())
                    });
                    select(out, &chosen, side(yes), side(no));
                    column
                }
            };
            held.push(value);
        }
        let number = |id: Id| match held[id as usize] {
            Held::One(x) => Number::One(x),
            Held::Given(place) => frame.numbers[place as usize],
            Held::Own(place) => Number::All(&own[place as usize]),
            Held::Mask(_) => unreachable!("a mask is no number"),
        };
        let mask = |id: Id| match held[id as usize] {
            Held::Mask(lanes) => lanes,
            _ => unreachable!("a number is no mask"),
        };
        for check in &plan.checks {
            let lanes = check.path.map_or(u64::MAX, mask) & frame.live;
            let bound = check.limit.bound();
            let fine = match number(check.value) {
                Number::One(x) => x.abs() < bound || lanes == 0,
                Number::All(all) => {
                    // NaN is not below it.
                    let fine = all.iter().fold(1, |all, x| all & u64::from(x.abs() < bound));
                    fine == 1 || each(lanes).all(|lane| all[lane].abs() < bound)
                }
            };
            if !fine {
                return false;
            }
        }
        for (out, id) in frame.columns.iter_mut().zip(&plan.columns) {
            match number(*id) {
                Number::One(x) => out.fill(x),
                Number::All(all) => *out = *all,
            }
        }
        for (out, id) in frame.ones.iter_mut().zip(&plan.ones) {
            *out = match number(*id) {
                Number::One(x) => x,
                Number::All(_) => unreachable!("a column is not one number"),
            };
        }
        for (out, id) in frame.bits.iter_mut().zip(&plan.bits) {
            *out = mask(*id);
        }
        true
    }
}

#[inline(always)]
fn map(out: &mut Column, a: &Column, f: impl Fn(f64) -> f64) {
    out.iter_mut().zip(a).for_each(|(o, a)| *o = f(*a));
}

#[inline(always)]
fn zip(out: &mut Column, a: Number<'_>, b: Number<'_>, f: impl Fn(f64, f64) -> f64) {
    match (a, b) {
        (Number::All(a), Number::All(b)) => {
            out.iter_mut().zip(a.iter().zip(b)).for_each(|(o, (a, b))| *o = f(*a, *b));
        }
        (Number::All(a), Number::One(b)) => map(out, a, |a| f(a, b)),
        (Number::One(a), Number::All(b)) => map(out, b, |b| f(a, b)),
        (Number::One(a), Number::One(b)) => out.fill(f(a, b)),
    }
}

/// Takes `yes` where the bits of `chosen` are set, whatever numbers those are.
#[inline(always)]
fn select(out: &mut Column, chosen: &Column, yes: Number<'_>, no: Number<'_>) {
    let spread = |side: Number<'_>| match side {
        Number::One(x) => [x; LANES],
        Number::All(all) => *all,
    };
    let (yes, no) = (spread(yes), spread(no));
    for (o, (m, (y, n))) in out.iter_mut().zip(chosen.iter().zip(yes.iter().zip(&no))) {
        *o = f64::from_bits(m.to_bits() & y.to_bits() | !m.to_bits() & n.to_bits());
    }
}

#[inline(always)]
fn test(a: Number<'_>, b: Number<'_>, f: impl Fn(f64, f64) -> bool) -> u64 {
    let side = |n: Number<'_>| -> Column {
        match n {
            Number::One(x) => [x; LANES],
            Number::All(all) => *all,
        }
    };
    if let (Number::One(a), Number::One(b)) = (a, b) {
        return if f(a, b) { u64::MAX } else { 0 };
    }
    let (a, b) = (side(a), side(b));
    let mut out = [0u8; LANES];
    out.iter_mut().zip(a.iter().zip(&b)).for_each(|(o, (a, b))| *o = u8::from(f(*a, *b)));
    crate::wide::pack(&out)
}
