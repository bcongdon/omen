//! Compile-time values and numeric intervals.

use crate::rational::Rational;
use omen_hir::Builtin;
use omen_hir::hir::SymbolId;

/// A closed first-order value or law in canonical form. Equality is structural.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Const {
    Unit,
    Bool(bool),
    /// Integers, numbers and quantities. The type carries the unit.
    Num(Rational),
    /// Days since 1970-01-01.
    Date(i64),
    Str(String),
    Variant(SymbolId, Vec<Const>),
    BuiltinVariant(Builtin, Vec<Const>),
    Record(SymbolId, Vec<Const>),
    Tuple(Vec<Const>),
    List(Vec<Const>),
    /// A distribution constructor applied to closed arguments.
    Law(Builtin, Vec<Const>),
}

impl Const {
    pub fn number(&self) -> Option<Rational> {
        match self {
            Const::Num(value) => Some(*value),
            _ => None,
        }
    }

    pub fn is_zero(&self) -> bool {
        self.number() == Some(Rational::ZERO)
    }
}

/// One end of an interval. `closed` includes the value itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bound {
    pub value: Rational,
    pub closed: bool,
}

/// What is known about a number. A missing bound means unlimited.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interval {
    pub lo: Option<Bound>,
    pub hi: Option<Bound>,
}

fn tighter(a: Option<Bound>, b: Option<Bound>, low: bool) -> Option<Bound> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if a.value == b.value {
            Bound { value: a.value, closed: a.closed && b.closed }
        } else if (a.value > b.value) == low {
            a
        } else {
            b
        }),
        (a, b) => a.or(b),
    }
}

fn combine(
    a: Option<Bound>,
    b: Option<Bound>,
    op: impl Fn(Rational, Rational) -> Option<Rational>,
) -> Option<Bound> {
    let (a, b) = (a?, b?);
    Some(Bound { value: op(a.value, b.value)?, closed: a.closed && b.closed })
}

// Named like the arithmetic of `Rational`, which bounds follow.
#[allow(clippy::should_implement_trait)]
impl Interval {
    pub fn exactly(value: Rational) -> Self {
        Self::closed(value, value)
    }

    pub fn closed(lo: Rational, hi: Rational) -> Self {
        let bound = |value| Some(Bound { value, closed: true });
        Interval { lo: bound(lo), hi: bound(hi) }
    }

    pub fn unit() -> Self {
        Self::closed(Rational::ZERO, Rational::ONE)
    }

    pub fn meet(self, other: Self) -> Self {
        Interval { lo: tighter(self.lo, other.lo, true), hi: tighter(self.hi, other.hi, false) }
    }

    /// Smallest interval containing both.
    pub fn hull(self, other: Self) -> Self {
        let wider = |a: Option<Bound>, b: Option<Bound>, low: bool| {
            let (a, b) = (a?, b?);
            Some(if a.value == b.value {
                Bound { value: a.value, closed: a.closed || b.closed }
            } else if (a.value < b.value) == low {
                a
            } else {
                b
            })
        };
        Interval { lo: wider(self.lo, other.lo, true), hi: wider(self.hi, other.hi, false) }
    }

    pub fn neg(self) -> Self {
        let flip = |b: Option<Bound>| b.map(|b| Bound { value: b.value.neg(), ..b });
        Interval { lo: flip(self.hi), hi: flip(self.lo) }
    }

    pub fn add(self, other: Self) -> Self {
        Interval {
            lo: combine(self.lo, other.lo, Rational::add),
            hi: combine(self.hi, other.hi, Rational::add),
        }
    }

    pub fn max(self, other: Self) -> Self {
        let hi = match (self.hi, other.hi) {
            (Some(a), Some(b)) => Some(if a.value >= b.value { a } else { b }),
            _ => None,
        };
        Interval { lo: tighter(self.lo, other.lo, true), hi }
    }

    pub fn min(self, other: Self) -> Self {
        self.neg().max(other.neg()).neg()
    }

    /// Bounds of `f(x)` for a monotone nondecreasing `f` that keeps ends.
    pub fn step(self, f: fn(Rational) -> Rational) -> Self {
        let end = |b: Option<Bound>| b.map(|b| Bound { value: f(b.value), closed: true });
        Interval { lo: end(self.lo), hi: end(self.hi) }
    }

    pub fn abs(self) -> Self {
        let zero = Rational::ZERO;
        if self.lo.is_some_and(|b| b.value >= zero) {
            return self;
        }
        if self.hi.is_some_and(|b| b.value <= zero) {
            return self.neg();
        }
        let hi = match (self.neg().hi, self.hi) {
            (Some(a), Some(b)) => Some(if a.value >= b.value { a } else { b }),
            _ => None,
        };
        Interval { lo: Some(Bound { value: zero, closed: true }), hi }
    }

