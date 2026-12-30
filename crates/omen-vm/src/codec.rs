//! Exact binary form of values, for results kept between runs.
//!
//! A value splits into a *shape*, which holds everything discrete, and *leaves*
//! of 64 bits each. Rows of one kind share a shape, so their leaves line up as
//! columns. Unlike [`crate::laws::encode`], which names a law, this form keeps
//! every bit: signed zero, the horizon of a bounded result and whole posteriors.

use crate::num::Num;
use crate::value::{Dist, Val, Version};
use omen_mir::{Law, Timing};
use omen_types::Rational;
use std::sync::Arc;

/// Deepest nesting read back.
const DEEPEST: u32 = 64;

/// Bytes read back from storage, which may be damaged.
pub struct Reader<'b>(pub &'b [u8]);

impl<'b> Reader<'b> {
    pub fn take(&mut self, count: usize) -> Option<&'b [u8]> {
        let (head, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(head)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")))
    }

    pub fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().expect("eight bytes")))
    }

    pub fn i64(&mut self) -> Option<i64> {
        self.u64().map(|n| n as i64)
    }

    fn i128(&mut self) -> Option<i128> {
        self.take(16).map(|b| i128::from_le_bytes(b.try_into().expect("sixteen bytes")))
    }

    /// A length of things that take at least one byte each, so a damaged one
    /// never asks for more memory than there is input.
    pub fn count(&mut self) -> Option<usize> {
        let count = self.u32()? as usize;
        (count <= self.0.len()).then_some(count)
    }

    pub fn text(&mut self) -> Option<&'b str> {
        let count = self.count()?;
        std::str::from_utf8(self.take(count)?).ok()
    }

    pub fn flag(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn done(&self) -> bool {
        self.0.is_empty()
    }
}

pub fn put_u32(value: u32, out: &mut Vec<u8>) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub fn put_u64(value: u64, out: &mut Vec<u8>) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub fn put_count(value: usize, out: &mut Vec<u8>) {
    put_u32(u32::try_from(value).expect("a stored list is short"), out);
}

pub fn put_text(text: &str, out: &mut Vec<u8>) {
    put_count(text.len(), out);
    out.extend_from_slice(text.as_bytes());
}

pub fn law_code(law: Law) -> u8 {
    match law {
        Law::Bernoulli => 0,
        Law::Categorical => 1,
        Law::Beta => 2,
        Law::Uniform01 => 3,
        Law::UniformInt => 4,
        Law::Normal => 5,
        Law::Gamma => 6,
        Law::Poisson => 7,
        Law::Uniform => 8,
        Law::LogNormal90 => 9,
        Law::WindowStart => 10,
        Law::GaussianCopula => 11,
    }
}

pub fn law_of(code: u8) -> Option<Law> {
    const ALL: [Law; 12] = [
        Law::Bernoulli,
        Law::Categorical,
        Law::Beta,
        Law::Uniform01,
        Law::UniformInt,
        Law::Normal,
        Law::Gamma,
        Law::Poisson,
        Law::Uniform,
        Law::LogNormal90,
        Law::WindowStart,
        Law::GaussianCopula,
    ];
    ALL.get(code as usize).copied()
}

const UNIT: u8 = 0;
const BOOL: u8 = 1;
/// A fraction, or a whole number beyond 64 bits.
const RATIO: u8 = 2;
const REAL: u8 = 3;
const WHOLE: u8 = 4;
const DATE: u8 = 5;
const STR: u8 = 6;
const TAG: u8 = 7;
const VARIANT: u8 = 8;
const PRODUCT: u8 = 9;
const LIST: u8 = 10;
const NAMED: u8 = 11;
const PARTICLES: u8 = 12;
const EVENT: u8 = 13;
const PENDING: u8 = 14;
const REACHED: u8 = 15;
const SERIES: u8 = 16;

