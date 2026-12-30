//! Exact rationals over checked 128-bit integers.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;

/// Always reduced, with a positive denominator. Operations return `None` on
/// overflow, which callers report or treat as an unknown value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rational {
    num: i128,
    den: i128,
}

fn gcd(a: u128, b: u128) -> u128 {
    if b == 0 { a } else { gcd(b, a % b) }
}

// Arithmetic is checked, so the operator traits would not fit.
#[allow(clippy::should_implement_trait)]
impl Rational {
    pub const ZERO: Rational = Rational { num: 0, den: 1 };
    pub const ONE: Rational = Rational { num: 1, den: 1 };

    pub fn int(value: i64) -> Self {
        Rational { num: value.into(), den: 1 }
    }

    pub fn new(num: i128, den: i128) -> Option<Self> {
        if den == 0 || num == i128::MIN || den == i128::MIN {
            return None;
        }
        let divisor = gcd(num.unsigned_abs(), den.unsigned_abs()).max(1) as i128;
        let sign = if den < 0 { -1 } else { 1 };
        Some(Rational { num: sign * num / divisor, den: sign * den / divisor })
    }

    /// Reads unsigned decimal text such as `12` or `0.05` exactly.
    pub fn parse(text: &str) -> Option<Self> {
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let num: i128 = format!("{whole}{fraction}").parse().ok()?;
        Self::new(num, 10i128.checked_pow(fraction.len().try_into().ok()?)?)
    }

    pub fn numerator(self) -> i128 {
        self.num
    }

    pub fn denominator(self) -> i128 {
        self.den
    }

    pub fn is_integer(self) -> bool {
        self.den == 1
    }

    pub fn to_i64(self) -> Option<i64> {
        if self.den == 1 { self.num.try_into().ok() } else { None }
    }

    pub fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    pub fn signum(self) -> i32 {
        self.num.signum() as i32
    }

    pub fn neg(self) -> Self {
        Rational { num: -self.num, den: self.den }
    }

    pub fn abs(self) -> Self {
        Rational { num: self.num.abs(), den: self.den }
    }

    pub fn add(self, other: Self) -> Option<Self> {
        let left = self.num.checked_mul(other.den)?;
        let right = other.num.checked_mul(self.den)?;
        Self::new(left.checked_add(right)?, self.den.checked_mul(other.den)?)
    }

    pub fn sub(self, other: Self) -> Option<Self> {
        self.add(other.neg())
    }

    pub fn mul(self, other: Self) -> Option<Self> {
        Self::new(self.num.checked_mul(other.num)?, self.den.checked_mul(other.den)?)
    }

    pub fn div(self, other: Self) -> Option<Self> {
        Self::new(self.num.checked_mul(other.den)?, self.den.checked_mul(other.num)?)
    }
}

impl Default for Rational {
    fn default() -> Self {
        Self::ZERO
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        // Compare whole parts first, then the reciprocals of the remainders, so
        // that nothing can overflow.
        let (mut a, mut b) = ((self.num, self.den), (other.num, other.den));
        loop {
            let (qa, qb) = (a.0.div_euclid(a.1), b.0.div_euclid(b.1));
            let (ra, rb) = (a.0.rem_euclid(a.1), b.0.rem_euclid(b.1));
            let order = qa.cmp(&qb);
            if order != Ordering::Equal || ra == 0 || rb == 0 {
                return order.then(ra.signum().cmp(&rb.signum()));
            }
            (a, b) = ((b.1, rb), (a.1, ra));
        }
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            return write!(f, "{}", self.num);
        }
        // Finite decimals read better than fractions.
        let (mut den, mut digits) = (self.den, 0);
        for factor in [2, 5] {
            let mut count = 0;
            while den % factor == 0 {
                den /= factor;
                count += 1;
            }
            digits = digits.max(count);
        }
        if den == 1 && digits <= 12 {
            write!(f, "{:.*}", digits, self.to_f64())
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Rational;

    fn r(num: i128, den: i128) -> Rational {
        Rational::new(num, den).unwrap()
    }

    #[test]
    fn arithmetic_is_exact() {
        assert_eq!(Rational::parse("0.05"), Some(r(1, 20)));
        assert_eq!(r(1, 3).add(r(1, 6)), Some(r(1, 2)));
        assert_eq!(r(5, 9).div(r(-5, 3)), Some(r(-1, 3)));
        assert_eq!(r(1, 2).div(Rational::ZERO), None);
        assert_eq!(r(i128::MAX, 1).add(Rational::ONE), None);
    }

    #[test]
    fn ordering_never_overflows() {
        let big = i128::MAX;
        assert!(r(big - 1, big) < Rational::ONE);
        assert!(r(big - 1, big) > r(big - 2, big - 1));
        assert!(r(-1, 3) < r(-1, 4));
        assert!(r(-1, 3) < Rational::ZERO);
        let mut values = [r(1, 2), r(-7, 2), r(1, 3), r(-3, 1), Rational::ZERO];
        values.sort();
        assert_eq!(values, [r(-7, 2), r(-3, 1), Rational::ZERO, r(1, 3), r(1, 2)]);
    }

    #[test]
    fn prints_short_decimals() {
        let shown: Vec<String> =
            [r(1, 20), r(5, 9), r(-3, 2), r(7, 1)].iter().map(|v| v.to_string()).collect();
        assert_eq!(shown, ["0.05", "5/9", "-1.5", "7"]);
    }
}