    pub fn mul(self, other: Self) -> Self {
        let ends = |i: Self| Some([i.lo?, i.hi?]);
        if let (Some(a), Some(b)) = (ends(self), ends(other)) {
            let mut products = Vec::new();
            for x in a {
                for y in b {
                    let Some(value) = x.value.mul(y.value) else { return Self::default() };
                    // A closed zero reaches zero whatever the other end does.
                    let zero = |b: Bound| b.closed && b.value == Rational::ZERO;
                    let closed = x.closed && y.closed || zero(x) || zero(y);
                    products.push(Interval {
                        lo: Some(Bound { value, closed }),
                        hi: Some(Bound { value, closed }),
                    });
                }
            }
            return products.into_iter().reduce(Self::hull).unwrap_or_default();
        }
        // Half-lines: only signs matter for the predicates in use.
        let sign = |i: Self| i.lo.filter(|b| b.value >= Rational::ZERO);
        match (sign(self), sign(other)) {
            (Some(a), Some(b)) => {
                Interval { lo: combine(Some(a), Some(b), Rational::mul), hi: None }
            }
            _ => Self::default(),
        }
    }

    pub fn div(self, other: Self) -> Self {
        let Some(lo) = other.lo.filter(|b| b.value > Rational::ZERO) else {
            let positive = other.lo.is_some_and(|b| b.value == Rational::ZERO && !b.closed);
            let nonnegative = self.lo.is_some_and(|b| b.value >= Rational::ZERO);
            let zero = Bound { value: Rational::ZERO, closed: true };
            return if positive && nonnegative {
                Interval { lo: Some(zero), hi: None }
            } else {
                Self::default()
            };
        };
        let invert = |b: Bound| Rational::ONE.div(b.value).map(|value| Bound { value, ..b });
        let zero = Bound { value: Rational::ZERO, closed: false };
        self.mul(Interval { lo: other.hi.and_then(invert).or(Some(zero)), hi: invert(lo) })
    }

    /// Everything strictly between two numbers.
    pub fn open(lo: Rational, hi: Rational) -> Self {
        let bound = |value| Some(Bound { value, closed: false });
        Interval { lo: bound(lo), hi: bound(hi) }
    }

    pub fn contains(self, value: Rational) -> bool {
        let above = self.lo.is_none_or(|lo| value > lo.value || lo.closed && value == lo.value);
        above && self.hi.is_none_or(|hi| value < hi.value || hi.closed && value == hi.value)
    }

    /// `Some(true)` when every value satisfies `value < limit` (or `<=`),
    /// `Some(false)` when none does.
    pub fn below(self, other: Self, or_equal: bool) -> Option<bool> {
        if let (Some(hi), Some(lo)) = (self.hi, other.lo) {
            let touching = or_equal || !hi.closed || !lo.closed;
            if hi.value < lo.value || hi.value == lo.value && touching {
                return Some(true);
            }
        }
        if let (Some(lo), Some(hi)) = (self.lo, other.hi) {
            let touching = !or_equal || !lo.closed || !hi.closed;
            if lo.value > hi.value || lo.value == hi.value && touching {
                return Some(false);
            }
        }
        None
    }

    pub fn show(&self) -> String {
        let end = |b: Option<Bound>, infinite: &str| {
            b.map_or(infinite.to_string(), |b| b.value.to_string())
        };
        let open = if self.lo.is_some_and(|b| b.closed) { '[' } else { '(' };
        let close = if self.hi.is_some_and(|b| b.closed) { ']' } else { ')' };
        format!("{open}{}, {}{close}", end(self.lo, "-inf"), end(self.hi, "inf"))
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian `YYYY-MM-DD`.
pub fn parse_date(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let digits = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = &bytes[range];
        part.iter()
            .all(u8::is_ascii_digit)
            .then(|| part.iter().fold(0, |total, digit| total * 10 + i64::from(digit - b'0')))
    };
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let days = days_from_civil(year, month, day);
    (civil_from_days(days) == (year, month, day)).then_some(days)
}

pub fn show_date(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Howard Hinnant's day-count algorithm, with March as the first month.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Year, month and day of a day count.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip() {
        assert_eq!(parse_date("1970-01-01"), Some(0));
        assert_eq!(parse_date("2030-01-01"), Some(21_915));
        assert_eq!(parse_date("2028-02-29").map(show_date).as_deref(), Some("2028-02-29"));
        for bad in ["2030-02-29", "2030-13-01", "2030-00-10", "30-01-01", "2030/01/01", ""] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        for days in (-800_000..800_000).step_by(997).filter(|d| *d > -719_000) {
            assert_eq!(parse_date(&show_date(days)), Some(days));
        }
    }

    #[test]
    fn intervals_bound_arithmetic() {
        let r = |n, d| Rational::new(n, d).unwrap();
        let unit = Interval::unit();
        let one = Interval::exactly(Rational::ONE);
        assert_eq!(one.add(unit.neg()), unit);
        assert_eq!(unit.mul(unit), unit);
        assert_eq!(unit.mul(Interval::exactly(r(-2, 1))).show(), "[-2, 0]");
        assert_eq!(one.div(Interval::closed(r(2, 1), r(4, 1))).show(), "[0.25, 0.5]");
        assert_eq!(unit.below(one, true), Some(true));
        assert_eq!(unit.below(one, false), None);
        assert_eq!(one.below(Interval::exactly(Rational::ZERO), true), Some(false));
        assert_eq!(unit.div(unit), Interval::default());
    }
}