/// Splits a value. False for one that has no stored form.
pub fn flatten(value: &Val, shape: &mut Vec<u8>, leaves: &mut Vec<u64>) -> bool {
    let mut all = |tag: u8, items: &[Val], shape: &mut Vec<u8>| {
        shape.push(tag);
        put_count(items.len(), shape);
        items.iter().all(|item| flatten(item, shape, leaves))
    };
    match value {
        Val::Product(items) => return all(PRODUCT, items, shape),
        Val::List(items) => return all(LIST, items, shape),
        Val::Variant(tag, Some(args)) => {
            put_tagged(VARIANT, *tag, shape);
            return all(PRODUCT, args, shape);
        }
        Val::Variant(tag, None) => put_tagged(TAG, *tag, shape),
        Val::Unit => shape.push(UNIT),
        Val::Bool(value) => {
            shape.push(BOOL);
            leaves.push(u64::from(*value));
        }
        Val::Num(value) => number(*value, shape, leaves),
        Val::Date(day) => {
            shape.push(DATE);
            leaves.push(*day as u64);
        }
        Val::Str(text) => {
            shape.push(STR);
            put_text(text, shape);
        }
        Val::Law(law) => return dist(law, shape, leaves),
        Val::Event(timing, day) => {
            shape.extend([
                EVENT,
                match timing {
                    Timing::At => 0,
                    Timing::HiddenAt => 1,
                    Timing::Latent => 2,
                },
            ]);
            leaves.push(*day as u64);
        }
        Val::By(parts) => {
            shape.push(if parts.1.is_some() { REACHED } else { PENDING });
            return flatten(&parts.0, shape, leaves)
                && parts.1.as_ref().is_none_or(|value| flatten(value, shape, leaves));
        }
        Val::Series(versions) => {
            shape.push(SERIES);
            put_count(versions.len(), shape);
            for version in versions.iter() {
                put_text(&version.id, shape);
                shape.push(u8::from(version.value.is_some()));
                leaves
                    .extend([version.event, version.available, version.revision].map(|n| n as u64));
                if version.value.as_ref().is_some_and(|value| !flatten(value, shape, leaves)) {
                    return false;
                }
            }
        }
        Val::Strata(_) | Val::Table(_) | Val::Opaque(_) => return false,
    }
    true
}

fn put_tagged(kind: u8, tag: u32, shape: &mut Vec<u8>) {
    shape.push(kind);
    put_u32(tag, shape);
}

fn number(value: Num, shape: &mut Vec<u8>, leaves: &mut Vec<u64>) {
    match value {
        Num::Real(value) => {
            shape.push(REAL);
            leaves.push(value.to_bits());
        }
        Num::Rat(value) => match value.to_i64() {
            Some(whole) => {
                shape.push(WHOLE);
                leaves.push(whole as u64);
            }
            None => {
                shape.push(RATIO);
                shape.extend_from_slice(&value.numerator().to_le_bytes());
                shape.extend_from_slice(&value.denominator().to_le_bytes());
            }
        },
    }
}

pub fn dist(law: &Dist, shape: &mut Vec<u8>, leaves: &mut Vec<u64>) -> bool {
    match law {
        Dist::Named(law, args) => {
            shape.extend([NAMED, law_code(*law)]);
            put_count(args.len(), shape);
            args.iter().all(|arg| flatten(arg, shape, leaves))
        }
        Dist::Particles { values, weights, digest } => {
            shape.push(PARTICLES);
            put_count(values.len(), shape);
            shape.extend_from_slice(digest);
            leaves.extend(values.iter().chain(weights.iter()).map(|x| x.to_bits()));
            values.len() == weights.len()
        }
    }
}

/// Rebuilds what [`flatten`] split. `None` for anything it would not write.
pub fn unflatten(shape: &mut Reader<'_>, leaves: &mut impl Iterator<Item = u64>) -> Option<Val> {
    build(shape, leaves, DEEPEST)
}

fn real(bits: u64) -> Option<f64> {
    Some(f64::from_bits(bits)).filter(|x| x.is_finite())
}

