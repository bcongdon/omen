//! The library functions of the prelude: math, calendar and lists.
//!
//! Everything here depends on its operands and the arithmetic mode only.
//! Transcendental results come from [`math`], never from the platform's libm.

use crate::fault::{Fault, Run};
use crate::laws;
use crate::math;
use crate::num::{Mode, Num, arithmetic, inexact, outside};
use crate::value::Val;
use omen_diag::{Code, Phase};
use omen_mir::{Binary, Domain, Law, Pure};
use omen_types::{civil_from_days, days_from_civil};

/// Longest list a calendar range or a join may make.
const LONGEST: i64 = 1 << 20;

pub(crate) fn apply(op: Pure, args: &[Val], mode: Mode) -> Run<Val> {
    use Pure::*;
    let number = |v: &Val| v.number().ok_or_else(|| broken("something that is no number"));
    let date = |v: &Val| match v {
        Val::Date(day) => Ok(*day),
        _ => Err(broken("something that is no date")),
    };
    let list = |v: &Val| match v {
        Val::List(items) => Ok(items.clone()),
        _ => Err(broken("something that is no list")),
    };
    Ok(match (op, args) {
        (Exp | Ln | Sqrt | NormalCdf | NormalIcdf, [x]) => {
            Val::Num(transcendental(op, number(x)?, mode)?)
        }
        (Abs | Floor | Ceil | Round, [x]) => Val::Num(whole(op, number(x)?)?),
        (ToInt, [x]) => Val::Num(to_int(number(x)?)?),
        (Sum, [items]) => Val::Num(sum(&list(items)?, mode)?),
        (Len, [items]) => Val::Num(Num::int(list(items)?.len() as i64)),
        (Year | Month | Day, [day]) => {
            let (year, month, of_month) = civil_from_days(date(day)?);
            Val::Num(Num::int(match op {
                Year => year,
                Month => month,
                _ => of_month,
            }))
        }
        // 1970-01-01 was a Thursday, and Monday is zero.
        (Weekday, [day]) => Val::Variant((date(day)? + 3).rem_euclid(7) as u32, None),
        (Months, [from, to]) => months(date(from)?, date(to)?)?,
        (Concat, [a, b]) => {
            let (a, b) = (list(a)?, list(b)?);
            bounded((a.len() + b.len()) as i64, "A list is too long.")?;
            Val::List(a.iter().chain(b.iter()).cloned().collect())
        }
        (Get, [items, index]) => {
            let index = number(index)?.to_i64().and_then(|i| usize::try_from(i).ok());
            let items = list(items)?;
            index.and_then(|i| items.get(i)).map_or(Val::NONE, |v| Val::some(v.clone()))
        }
        (At, [items, index]) => {
            let (items, index) = (list(items)?, number(index)?);
            let at = index.to_i64().and_then(|i| usize::try_from(i).ok());
            at.and_then(|i| items.get(i)).cloned().ok_or_else(|| {
                Fault::numeric("An index is outside its list.")
                    .context("index", &args[1])
                    .context("length", items.len())
            })?
        }
        (Window, [items, start, count]) => {
            let (items, from, count) = (list(items)?, number(start)?, number(count)?);
            let size = |n: Num| n.to_i64().and_then(|n| usize::try_from(n).ok());
            let end = |from: usize| Some(from..from.checked_add(size(count)?)?);
            let taken = size(from).and_then(end).and_then(|range| items.get(range));
            Val::List(taken.map(Into::into).ok_or_else(|| {
                Fault::numeric("A window reaches outside its list.")
                    .context("start", start)
                    .context("count", &args[2])
                    .context("length", items.len())
            })?)
        }
        (Blocks, [count, size]) => {
            let (Some(count), Some(size)) = (number(count)?.to_i64(), number(size)?.to_i64())
            else {
                return Err(Fault::internal("a block is not counted in integers"));
            };
            if size < 1 || size > count {
                let message = "A resample is made of blocks that are no longer than itself.";
                return Err(Fault::numeric(message).context("block", size).context("count", count));
            }
            bounded(count, "A list is too long.")?;
            Val::List((0..(count - 1) / size + 1).map(|n| Val::Num(Num::int(n))).collect())
        }
        (Joined, [lists, count]) => {
            let count = number(count)?.to_i64().and_then(|n| usize::try_from(n).ok());
            let mut all = Vec::with_capacity(count.unwrap_or(0).min(1 << 16));
            for part in list(lists)?.iter() {
                all.extend(list(part)?.iter().cloned());
            }
            let Some(count) = count.filter(|n| *n <= all.len()) else {
                return Err(Fault::internal("blocks that do not cover their list"));
            };
            all.truncate(count);
            Val::List(all.into())
        }
        (UniformIndex, [items]) => {
            let last = list(items)?.len() as i64 - 1;
            if last < 0 {
                return Err(Fault::numeric("An empty list has no position to draw."));
            }
            let ends = [0, last].map(|i| Val::Num(Num::int(i)));
            laws::law(Law::UniformInt, ends.into())?
        }
        (WeightedIndex, [items, weights]) => {
            let positions = (0..list(items)?.len() as i64).map(|i| Val::Num(Num::int(i)));
            laws::law(Law::Categorical, vec![Val::List(positions.collect()), weights.clone()])?
        }
        _ => return Err(broken("a function with other operands")),
    })
}

