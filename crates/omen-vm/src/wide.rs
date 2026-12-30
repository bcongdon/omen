//! Values of up to 64 worlds at once, one lane per world.
//!
//! A [`Wide`] is only meaningful in the lanes of the mask it was made for. The
//! other lanes hold anything. Numbers sit in one `f64` column, which also holds
//! every exact integer below 2^53. In such a lane binary64 gives the very sum,
//! difference or product of the exact numbers, or a result of at least 2^53,
//! which sends the operation down the exact path instead.

use crate::fault::Fault;
use crate::num::{Mode, Num, arithmetic, compare, negate};
use crate::value::Val;
use omen_mir::{Binary, Domain};
use omen_types::Rational;
use std::sync::Arc;

/// Worlds that run together.
pub const LANES: usize = 64;

pub(crate) use crate::plan::Column;

/// From here on neighbouring integers can share a binary64.
pub(crate) const WHOLE: f64 = 9_007_199_254_740_992.0;

/// Why 64 worlds cannot go on together. They then run one by one, which also
/// finds the first fault and its context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Some lane failed.
    Fault,
    /// This has no wide form.
    Unfit(&'static str),
}

impl From<Box<Fault>> for Stop {
    fn from(_: Box<Fault>) -> Stop {
        Stop::Fault
    }
}

pub(crate) type Go<T> = Result<T, Stop>;

#[derive(Clone, Debug)]
pub enum Wide {
    /// One value for every lane.
    Same(Val),
    Num(Arc<Nums>),
    Date(Arc<[i64; LANES]>),
    /// A bit per lane.
    Bool(u64),
    Product(Arc<[Wide]>),
    /// Equally long in every lane.
    List(Arc<[Wide]>),
    /// Disjoint lanes by tag.
    Sum(Arc<[Arm]>),
    By(Arc<Bounded>),
    Each(Arc<[Val; LANES]>),
}

/// The lanes that hold one variant.
#[derive(Clone, Debug)]
pub struct Arm {
    tag: u32,
    lanes: u64,
    args: Option<Arc<[Wide]>>,
}

#[derive(Clone, Debug)]
pub struct Bounded {
    bound: Wide,
    reached: u64,
    /// For the lanes that reached it.
    value: Wide,
}

#[derive(Clone, Debug)]
pub struct Nums {
    /// The number as binary64. Never a negative zero in an exact lane.
    pub(crate) x: Column,
    /// Lanes whose number is exact.
    exact: u64,
    /// What they hold, if some lane has a fraction or a large integer.
    rational: Option<Rationals>,
}

#[derive(Clone, Debug)]
enum Rationals {
    Lanes(Box<[Rational; LANES]>),
    /// Places in a table, the last number added to each.
    Table(Arc<[Rational]>, Arc<[u32; LANES]>, u32),
}

impl Rationals {
    fn get(&self, lane: usize) -> Rational {
        match self {
            Rationals::Lanes(all) => all[lane],
            Rationals::Table(all, places, plus) => all[(places[lane] + plus) as usize],
        }
    }
}

/// The lanes of a mask, in order.
pub fn each(mut lanes: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let lane = lanes.trailing_zeros() as usize;
        lanes &= lanes.wrapping_sub(1);
        (lane < LANES).then_some(lane)
    })
}

pub(crate) fn has(lanes: u64, lane: usize) -> bool {
    lanes >> lane & 1 == 1
}

pub(crate) fn whole(value: Rational) -> bool {
    value.is_integer() && value.numerator().unsigned_abs() < WHOLE as u128
}

impl Nums {
    fn new(live: u64, pick: impl Fn(usize) -> Num) -> Nums {
        let mut all = Nums { x: [0.0; LANES], exact: 0, rational: None };
        let mut odd = false;
        for lane in each(live) {
            match pick(lane) {
                Num::Real(x) => all.x[lane] = x,
                Num::Rat(value) => {
                    all.exact |= 1 << lane;
                    all.x[lane] = value.to_f64();
                    odd |= !whole(value);
                }
            }
        }
        if odd {
            let mut held = Box::new([Rational::ZERO; LANES]);
            for lane in each(all.exact) {
                if let Num::Rat(value) = pick(lane) {
                    held[lane] = value;
                }
            }
            all.rational = Some(Rationals::Lanes(held));
        }
        all
    }

    /// The exact lanes, and whether some of them is not just its binary64.
    pub(crate) fn exactness(&self) -> (u64, bool) {
        (self.exact, self.rational.is_some())
    }

    fn get(&self, lane: usize) -> Num {
        match &self.rational {
            _ if !has(self.exact, lane) => Num::Real(self.x[lane]),
            Some(held) => Num::Rat(held.get(lane)),
            None => Num::int(self.x[lane] as i64),
        }
    }
}

/// Where the numbers of an operand are.
#[derive(Clone, Copy)]
pub(crate) enum Side<'a> {
    One(f64),
    All(&'a Column),
}

/// An operand as numbers.
struct Operand<'a> {
    x: Side<'a>,
    exact: u64,
    /// Some exact lane is not just its binary64.
    odd: bool,
}