fn build(
    shape: &mut Reader<'_>,
    leaves: &mut dyn Iterator<Item = u64>,
    deeper: u32,
) -> Option<Val> {
    let deeper = deeper.checked_sub(1)?;
    let all = |shape: &mut Reader<'_>, leaves: &mut dyn Iterator<Item = u64>| {
        let count = shape.count()?;
        (0..count).map(|_| build(shape, leaves, deeper)).collect::<Option<Vec<Val>>>()
    };
    Some(match shape.u8()? {
        UNIT => Val::Unit,
        BOOL => match leaves.next()? {
            0 => Val::Bool(false),
            1 => Val::Bool(true),
            _ => return None,
        },
        RATIO => {
            let (num, den) = (shape.i128()?, shape.i128()?);
            // Only reduced fractions are written.
            let value = Rational::new(num, den)
                .filter(|v| v.numerator() == num && v.denominator() == den)?;
            Val::Num(Num::Rat(value))
        }
        REAL => Val::Num(Num::Real(real(leaves.next()?)?)),
        WHOLE => Val::Num(Num::int(leaves.next()? as i64)),
        DATE => Val::Date(leaves.next()? as i64),
        STR => Val::Str(shape.text()?.into()),
        TAG => Val::Variant(shape.u32()?, None),
        VARIANT => {
            let tag = shape.u32()?;
            if shape.u8()? != PRODUCT {
                return None;
            }
            Val::Variant(tag, Some(all(shape, leaves)?.into()))
        }
        PRODUCT => Val::Product(all(shape, leaves)?.into()),
        LIST => Val::List(all(shape, leaves)?.into()),
        NAMED => {
            let law = law_of(shape.u8()?)?;
            Val::Law(Arc::new(Dist::Named(law, all(shape, leaves)?)))
        }
        PARTICLES => {
            let count = shape.u32()? as usize;
            let digest = shape.take(32)?.try_into().ok()?;
            let mut column =
                || (0..count).map(|_| real(leaves.next()?)).collect::<Option<Vec<f64>>>();
            let (values, weights) = (column()?.into(), column()?.into());
            Val::Law(Arc::new(Dist::Particles { values, weights, digest }))
        }
        EVENT => {
            let timing = match shape.u8()? {
                0 => Timing::At,
                1 => Timing::HiddenAt,
                2 => Timing::Latent,
                _ => return None,
            };
            Val::Event(timing, leaves.next()? as i64)
        }
        PENDING => Val::By(Arc::new((build(shape, leaves, deeper)?, None))),
        REACHED => {
            let bound = build(shape, leaves, deeper)?;
            Val::By(Arc::new((bound, Some(build(shape, leaves, deeper)?))))
        }
        SERIES => {
            let count = shape.count()?;
            let mut versions = Vec::with_capacity(count);
            for _ in 0..count {
                let id = shape.text()?.into();
                let present = shape.flag()?;
                let mut day = || leaves.next().map(|n| n as i64);
                let (event, available, revision) = (day()?, day()?, day()?);
                let value = if present { Some(build(shape, leaves, deeper)?) } else { None };
                versions.push(Version { id, event, available, revision, value });
            }
            Val::Series(versions.into())
        }
        _ => return None,
    })
}

/// One value by itself. False when it has no stored form.
pub fn put(value: &Val, out: &mut Vec<u8>) -> bool {
    let (mut shape, mut leaves) = (Vec::new(), Vec::new());
    if !flatten(value, &mut shape, &mut leaves) {
        return false;
    }
    put_count(shape.len(), out);
    out.extend_from_slice(&shape);
    put_count(leaves.len(), out);
    leaves.iter().for_each(|leaf| put_u64(*leaf, out));
    true
}

/// Reads what [`put`] wrote.
pub fn get(from: &mut Reader<'_>) -> Option<Val> {
    let count = from.count()?;
    let mut shape = Reader(from.take(count)?);
    let count = from.count()?;
    let (words, _) = from.take(count.checked_mul(8)?)?.as_chunks::<8>();
    let mut leaves = words.iter().map(|b| u64::from_le_bytes(*b));
    let value = unflatten(&mut shape, &mut leaves)?;
    (shape.done() && leaves.next().is_none()).then_some(value)
}

/// Equality of every stored bit. `==` calls 2 and 2.0 equal, and any two
/// results that are pending.
pub fn same(a: &Val, b: &Val) -> bool {
    let all = |a: &Arc<[Val]>, b: &Arc<[Val]>| {
        Arc::ptr_eq(a, b) || a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| same(a, b))
    };
    match (a, b) {
        (Val::Unit, Val::Unit) => true,
        (Val::Bool(a), Val::Bool(b)) => a == b,
        (Val::Num(Num::Rat(a)), Val::Num(Num::Rat(b))) => a == b,
        (Val::Num(Num::Real(a)), Val::Num(Num::Real(b))) => a.to_bits() == b.to_bits(),
        (Val::Date(a), Val::Date(b)) => a == b,
        (Val::Str(a), Val::Str(b)) => a == b,
        (Val::Variant(a, None), Val::Variant(b, None)) => a == b,
        (Val::Variant(a, Some(x)), Val::Variant(b, Some(y))) => a == b && all(x, y),
        (Val::Product(a), Val::Product(b)) | (Val::List(a), Val::List(b)) => all(a, b),
        _ => {
            let (mut x, mut y) = (Vec::new(), Vec::new());
            put(a, &mut x) && put(b, &mut y) && x == y
        }
    }
}