fn broken(what: &str) -> Box<Fault> {
    Fault::internal(format!("A function received {what}."))
}

fn bounded(length: i64, message: &str) -> Run<()> {
    if length <= LONGEST {
        return Ok(());
    }
    Err(Fault::new(Code::EBudget, Phase::Vm, message)
        .context("limit", LONGEST)
        .context("usage", length))
}

pub(crate) fn transcendental(op: Pure, x: Num, mode: Mode) -> Run<Num> {
    if mode == Mode::Exact {
        return Err(inexact());
    }
    let x = x.to_f64();
    Num::real(match op {
        Pure::Exp => math::exp(x),
        Pure::Ln if x > 0.0 => math::ln(x),
        Pure::Ln => return Err(outside("ln", "zero or a negative number")),
        // IEEE requires the square root to be correctly rounded.
        Pure::Sqrt if x >= 0.0 => x.sqrt(),
        Pure::Sqrt => return Err(outside("sqrt", "a negative number")),
        Pure::NormalCdf => math::normal_cdf(x),
        _ if x > 0.0 && x < 1.0 => math::normal_quantile(x),
        _ => return Err(outside("normal_icdf", "a probability outside (0, 1)")),
    })
}

/// `abs`, `floor`, `ceil` and `round`. Exact values stay exact.
fn whole(op: Pure, x: Num) -> Run<Num> {
    match x {
        Num::Rat(x) => Ok(Num::Rat(match op {
            Pure::Abs => x.abs(),
            Pure::Floor => x.floor(),
            Pure::Ceil => x.ceil(),
            _ => x.round(),
        })),
        Num::Real(x) => Num::real(match op {
            Pure::Abs => x.abs(),
            Pure::Floor => x.floor(),
            Pure::Ceil => x.ceil(),
            _ => nearest(x),
        }),
    }
}

/// Nearest integer, ties away from zero.
pub(crate) fn nearest(x: f64) -> f64 {
    let low = x.trunc();
    // The difference is exact.
    if (x - low).abs() >= 0.5 { low + 1.0f64.copysign(x) } else { low }
}

/// An `Int` is held exactly, whatever it was computed from.
fn to_int(x: Num) -> Run<Num> {
    let range = || Fault::numeric("An integer left the signed 64-bit range.");
    x.to_i64().map(Num::int).ok_or_else(range)
}

/// Adds in list order. Exact while every item is, and empty is zero.
fn sum(items: &[Val], mode: Mode) -> Run<Num> {
    let exact = items.iter().all(|v| matches!(v.number(), Some(Num::Rat(_))));
    let domain = if exact { Domain::Rat } else { Domain::Open };
    let mut total = Num::ZERO;
    for item in items {
        let item = item.number().ok_or_else(|| broken("a list of other things"))?;
        total = arithmetic(Binary::Add, total, item, domain, mode)?;
    }
    Ok(total)
}

/// First days of the months from `from` to `to` inclusive.
fn months(from: i64, to: i64) -> Run<Val> {
    bounded(to.saturating_sub(from), "A calendar range is too long.")?;
    let (mut year, mut month, day) = civil_from_days(from);
    let mut firsts = Vec::new();
    let mut skip = day != 1;
    loop {
        if !skip {
            let first = days_from_civil(year, month, 1);
            if first > to {
                break;
            }
            firsts.push(Val::Date(first));
        }
        skip = false;
        (year, month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    }
    Ok(Val::List(firsts.into()))
}