/// Whether two values are the same bits at little cost. Says no when unsure.
fn alike(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Num(Num::Real(a)), Val::Num(Num::Real(b))) => a.to_bits() == b.to_bits(),
        (Val::Num(Num::Rat(a)), Val::Num(Num::Rat(b))) => a == b,
        (Val::Unit, Val::Unit) => true,
        (Val::Bool(a), Val::Bool(b)) => a == b,
        (Val::Date(a), Val::Date(b)) => a == b,
        (Val::Str(a), Val::Str(b)) => Arc::ptr_eq(a, b),
        (Val::Variant(a, None), Val::Variant(b, None)) => a == b,
        (Val::Variant(a, Some(x)), Val::Variant(b, Some(y))) => a == b && Arc::ptr_eq(x, y),
        (Val::Product(a), Val::Product(b))
        | (Val::List(a), Val::List(b))
        | (Val::Strata(a), Val::Strata(b))
        | (Val::Table(a), Val::Table(b)) => Arc::ptr_eq(a, b) || a.is_empty() && b.is_empty(),
        (Val::Law(a), Val::Law(b)) => Arc::ptr_eq(a, b),
        (Val::Event(a, x), Val::Event(b, y)) => a == b && x == y,
        (Val::By(a), Val::By(b)) => Arc::ptr_eq(a, b),
        (Val::Series(a), Val::Series(b)) => Arc::ptr_eq(a, b),
        (Val::Opaque(a), Val::Opaque(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

/// Longest list that is taken apart to hold it by column.
const TURNED: usize = 4096;

impl Wide {
    pub(crate) const UNIT: Wide = Wide::Same(Val::Unit);

    pub(crate) fn real(x: Column) -> Wide {
        Wide::Num(Arc::new(Nums { x, exact: 0, rational: None }))
    }

    /// Numbers of which some lanes are integers below 2^53.
    pub(crate) fn column(x: &Column, exact: u64) -> Wide {
        Wide::Num(Arc::new(Nums { x: *x, exact, rational: None }))
    }

    /// Exact integers, all smaller than 2^53.
    fn integers(x: Column) -> Wide {
        Wide::Num(Arc::new(Nums { x, exact: u64::MAX, rational: None }))
    }

    /// Joins the values of the live lanes.
    pub fn gather<'v>(live: u64, pick: &dyn Fn(usize) -> &'v Val) -> Wide {
        let Some(first) = each(live).next().map(pick) else { return Wide::UNIT };
        if each(live).skip(1).all(|lane| alike(first, pick(lane))) {
            return Wide::Same(first.clone());
        }
        let parts = |count: usize, of: fn(&'v Val) -> &'v [Val]| -> Vec<Wide> {
            (0..count).map(|part| Wide::gather(live, &|lane| &of(pick(lane))[part])).collect()
        };
        let every = |fits: &dyn Fn(&Val) -> bool| each(live).all(|lane| fits(pick(lane)));
        let apart = || Wide::Each(Arc::new(lanes(live, |lane| pick(lane).clone())));
        match first {
            Val::Num(_) if every(&|v| matches!(v, Val::Num(_))) => {
                let number = |lane| match pick(lane) {
                    Val::Num(value) => *value,
                    _ => Num::ZERO,
                };
                Wide::Num(Arc::new(Nums::new(live, number)))
            }
            Val::Bool(_) if every(&|v| matches!(v, Val::Bool(_))) => {
                Wide::Bool(mask(live, |lane| matches!(pick(lane), Val::Bool(true))))
            }
            Val::Date(_) if every(&|v| matches!(v, Val::Date(_))) => {
                let mut days = [0; LANES];
                for lane in each(live) {
                    if let Val::Date(day) = pick(lane) {
                        days[lane] = *day;
                    }
                }
                Wide::Date(Arc::new(days))
            }
            Val::Product(own)
                if every(&|v| matches!(v, Val::Product(p) if p.len() == own.len())) =>
            {
                Wide::product(parts(own.len(), |v| match v {
                    Val::Product(parts) => parts,
                    _ => &[],
                }))
            }
            Val::List(own)
                if own.len() <= TURNED
                    && every(&|v| matches!(v, Val::List(p) if p.len() == own.len())) =>
            {
                Wide::list(parts(own.len(), |v| match v {
                    Val::List(parts) => parts,
                    _ => &[],
                }))
            }
            Val::Variant(..) => {
                let mut left = live;
                let mut arms = Vec::new();
                while left != 0 {
                    let Val::Variant(tag, args) = pick(left.trailing_zeros() as usize) else {
                        return apart();
                    };
                    let count = args.as_ref().map_or(0, |a| a.len());
                    let own = mask(left, |lane| {
                        matches!(pick(lane), Val::Variant(t, a)
                            if t == tag && a.as_ref().map_or(0, |a| a.len()) == count)
                    });
                    let part = |part| {
                        Wide::gather(own, &|lane| match pick(lane) {
                            Val::Variant(_, Some(args)) => &args[part],
                            _ => &Val::Unit,
                        })
                    };
                    let args = args.as_ref().map(|args| (0..args.len()).map(part).collect());
                    arms.push(Arm { tag: *tag, lanes: own, args });
                    left &= !own;
                }
                Wide::Sum(arms.into())
            }
            Val::By(_) if every(&|v| matches!(v, Val::By(_))) => {
                let of = |lane| match pick(lane) {
                    Val::By(parts) => &**parts,
                    _ => unreachable!("every lane has a bound"),
                };
                let reached = mask(live, |lane| of(lane).1.is_some());
                Wide::By(Arc::new(Bounded {
                    bound: Wide::gather(live, &|lane| &of(lane).0),
                    reached,
                    value: Wide::gather(reached, &|lane| of(lane).1.as_ref().unwrap_or(&Val::Unit)),
                }))
            }
            _ => apart(),
        }
    }

    /// The value of one lane.
    pub fn lane(&self, lane: usize) -> Val {
        let all = |parts: &[Wide]| parts.iter().map(|p| p.lane(lane)).collect::<Arc<[Val]>>();
        match self {
            Wide::Same(value) => value.clone(),
            Wide::Num(all) => Val::Num(all.get(lane)),
            Wide::Date(days) => Val::Date(days[lane]),
            Wide::Bool(lanes) => Val::Bool(has(*lanes, lane)),
            Wide::Product(parts) => Val::Product(all(parts)),
            Wide::List(items) => Val::List(all(items)),
            Wide::Sum(arms) => match arms.iter().find(|arm| has(arm.lanes, lane)) {
                Some(arm) => Val::Variant(arm.tag, arm.args.as_deref().map(all)),
                None => Val::Unit,
            },
            Wide::By(by) => {
                let value = has(by.reached, lane).then(|| by.value.lane(lane));
                Val::By(Arc::new((by.bound.lane(lane), value)))
            }
            Wide::Each(all) => all[lane].clone(),
        }
    }

    pub(crate) fn is_same(&self) -> bool {
        matches!(self, Wide::Same(_))
    }

    /// Parts of one product, or a uniform one.
    pub(crate) fn product(parts: Vec<Wide>) -> Wide {
        match uniform(&parts) {
            Some(all) => Wide::Same(Val::Product(all)),
            None => Wide::Product(parts.into()),
        }
    }

    pub(crate) fn list(items: Vec<Wide>) -> Wide {
        match uniform(&items) {
            Some(all) => Wide::Same(Val::List(all)),
            None => Wide::List(items.into()),
        }
    }

    pub(crate) fn variant(tag: u32, args: Vec<Wide>) -> Wide {
        if args.is_empty() {
            return Wide::Same(Val::Variant(tag, None));
        }
        match uniform(&args) {
            Some(all) => Wide::Same(Val::Variant(tag, Some(all))),
            None => Wide::Sum(Arc::from([Arm { tag, lanes: u64::MAX, args: Some(args.into()) }])),
        }
    }

    /// How many parts a product has in every lane.
    fn width(&self) -> Option<usize> {
        match self {
            Wide::Product(parts) => Some(parts.len()),
            Wide::Same(Val::Product(parts)) => Some(parts.len()),
            _ => None,
        }
    }

    /// How long a list is in every lane.
    pub(crate) fn length(&self) -> Option<usize> {
        match self {
            Wide::List(items) => Some(items.len()),
            Wide::Same(Val::List(items)) => Some(items.len()),
            _ => None,
        }
    }

    /// A field or an item. Callers have checked that it exists.
    pub(crate) fn part(&self, part: usize) -> Wide {
        match self {
            Wide::Product(parts) | Wide::List(parts) => parts[part].clone(),
            Wide::Same(Val::Product(parts) | Val::List(parts)) => Wide::Same(parts[part].clone()),
            _ => Wide::UNIT,
        }
    }

    pub(crate) fn field(&self, part: usize, live: u64) -> Option<Wide> {
        match self {
            Wide::Each(all) => {
                let fits = |lane: usize| matches!(&all[lane], Val::Product(p) if part < p.len());
                each(live).all(fits).then(|| {
                    Wide::gather(live, &|lane| match &all[lane] {
                        Val::Product(parts) => &parts[part],
                        _ => &Val::Unit,
                    })
                })
            }
            _ => (part < self.width()?).then(|| self.part(part)),
        }
    }

    /// Every variant that some lane may hold.
    fn arms(&self) -> Option<Vec<Arm>> {
        match self {
            Wide::Sum(arms) => Some(arms.to_vec()),
            Wide::Same(Val::Variant(tag, args)) => {
                let args = args.as_ref().map(|a| a.iter().cloned().map(Wide::Same).collect());
                Some(vec![Arm { tag: *tag, lanes: u64::MAX, args }])
            }
            _ => None,
        }
    }

    pub(crate) fn bounded(&self) -> Option<Bounded> {
        match self {
            Wide::By(by) => Some((**by).clone()),
            Wide::Same(Val::By(parts)) => Some(Bounded {
                bound: Wide::Same(parts.0.clone()),
                reached: if parts.1.is_some() { u64::MAX } else { 0 },
                value: Wide::Same(parts.1.clone().unwrap_or(Val::Unit)),
            }),
            _ => None,
        }
    }

    /// The parts of a product or a sum whose live lanes agree on the variant.
    pub(crate) fn unpack(&self, live: u64) -> Option<Vec<Wide>> {
        let same = |parts: &[Val]| parts.iter().cloned().map(Wide::Same).collect();
        match self {
            Wide::Product(parts) => Some(parts.to_vec()),
            Wide::Same(Val::Product(parts) | Val::Variant(_, Some(parts))) => Some(same(parts)),
            Wide::Same(Val::By(parts)) => Some(same(parts.1.as_slice())),
            Wide::Same(_) => Some(Vec::new()),
            Wide::Sum(arms) => {
                let arm = arms.iter().find(|arm| arm.lanes & live == live)?;
                Some(arm.args.as_deref().map(<[Wide]>::to_vec).unwrap_or_default())
            }
            Wide::By(by) if by.reached & live == live => Some(vec![by.value.clone()]),
            Wide::By(by) if by.reached & live == 0 => Some(Vec::new()),
            _ => None,
        }
    }

    /// Lanes that hold a tag at a path.
    pub(crate) fn tagged(&self, path: &[u32], tag: u32, live: u64) -> Option<u64> {
        if let Some((part, rest)) = path.split_first() {
            let part = *part as usize;
            return match self {
                Wide::Product(parts) => parts.get(part)?.tagged(rest, tag, live),
                Wide::Sum(arms) => {
                    let mut found = 0;
                    for arm in arms.iter().filter(|arm| arm.lanes & live != 0) {
                        let own = arm.lanes & live;
                        found |= arm.args.as_ref()?.get(part)?.tagged(rest, tag, own)? & own;
                    }
                    Some(found)
                }
                Wide::By(by) => {
                    (part == 0 && by.reached & live == live).then_some(())?;
                    by.value.tagged(rest, tag, live)
                }
                Wide::Same(Val::Product(parts) | Val::Variant(_, Some(parts))) => {
                    Wide::Same(parts.get(part)?.clone()).tagged(rest, tag, live)
                }
                Wide::Same(Val::By(parts)) if part == 0 => {
                    Wide::Same(parts.1.clone()?).tagged(rest, tag, live)
                }
                _ => None,
            };
        }
        let all = |yes: bool| if yes { u64::MAX } else { 0 };
        Some(match self {
            Wide::Bool(lanes) if tag == 1 => *lanes,
            Wide::Bool(lanes) if tag == 0 => !*lanes,
            Wide::Sum(arms) => {
                arms.iter().filter(|arm| arm.tag == tag).fold(0, |all, arm| all | arm.lanes)
            }
            Wide::By(by) if tag == 0 => by.reached,
            Wide::By(by) if tag == 1 => !by.reached,
            Wide::Same(Val::Bool(value)) => all(u32::from(*value) == tag),
            Wide::Same(Val::Variant(own, _)) => all(*own == tag),
            Wide::Same(Val::By(parts)) => all(u32::from(parts.1.is_none()) == tag),
            _ => return None,
        })
    }

    pub(crate) fn truth(&self) -> Option<u64> {
        match self {
            Wide::Bool(lanes) => Some(*lanes),
            Wide::Same(Val::Bool(value)) => Some(if *value { u64::MAX } else { 0 }),
            _ => None,
        }
    }

    pub(crate) fn dates(&self) -> Option<Days<'_>> {
        match self {
            Wide::Date(days) => Some(Days::All(days)),
            Wide::Same(Val::Date(day)) => Some(Days::One(*day)),
            _ => None,
        }
    }

    fn numbers(&self) -> Option<Operand<'_>> {
        Some(match self {
            Wide::Num(all) => {
                Operand { x: Side::All(&all.x), exact: all.exact, odd: all.rational.is_some() }
            }
            Wide::Same(Val::Num(Num::Real(x))) => {
                Operand { x: Side::One(*x), exact: 0, odd: false }
            }
            Wide::Same(Val::Num(Num::Rat(value))) => {
                Operand { x: Side::One(value.to_f64()), exact: u64::MAX, odd: !whole(*value) }
            }
            _ => return None,
        })
    }

    fn number(&self, lane: usize) -> Option<Num> {
        match self {
            Wide::Num(all) => Some(all.get(lane)),
            Wide::Same(Val::Num(value)) => Some(*value),
            Wide::Each(all) => all[lane].number(),
            _ => None,
        }
    }

    /// Whether two values are surely the same in every lane.
    pub(crate) fn shares(&self, other: &Wide) -> bool {
        match (self, other) {
            (Wide::Same(a), Wide::Same(b)) => alike(a, b),
            (Wide::Num(a), Wide::Num(b)) => Arc::ptr_eq(a, b),
            (Wide::Date(a), Wide::Date(b)) => Arc::ptr_eq(a, b),
            (Wide::Product(a), Wide::Product(b)) | (Wide::List(a), Wide::List(b)) => {
                Arc::ptr_eq(a, b)
            }
            (Wide::Sum(a), Wide::Sum(b)) => Arc::ptr_eq(a, b),
            (Wide::By(a), Wide::By(b)) => Arc::ptr_eq(a, b),
            (Wide::Each(a), Wide::Each(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Takes the lanes of `chosen` from `new` and the others from `old`.
    pub(crate) fn blend(old: &Wide, new: &Wide, chosen: u64, live: u64) -> Wide {
        let chosen = chosen & live;
        if chosen == live {
            return new.clone();
        }
        if chosen == 0 {
            return old.clone();
        }
        if old.shares(new) {
            return old.clone();
        }
        let of = |lane: usize| if has(chosen, lane) { new } else { old };
        if let (Some(a), Some(b)) = (old.numbers(), new.numbers()) {
            if a.odd || b.odd {
                let number = |lane| of(lane).number(lane).unwrap_or(Num::ZERO);
                return Wide::Num(Arc::new(Nums::new(live, number)));
            }
            let x = select(a.x, b.x, chosen);
            let exact = a.exact & !chosen | b.exact & chosen;
            return Wide::Num(Arc::new(Nums { x, exact, rational: None }));
        }
        if let (Some(a), Some(b)) = (old.truth(), new.truth()) {
            return Wide::Bool(a & !chosen | b & chosen);
        }
        if let (Some(a), Some(b)) = (old.dates(), new.dates()) {
            let day = |lane| if has(chosen, lane) { b.at(lane) } else { a.at(lane) };
            return Wide::Date(Arc::new(std::array::from_fn(day)));
        }
        let parts = |count: usize| -> Vec<Wide> {
            (0..count).map(|p| Wide::blend(&old.part(p), &new.part(p), chosen, live)).collect()
        };
        if let (Some(a), Some(b)) = (old.width(), new.width())
            && a == b
        {
            return Wide::product(parts(a));
        }
        if let (Some(a), Some(b)) = (old.length(), new.length())
            && a == b
        {
            return Wide::list(parts(a));
        }
        if let (Some(a), Some(b)) = (old.arms(), new.arms()) {
            return Wide::Sum(merge(a, b, chosen, live).into());
        }
        if let (Some(a), Some(b)) = (old.bounded(), new.bounded()) {
            let reached = a.reached & !chosen & live | b.reached & chosen;
            return Wide::By(Arc::new(Bounded {
                bound: Wide::blend(&a.bound, &b.bound, chosen, live),
                reached,
                value: Wide::blend(&a.value, &b.value, chosen, reached),
            }));
        }
        let all: [Val; LANES] = lanes(live, |lane| of(lane).lane(lane));
        Wide::Each(Arc::new(all))
    }
}

fn merge(old: Vec<Arm>, new: Vec<Arm>, chosen: u64, live: u64) -> Vec<Arm> {
    let mut all: Vec<Arm> = Vec::with_capacity(old.len() + new.len());
    let old = old.into_iter().map(|arm| Arm { lanes: arm.lanes & live & !chosen, ..arm });
    let new = new.into_iter().map(|arm| Arm { lanes: arm.lanes & live & chosen, ..arm });
    for arm in old.chain(new).filter(|arm| arm.lanes != 0) {
        let count = |arm: &Arm| arm.args.as_ref().map_or(0, |a| a.len());
        let known = all.iter_mut().find(|k| k.tag == arm.tag && count(k) == count(&arm));
        let Some(known) = known else {
            all.push(arm);
            continue;
        };
        let lanes = known.lanes | arm.lanes;
        if let (Some(a), Some(b)) = (&known.args, &arm.args) {
            let parts = a.iter().zip(b.iter());
            known.args = Some(parts.map(|(a, b)| Wide::blend(a, b, arm.lanes, lanes)).collect());
        }
        known.lanes = lanes;
    }
    all
}

fn uniform(parts: &[Wide]) -> Option<Arc<[Val]>> {
    let all = parts.iter().all(Wide::is_same);
    all.then(|| {
        let value = |part: &Wide| match part {
            Wide::Same(value) => value.clone(),
            _ => Val::Unit,
        };
        parts.iter().map(value).collect()
    })
}

pub(crate) fn lanes(live: u64, mut value: impl FnMut(usize) -> Val) -> [Val; LANES] {
    std::array::from_fn(|lane| if has(live, lane) { value(lane) } else { Val::Unit })
}

fn mask(live: u64, holds: impl Fn(usize) -> bool) -> u64 {
    each(live).filter(|lane| holds(*lane)).fold(0, |all, lane| all | 1 << lane)
}

// ---- columns -------------------------------------------------------------

#[inline(always)]
fn zip(a: Side<'_>, b: Side<'_>, f: impl Fn(f64, f64) -> f64) -> Column {
    let mut out = [0.0; LANES];
    match (a, b) {
        (Side::All(a), Side::All(b)) => {
            out.iter_mut().zip(a.iter().zip(b)).for_each(|(o, (a, b))| *o = f(*a, *b));
        }
        (Side::All(a), Side::One(b)) => {
            out.iter_mut().zip(a).for_each(|(o, a)| *o = f(*a, b));
        }
        (Side::One(a), Side::All(b)) => {
            out.iter_mut().zip(b).for_each(|(o, b)| *o = f(a, *b));
        }
        (Side::One(a), Side::One(b)) => out.fill(f(a, b)),
    }
    out
}

/// A bit for each lane where `f` holds.
#[inline(always)]
fn test(a: Side<'_>, b: Side<'_>, f: impl Fn(f64, f64) -> bool) -> u64 {
    let mut out = [0u8; LANES];
    match (a, b) {
        (Side::All(a), Side::All(b)) => {
            out.iter_mut().zip(a.iter().zip(b)).for_each(|(o, (a, b))| *o = u8::from(f(*a, *b)));
        }
        (Side::All(a), Side::One(b)) => {
            out.iter_mut().zip(a).for_each(|(o, a)| *o = u8::from(f(*a, b)));
        }
        (Side::One(a), Side::All(b)) => {
            out.iter_mut().zip(b).for_each(|(o, b)| *o = u8::from(f(a, *b)));
        }
        (Side::One(a), Side::One(b)) => out.fill(u8::from(f(a, b))),
    }
    pack(&out)
}

/// Joins 64 bytes of zero or one into bits.
pub(crate) fn pack(bytes: &[u8; LANES]) -> u64 {
    let (words, _) = bytes.as_chunks::<8>();
    words.iter().enumerate().fold(0, |all, (at, word)| {
        // Byte k lands in bit 56 + k, and no two sums meet.
        let bits = u64::from_le_bytes(*word).wrapping_mul(0x0102_0408_1020_4080) >> 56;
        all | bits << (8 * at)
    })
}

fn select(old: Side<'_>, new: Side<'_>, chosen: u64) -> Column {
    let mut out = match old {
        Side::One(x) => [x; LANES],
        Side::All(all) => *all,
    };
    match new {
        Side::One(x) => each(chosen).for_each(|lane| out[lane] = x),
        Side::All(all) => each(chosen).for_each(|lane| out[lane] = all[lane]),
    }
    out
}

/// Whether every live lane is finite.
fn finite(x: &Column, live: u64) -> bool {
    const TOP: u64 = 0x7ff0_0000_0000_0000;
    let any = x.iter().fold(0, |any, x| any | u64::from(x.to_bits() & TOP == TOP));
    any == 0 || each(live).all(|lane| x[lane].is_finite())
}

/// An exact zero has no sign.
fn unsigned(mut x: Column, exact: u64, live: u64) -> Column {
    if exact & live == live {
        x.iter_mut().for_each(|x| *x += 0.0);
    } else {
        each(exact).for_each(|lane| x[lane] += 0.0);
    }
    x
}

fn checked(x: Column, live: u64) -> Go<Wide> {
    if finite(&x, live) { Ok(Wide::real(x)) } else { Err(Stop::Fault) }
}

/// The arithmetic of simulations over lanes, as [`arithmetic`] does it on one.
pub(crate) fn calculate(op: Binary, domain: Domain, a: &Wide, b: &Wide, live: u64) -> Go<Wide> {
    if let (Wide::Same(Val::Num(a)), Wide::Same(Val::Num(b))) = (a, b) {
        return Ok(Wide::Same(Val::Num(arithmetic(op, *a, *b, domain, Mode::Sampled)?)));
    }
    let apart = || -> Go<Wide> {
        let mut all = [Num::ZERO; LANES];
        for lane in each(live) {
            let (a, b) = (a.number(lane), b.number(lane));
            let (a, b) = (
                a.ok_or(Stop::Unfit("numbers of another shape"))?,
                b.ok_or(Stop::Unfit("numbers of another shape"))?,
            );
            all[lane] = arithmetic(op, a, b, domain, Mode::Sampled)?;
        }
        Ok(Wide::Num(Arc::new(Nums::new(live, |lane| all[lane]))))
    };
    let (Some(l), Some(r)) = (a.numbers(), b.numbers()) else { return apart() };
    let exact = match domain {
        Domain::Open | Domain::Real => 0,
        Domain::Rat => l.exact & r.exact & live,
        Domain::Int if l.exact & r.exact & live == live => live,
        Domain::Int => return apart(),
    };
    let whole = !l.odd
        && !r.odd
        && matches!(op, Binary::Add | Binary::Sub | Binary::Mul | Binary::Max | Binary::Min);
    if exact != 0 && !whole {
        return apart();
    }
    let x = match op {
        Binary::Add => zip(l.x, r.x, |a, b| a + b),
        Binary::Sub => zip(l.x, r.x, |a, b| a - b),
        Binary::Mul => zip(l.x, r.x, |a, b| a * b),
        Binary::Max => zip(l.x, r.x, |a, b| if a >= b { a } else { b }),
        Binary::Min => zip(l.x, r.x, |a, b| if a <= b { a } else { b }),
        Binary::Div => {
            if test(r.x, r.x, |b, _| b == 0.0) & live != 0 {
                return Err(Stop::Fault);
            }
            zip(l.x, r.x, |a, b| a / b)
        }
        _ => return apart(),
    };
    if exact == 0 {
        return checked(x, live);
    }
    if !finite(&x, live) {
        return Err(Stop::Fault);
    }
    let large = x.iter().fold(0, |any, x| any | u64::from(x.abs() >= WHOLE));
    if large != 0 && each(exact).any(|lane| x[lane].abs() >= WHOLE) {
        return apart();
    }
    Ok(Wide::Num(Arc::new(Nums { x: unsigned(x, exact, live), exact, rational: None })))
}

/// The comparisons of simulations over lanes, as [`compare`] does them on one.
pub(crate) fn contrast(op: Binary, domain: Domain, a: &Wide, b: &Wide, live: u64) -> Go<Wide> {
    if let (Wide::Same(Val::Num(a)), Wide::Same(Val::Num(b))) = (a, b) {
        return Ok(Wide::Same(Val::Bool(compare(op, *a, *b, domain, Mode::Sampled)?)));
    }
    let exact = |l: &Operand<'_>, r: &Operand<'_>| match domain {
        Domain::Open | Domain::Real => false,
        Domain::Rat => (l.odd || r.odd) && l.exact & r.exact & live != 0,
        Domain::Int => l.odd || r.odd || l.exact & r.exact & live != live,
    };
    match (a.numbers(), b.numbers()) {
        (Some(l), Some(r)) if !exact(&l, &r) => Ok(Wide::Bool(match op {
            Binary::Lt => test(l.x, r.x, |a, b| a < b),
            Binary::Le => test(l.x, r.x, |a, b| a <= b),
            Binary::Gt => test(l.x, r.x, |a, b| a > b),
            Binary::Ge => test(l.x, r.x, |a, b| a >= b),
            Binary::Eq => test(l.x, r.x, |a, b| a == b),
            Binary::Ne => test(l.x, r.x, |a, b| a != b),
            _ => return Err(Stop::Unfit("a comparison")),
        })),
        _ => {
            let mut holds = 0;
            for lane in each(live) {
                let (a, b) = (a.number(lane), b.number(lane));
                let (a, b) = (
                    a.ok_or(Stop::Unfit("numbers of another shape"))?,
                    b.ok_or(Stop::Unfit("numbers of another shape"))?,
                );
                holds |= u64::from(compare(op, a, b, domain, Mode::Sampled)?) << lane;
            }
            Ok(Wide::Bool(holds))
        }
    }
}

pub(crate) fn opposite(value: &Wide, domain: Domain, live: u64) -> Go<Wide> {
    if let Some(Operand { x, exact, odd }) = value.numbers() {
        let keeps = match domain {
            Domain::Open | Domain::Real => 0,
            Domain::Rat => exact & live,
            Domain::Int => live,
        };
        if keeps == 0 {
            return Ok(Wide::real(zip(x, x, |a, _| -a)));
        }
        if !odd && keeps & !exact == 0 {
            let x = unsigned(zip(x, x, |a, _| -a), keeps, live);
            return Ok(Wide::Num(Arc::new(Nums { x, exact: keeps, rational: None })));
        }
    }
    let mut all = [Num::ZERO; LANES];
    for lane in each(live) {
        all[lane] = negate(
            value.number(lane).ok_or(Stop::Unfit("numbers of another shape"))?,
            domain,
            Mode::Sampled,
        )?;
    }
    Ok(Wide::Num(Arc::new(Nums::new(live, |lane| all[lane]))))
}

/// Applies a function that takes and gives binary64 in the live lanes.
pub(crate) fn apply(value: &Wide, live: u64, f: impl Fn(Num) -> crate::Run<Num>) -> Go<Wide> {
    let x = value.numbers().ok_or(Stop::Unfit("numbers of another shape"))?.x;
    let mut out = [0.0; LANES];
    for lane in each(live) {
        let x = match x {
            Side::One(x) => x,
            Side::All(all) => all[lane],
        };
        out[lane] = f(Num::Real(x))?.to_f64();
    }
    Ok(Wide::real(out))
}

/// A function that maps integers to themselves or their size. `None` where
/// some lane has another exact number.
pub(crate) fn rounded(value: &Wide, f: impl Fn(f64) -> f64) -> Option<Wide> {
    let Operand { x, exact, odd } = value.numbers()?;
    // A finite number stays finite.
    (!odd).then(|| Wide::Num(Arc::new(Nums { x: zip(x, x, |a, _| f(a)), exact, rational: None })))
}

/// The integers that binary64 numbers are. `None` where some lane has none.
pub(crate) fn integral(value: &Wide, live: u64) -> Option<Wide> {
    let Operand { x, odd: false, .. } = value.numbers()? else { return None };
    let odd = test(x, x, |x, _| !(x.fract() == 0.0 && x.abs() < WHOLE));
    (odd & live == 0).then(|| Wide::integers(zip(x, x, |x, _| x + 0.0)))
}

/// Small integers by lane.
pub(crate) fn counts(count: impl Fn(usize) -> i64, live: u64) -> Wide {
    let mut x = [0.0; LANES];
    each(live).for_each(|lane| x[lane] = count(lane) as f64);
    Wide::integers(x)
}

/// An index or a number of days in each live lane.
pub(crate) fn whole_numbers(value: &Wide, live: u64) -> Option<[i64; LANES]> {
    let all = integral(value, live)?;
    let Wide::Num(all) = &all else { return None };
    Some(std::array::from_fn(|lane| if has(live, lane) { all.x[lane] as i64 } else { 0 }))
}

// ---- tables ----------------------------------------------------------------

/// A list that is the same in every lane, held by column. Lanes read tables and
/// windows of a history at places of their own.
pub(crate) enum Table {
    Num {
        x: Vec<f64>,
        /// Which are exact, where some are not.
        exact: Exact,
        /// What they are, if some are not small integers.
        rational: Option<Arc<[Rational]>>,
    },
    Product(Vec<Table>),
    Other(Arc<[Val]>),
}

pub(crate) enum Exact {
    All,
    None,
    Some(Vec<bool>),
}

impl Table {
    pub(crate) fn of(items: &Arc<[Val]>) -> Table {
        if let Some(all) = items.iter().map(Val::number).collect::<Option<Vec<Num>>>() {
            let x = all.iter().map(|number| number.to_f64()).collect();
            let exact: Vec<bool> = all.iter().map(|n| matches!(n, Num::Rat(_))).collect();
            let exact = match () {
                () if exact.iter().all(|e| *e) => Exact::All,
                () if !exact.contains(&true) => Exact::None,
                () => Exact::Some(exact),
            };
            let rational = all.iter().map(|n| match n {
                Num::Rat(value) => *value,
                Num::Real(_) => Rational::ZERO,
            });
            let rational: Vec<Rational> = rational.collect();
            let odd = !rational.iter().all(|value| whole(*value));
            return Table::Num { x, exact, rational: odd.then(|| rational.into()) };
        }
        if let Some(Val::Product(first)) = items.first() {
            let column = |part: usize| -> Option<Table> {
                let of = |item: &Val| match item {
                    Val::Product(parts) => parts.get(part).cloned(),
                    _ => None,
                };
                items.iter().map(of).collect::<Option<Vec<Val>>>().map(|all| Table::of(&all.into()))
            };
            let same = |item: &Val| matches!(item, Val::Product(p) if p.len() == first.len());
            if items.iter().all(same)
                && let Some(parts) = (0..first.len()).map(column).collect()
            {
                return Table::Product(parts);
            }
        }
        Table::Other(items.clone())
    }

    /// The item at each lane's own index, all of which are inside. A dead lane
    /// has index zero.
    pub(crate) fn pick(&self, index: &Arc<[u32; LANES]>, plus: usize, live: u64) -> Wide {
        if live == 0 {
            return Wide::UNIT;
        }
        match self {
            Table::Num { x: all, exact, rational } => {
                let mut x = [0.0; LANES];
                if live == u64::MAX {
                    x.iter_mut()
                        .zip(index.iter())
                        .for_each(|(x, at)| *x = all[*at as usize + plus]);
                } else {
                    each(live).for_each(|lane| x[lane] = all[index[lane] as usize + plus]);
                }
                let exact = match exact {
                    Exact::All => u64::MAX,
                    Exact::None => 0,
                    Exact::Some(all) => {
                        pack(&std::array::from_fn(|i| u8::from(all[index[i] as usize + plus])))
                    }
                };
                let rational = rational
                    .as_ref()
                    .map(|all| Rationals::Table(all.clone(), index.clone(), plus as u32));
                Wide::Num(Arc::new(Nums { x, exact, rational }))
            }
            Table::Product(parts) => {
                Wide::product(parts.iter().map(|part| part.pick(index, plus, live)).collect())
            }
            Table::Other(items) => Wide::gather(live, &|lane| &items[index[lane] as usize + plus]),
        }
    }
}

/// Checked indices as places in a table.
pub(crate) fn places(index: &[i64; LANES], live: u64) -> Arc<[u32; LANES]> {
    Arc::new(std::array::from_fn(|lane| if has(live, lane) { index[lane] as u32 } else { 0 }))
}

// ---- dates and bounds ------------------------------------------------------

#[derive(Clone, Copy)]
pub(crate) enum Days<'a> {
    One(i64),
    All(&'a [i64; LANES]),
}

impl Days<'_> {
    #[inline(always)]
    pub(crate) fn at(self, lane: usize) -> i64 {
        match self {
            Days::One(day) => day,
            Days::All(all) => all[lane],
        }
    }

    pub(crate) fn test(self, other: Days<'_>, f: impl Fn(i64, i64) -> bool) -> Wide {
        let all: [u8; LANES] = std::array::from_fn(|i| u8::from(f(self.at(i), other.at(i))));
        Wide::Bool(pack(&all))
    }

    pub(crate) fn zip(self, other: Days<'_>, f: impl Fn(i64, i64) -> i64) -> Wide {
        Wide::Date(Arc::new(std::array::from_fn(|i| f(self.at(i), other.at(i)))))
    }
}

/// An option cut at a bound. `None` where the scalar machine should decide.
pub(crate) fn bounded(bound: &Wide, option: &Wide, live: u64) -> Option<Wide> {
    let arms = option.arms()?;
    let some = arms.iter().find(|arm| arm.tag == 1).filter(|arm| arm.lanes & live != 0);
    let Some(some) = some else {
        let (bound, value) = (bound.clone(), Wide::UNIT);
        return Some(Wide::By(Arc::new(Bounded { bound, reached: 0, value })));
    };
    let value = some.args.as_ref()?.first()?;
    let own = some.lanes & live;
    let inside = match (value.dates(), bound.dates()) {
        (Some(value), Some(bound)) => value.test(bound, |a, b| a <= b).truth()?,
        _ => contrast(Binary::Le, Domain::Rat, value, bound, own).ok()?.truth()?,
    };
    let reached = inside & own;
    Some(Wide::By(Arc::new(Bounded { bound: bound.clone(), reached, value: value.clone() })))
}

/// Lanes where two values are equal, as `==` has it for one.
pub(crate) fn equal(a: &Wide, b: &Wide, live: u64) -> u64 {
    if live == 0 {
        return 0;
    }
    if let (Wide::Same(a), Wide::Same(b)) = (a, b) {
        return if a == b { live } else { 0 };
    }
    if a.numbers().is_some()
        && b.numbers().is_some()
        && let Ok(Wide::Bool(same)) = contrast(Binary::Eq, Domain::Rat, a, b, live)
    {
        return same & live;
    }
    if let (Some(a), Some(b)) = (a.truth(), b.truth()) {
        return !(a ^ b) & live;
    }
    if let (Some(a), Some(b)) = (a.dates(), b.dates()) {
        return a.test(b, |a, b| a == b).truth().unwrap_or(0) & live;
    }
    if let (Some(n), Some(m)) = (a.width(), b.width())
        && n == m
    {
        return (0..n).fold(live, |left, part| equal(&a.part(part), &b.part(part), left));
    }
    if let (Some(a), Some(b)) = (a.arms(), b.arms()) {
        let mut same = 0;
        for a in &a {
            for b in b.iter().filter(|b| b.tag == a.tag) {
                let both = a.lanes & b.lanes & live;
                same |= match (&a.args, &b.args) {
                    (None, None) => both,
                    (Some(a), Some(b)) if a.len() == b.len() => {
                        a.iter().zip(b.iter()).fold(both, |left, (a, b)| equal(a, b, left))
                    }
                    _ => 0,
                };
            }
        }
        return same;
    }
    mask(live, |lane| a.lane(lane) == b.lane(lane))
}

/// `Some` around a value in the lanes that have one.
pub(crate) fn option(value: Wide, some: u64, live: u64) -> Wide {
    if some & live == live {
        return Wide::variant(1, vec![value]);
    }
    let none = Arm { tag: 0, lanes: live & !some, args: None };
    if some & live == 0 {
        return Wide::Same(Val::NONE);
    }
    Wide::Sum(Arc::from([none, Arm { tag: 1, lanes: some & live, args: Some([value].into()) }]))
}

/// Whether every number is exact, or each lane has some binary64. `None` for a
/// mixture.
pub(crate) fn exactness(items: &[Wide], live: u64) -> Option<bool> {
    let mut exact = live;
    for item in items {
        exact &= item.numbers()?.exact;
    }
    match exact {
        0 => Some(false),
        all if all == live => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::same;

    /// Small and large integers, fractions, zeros of both signs and extremes.
    fn number(word: u64) -> Num {
        let small = (word >> 8) as i64 % 7 - 3;
        match word % 16 {
            0..=4 => Num::int(small),
            5 => Num::int((1 << 53) - 1 - small.abs()),
            6 => Num::int(i64::MAX - small.abs()),
            7 => Num::Rat(Rational::new(small.into(), 3).unwrap()),
            8 => Num::Real(-0.0),
            9 => Num::Real(0.0),
            10 => Num::Real(f64::MAX),
            11 => Num::Real(5e-324 * small as f64),
            12 => Num::Real(small as f64),
            13 => Num::Real(0.5 + small as f64),
            _ => Num::Real((word >> 12) as f64 * 1e-9),
        }
    }

    struct Words(u64);

    impl Words {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        /// Full, sparse and single masks, and none that is empty.
        fn live(&mut self) -> u64 {
            match self.next() % 4 {
                0 => u64::MAX,
                1 => 1 << (self.next() % 64),
                2 => self.next() & self.next() | 1 << 63,
                _ => self.next() | 1,
            }
        }

        /// One number for all lanes, or lanes that are all alike in kind.
        fn numbers(&mut self) -> [Val; LANES] {
            let (kind, first) = (self.next() % 4, self.next());
            if kind == 0 {
                return std::array::from_fn(|_| Val::Num(number(first)));
            }
            std::array::from_fn(|_| {
                let word = self.next();
                Val::Num(number(if kind == 1 { (word & !15) | (word & 2) } else { word }))
            })
        }
    }

    fn check(what: &str, live: u64, got: Go<Wide>, alone: impl Fn(usize) -> crate::Run<Val>) {
        let fault = each(live).any(|lane| alone(lane).is_err());
        match got {
            Ok(got) => {
                assert!(!fault, "{what}: a fault was lost");
                for lane in each(live) {
                    let (got, want) = (got.lane(lane), alone(lane).unwrap());
                    assert!(same(&got, &want), "{what}, lane {lane}: {got:?}, not {want:?}");
                }
            }
            Err(stop) => assert!(fault && stop == Stop::Fault, "{what}: {stop:?}"),
        }
    }

    #[test]
    fn arithmetic_by_lane_is_the_arithmetic_of_one() {
        use Binary::*;
        let mut words = Words(1);
        for _ in 0..4_000 {
            let (a, b, live) = (words.numbers(), words.numbers(), words.live());
            let wide = |all: &[Val; LANES]| Wide::gather(live, &|lane| &all[lane]);
            let (l, r) = (wide(&a), wide(&b));
            let of = |all: &[Val; LANES], lane: usize| all[lane].number().unwrap();
            for domain in [Domain::Open, Domain::Real, Domain::Rat, Domain::Int] {
                for op in [Add, Sub, Mul, Div, Max, Min, Pow] {
                    let what = format!("{op:?} {domain:?} {a:?} {b:?}");
                    check(&what, live, calculate(op, domain, &l, &r, live), |lane| {
                        arithmetic(op, of(&a, lane), of(&b, lane), domain, Mode::Sampled)
                            .map(Val::Num)
                    });
                }
                for op in [Lt, Le, Gt, Ge, Eq, Ne] {
                    let what = format!("{op:?} {domain:?} {a:?} {b:?}");
                    check(&what, live, contrast(op, domain, &l, &r, live), |lane| {
                        compare(op, of(&a, lane), of(&b, lane), domain, Mode::Sampled)
                            .map(Val::Bool)
                    });
                }
                let what = format!("negate {domain:?} {a:?}");
                check(&what, live, opposite(&l, domain, live), |lane| {
                    negate(of(&a, lane), domain, Mode::Sampled).map(Val::Num)
                });
            }
        }
    }

    /// Values of a few shapes, some with the same shape in every lane.
    fn value(words: &mut Words, depth: usize) -> Val {
        let word = words.next();
        let parts = |words: &mut Words, count: u64| -> Arc<[Val]> {
            (0..count).map(|_| value(words, depth - 1)).collect()
        };
        match word % if depth == 0 { 5 } else { 11 } {
            0 | 1 => Val::Num(number(word >> 8)),
            2 => Val::Bool(word >> 8 & 1 == 1),
            3 => Val::Date((word >> 8) as i64 % 1000),
            4 => Val::Str(if word >> 8 & 1 == 1 { "a" } else { "b" }.into()),
            5 | 6 => Val::Product(parts(words, 2)),
            7 => Val::List(parts(words, word >> 8 & 3)),
            8 => Val::Variant((word >> 8 & 1) as u32, None),
            9 => Val::Variant((word >> 8 & 1) as u32, Some(parts(words, 1))),
            _ => {
                let inner = (word >> 8 & 1 == 1).then(|| value(words, depth - 1));
                Val::By(Arc::new((value(words, 0), inner)))
            }
        }
    }

    #[test]
    fn lanes_keep_their_values() {
        let mut words = Words(2);
        for _ in 0..4_000 {
            let few = words.next() % 3 + 1;
            let pool: Vec<Val> = (0..few).map(|_| value(&mut words, 2)).collect();
            let mut all = || -> [Val; LANES] {
                std::array::from_fn(|_| pool[(words.next() % few) as usize].clone())
            };
            let (a, b) = (all(), all());
            let (live, chosen) = (words.live(), words.live());
            let wide = |all: &[Val; LANES], live| Wide::gather(live, &|lane| &all[lane]);
            let (l, r) = (wide(&a, live), wide(&b, live));
            let same_lanes = equal(&l, &r, live);
            for lane in each(live) {
                assert!(same(&l.lane(lane), &a[lane]), "{a:?}");
                assert_eq!(
                    has(same_lanes, lane),
                    a[lane] == b[lane],
                    "{:?} {:?}",
                    a[lane],
                    b[lane]
                );
            }
            // Each side only ever knew its own lanes.
            let (old, new) = (wide(&a, live & !chosen), wide(&b, live & chosen));
            let joined = Wide::blend(&old, &new, chosen, live);
            for lane in each(live) {
                let want = if has(chosen, lane) { &b[lane] } else { &a[lane] };
                assert!(same(&joined.lane(lane), want), "{joined:?} at {lane}, not {want:?}");
            }
        }
    }

    #[test]
    fn a_table_gives_each_lane_its_item() {
        let mut words = Words(3);
        for _ in 0..500 {
            let kind = words.next() % 4;
            let items: Arc<[Val]> = (0..9)
                .map(|_| match kind {
                    0 => Val::Num(Num::int(words.next() as i64 % 100)),
                    1 => Val::Num(Num::Rat(Rational::new(words.next() as i128 % 100, 7).unwrap())),
                    2 => Val::Product(Arc::from([0, 1].map(|_| Val::Num(number(words.next()))))),
                    _ => value(&mut words, 1),
                })
                .collect();
            let index: Arc<[u32; LANES]> =
                Arc::new(std::array::from_fn(|_| words.next() as u32 % 7));
            let live = words.live();
            let got = Table::of(&items).pick(&index, 2, live);
            for lane in each(live) {
                assert!(same(&got.lane(lane), &items[index[lane] as usize + 2]), "{items:?}");
            }
        }
    }
}