/// Rough bytes a value keeps alive.
pub fn size(value: &Val) -> usize {
    let all = |items: &[Val]| 16 + items.iter().map(size).sum::<usize>();
    size_of::<Val>()
        + match value {
            Val::Product(items) | Val::List(items) | Val::Variant(_, Some(items)) => all(items),
            Val::By(parts) => 48 + size(&parts.0) + parts.1.as_ref().map_or(0, size),
            Val::Str(text) => text.len(),
            Val::Law(_) | Val::Series(_) => 256,
            _ => 0,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> Vec<Val> {
        let real = |x| Val::Num(Num::Real(x));
        let ratio = |n, d| Val::Num(Num::Rat(Rational::new(n, d).unwrap()));
        let version =
            |value| Version { id: "a".into(), event: 1, available: -2, revision: 3, value };
        vec![
            Val::Unit,
            Val::Bool(true),
            real(-0.0),
            real(0.0),
            real(f64::from_bits(1)),
            ratio(2, 1),
            real(2.0),
            ratio(-7, 3),
            ratio(i128::MAX, 1),
            Val::Date(-5),
            Val::Str("é".into()),
            Val::NONE,
            Val::some(ratio(1, 2)),
            Val::Product(Arc::from([Val::Unit, real(1.5)])),
            Val::List(Arc::from([])),
            Val::List(Arc::from([Val::Date(1), Val::Date(2)])),
            Val::Law(Arc::new(Dist::Named(Law::Normal, vec![ratio(0, 1), real(1.0)]))),
            Val::Law(Arc::new(Dist::Particles {
                values: Arc::from([1.0, -0.0]),
                weights: Arc::from([0.25, 0.75]),
                digest: [7; 32],
            })),
            Val::Event(Timing::HiddenAt, 9),
            Val::By(Arc::new((Val::Date(3), None))),
            Val::By(Arc::new((Val::Date(4), None))),
            Val::By(Arc::new((Val::Date(4), Some(Val::Date(2))))),
            Val::Series(Arc::from([version(Some(real(1.0))), version(None)])),
        ]
    }

    #[test]
    fn every_bit_survives_and_no_two_values_share_bytes() {
        let mut seen = std::collections::BTreeSet::new();
        for value in samples() {
            let mut bytes = Vec::new();
            assert!(put(&value, &mut bytes), "{value}");
            let mut reader = Reader(&bytes);
            let back = get(&mut reader).unwrap();
            assert!(reader.done() && same(&value, &back), "{value} became {back}");
            assert!(seen.insert(bytes), "{value} shares its bytes");
        }
        let all = samples();
        for (i, a) in all.iter().enumerate() {
            for (j, b) in all.iter().enumerate() {
                assert_eq!(same(a, b), i == j, "{a} and {b}");
            }
        }
        assert!(!put(&Val::Opaque(Arc::new(())), &mut Vec::new()));
    }

    #[test]
    fn damaged_bytes_are_refused() {
        for value in samples() {
            let mut bytes = Vec::new();
            put(&value, &mut bytes);
            for end in 0..bytes.len() {
                assert!(get(&mut Reader(&bytes[..end])).is_none(), "{value} cut at {end}");
            }
            // Any flipped bit reads as another value or as nothing.
            for at in 0..bytes.len() * 8 {
                let mut bad = bytes.clone();
                bad[at / 8] ^= 1 << (at % 8);
                let read = get(&mut Reader(&bad));
                assert!(read.is_none_or(|v| !same(&v, &value)), "{value} at bit {at}");
            }
        }
    }

    /// The first version of the format, by hand.
    #[test]
    fn golden_bytes() {
        let value = Val::By(Arc::new((Val::Date(2), Some(Val::Num(Num::Real(1.0))))));
        let mut bytes = Vec::new();
        put(&value, &mut bytes);
        let mut expected = vec![3, 0, 0, 0, REACHED, DATE, REAL, 2, 0, 0, 0];
        expected.extend([2, 0, 0, 0, 0, 0, 0, 0]);
        expected.extend([0, 0, 0, 0, 0, 0, 0xf0, 0x3f]);
        assert_eq!(bytes, expected);
    }
}
