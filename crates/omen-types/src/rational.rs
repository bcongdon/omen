//! Exact rationals over checked 128-bit integers.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;

/// Always reduced, with a positive denominator. Operations return `None` only
/// when the reduced result does not fit, which callers report or treat as an
/// unknown value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "Parts")]
pub struct Rational {
    num: i128,
    den: i128,
}

/// The encoding of a [`Rational`], before its invariants are checked. A module
/// or a graph may come from elsewhere.
#[derive(Deserialize)]
struct Parts {
    num: i128,
    den: i128,
}

impl TryFrom<Parts> for Rational {
    type Error = &'static str;

    fn try_from(Parts { num, den }: Parts) -> Result<Self, Self::Error> {
        Rational::new(num, den)
            .filter(|r| (r.num, r.den) == (num, den))
            .ok_or("a rational is not in lowest terms with a positive denominator")
    }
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
        // The same rounding, without the slow conversion from 128 bits.
        match (i64::try_from(self.num), i64::try_from(self.den)) {
            (Ok(num), Ok(1)) => num as f64,
            (Ok(num), Ok(den)) => num as f64 / den as f64,
            _ => self.num as f64 / self.den as f64,
        }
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

    /// Largest integer not above the value.
    pub fn floor(self) -> Self {
        Rational { num: self.num.div_euclid(self.den), den: 1 }
    }

    /// Smallest integer not below the value.
    pub fn ceil(self) -> Self {
        let up = i128::from(self.num.rem_euclid(self.den) != 0);
        Rational { num: self.num.div_euclid(self.den) + up, den: 1 }
    }

    /// Nearest integer, ties away from zero.
    pub fn round(self) -> Self {
        let (whole, rest) = (self.num.div_euclid(self.den), self.num.rem_euclid(self.den));
        // `rest >= den - rest` says the fraction is at least a half without doubling.
        let up = rest > self.den - rest || rest == self.den - rest && self.num > 0;
        Rational { num: whole + i128::from(up), den: 1 }
    }

    /// `self^exponent` by repeated squaring. `None` on overflow or `0^-n`.
    pub fn powi(self, exponent: i64) -> Option<Self> {
        let (mut base, mut left, mut result) = (self, exponent.unsigned_abs(), Self::ONE);
        while left > 0 {
            if left & 1 == 1 {
                result = result.mul(base)?;
            }
            left >>= 1;
            if left > 0 {
                base = base.mul(base)?;
            }
        }
        if exponent < 0 { Self::ONE.div(result) } else { Some(result) }
    }

    /// Cancels what the denominators share before multiplying. A term may
    /// still outgrow `i128` when the reduced sum does not, so the sum is wide.
    pub fn add(self, other: Self) -> Option<Self> {
        let shared = gcd(self.den as u128, other.den as u128);
        let (left, right) = (self.den / shared as i128, other.den / shared as i128);
        let sum = Wide::product(self.num, right).add(Wide::product(other.num, left));
        // The sum and the unshared parts of the denominators have no factor in
        // common, so only the shared part can still cancel.
        let divisor = gcd(sum.div_rem(shared).1, shared);
        let (num, _) = sum.div_rem(divisor);
        let den = left.checked_mul(other.den / divisor as i128)?;
        Some(Rational { num: num.narrow()?, den })
    }

    pub fn sub(self, other: Self) -> Option<Self> {
        self.add(other.neg())
    }

    /// Cancels crosswise first, so that only the result itself can overflow.
    pub fn mul(self, other: Self) -> Option<Self> {
        let first = gcd(self.num.unsigned_abs(), other.den as u128) as i128;
        let second = gcd(other.num.unsigned_abs(), self.den as u128) as i128;
        let num = (self.num / first).checked_mul(other.num / second)?;
        let den = (self.den / second).checked_mul(other.den / first)?;
        (num != i128::MIN).then_some(Rational { num, den })
    }

    pub fn div(self, other: Self) -> Option<Self> {
        let sign = other.num.signum();
        if sign == 0 {
            return None;
        }
        self.mul(Rational { num: sign * other.den, den: sign * other.num })
    }
}

/// A sign and a magnitude of up to 256 bits.
#[derive(Clone, Copy)]
struct Wide {
    negative: bool,
    high: u128,
    low: u128,
}

impl Wide {
    fn product(a: i128, b: i128) -> Wide {
        let negative = (a < 0) != (b < 0);
        let (a, b) = (a.unsigned_abs(), b.unsigned_abs());
        let split = |v: u128| (v >> 64, v & u128::from(u64::MAX));
        let ((ah, al), (bh, bl)) = (split(a), split(b));
        let (middle, carried) = (ah * bl).overflowing_add(al * bh);
        let (low, over) = (al * bl).overflowing_add(middle << 64);
        let high = ah * bh + (middle >> 64) + (u128::from(carried) << 64) + u128::from(over);
        Wide { negative, high, low }
    }

    /// Products of two `i128` magnitudes are below `2^254`, so their sum fits.
    fn add(self, other: Wide) -> Wide {
        if self.negative == other.negative {
            let (low, over) = self.low.overflowing_add(other.low);
            let high = self.high + other.high + u128::from(over);
            return Wide { high, low, ..self };
        }
        let flipped = (self.high, self.low) < (other.high, other.low);
        let (big, small) = if flipped { (other, self) } else { (self, other) };
        let (low, under) = big.low.overflowing_sub(small.low);
        let high = big.high - small.high - u128::from(under);
        Wide { high, low, ..big }
    }

    /// The quotient, which keeps the sign, and the remainder of the magnitude.
    /// The divisor is positive and below `2^127`.
    fn div_rem(self, divisor: u128) -> (Wide, u128) {
        if self.high == 0 {
            return (Wide { low: self.low / divisor, ..self }, self.low % divisor);
        }
        let high = self.high / divisor;
        let (mut remainder, mut low) = (self.high % divisor, 0);
        for bit in (0..128).rev() {
            remainder = remainder << 1 | (self.low >> bit & 1);
            if remainder >= divisor {
                remainder -= divisor;
                low |= 1 << bit;
            }
        }
        (Wide { high, low, ..self }, remainder)
    }

    fn narrow(self) -> Option<i128> {
        let magnitude = i128::try_from(self.low).ok().filter(|_| self.high == 0)?;
        Some(if self.negative { -magnitude } else { magnitude })
    }
}

impl Default for Rational {
    fn default() -> Self {
        Self::ZERO
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.den == other.den {
            return self.num.cmp(&other.num);
        }
        let across = self.num.checked_mul(other.den).zip(other.num.checked_mul(self.den));
        if let Some((a, b)) = across {
            return a.cmp(&b);
        }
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
        let (mut den, mut digits) = (self.den, 0u32);
        for factor in [2, 5] {
            let mut count = 0;
            while den % factor == 0 {
                den /= factor;
                count += 1;
            }
            digits = digits.max(count);
        }
        if den == 1 && digits <= 12 {
            // The denominator divides the power of ten, so nothing is rounded.
            let (size, scale) = (self.num.unsigned_abs(), 10u128.pow(digits));
            let (whole, rest) = (size / self.den as u128, size % self.den as u128);
            let rest = rest * (scale / self.den as u128);
            let sign = if self.num < 0 { "-" } else { "" };
            write!(f, "{sign}{whole}.{rest:0width$}", width = digits as usize)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Rational;
    use num_bigint::BigInt;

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

    /// Binary64 has too few digits for these.
    #[test]
    fn long_decimals_print_exactly() {
        assert_eq!(r(13_437_249_456_079, 5120).to_string(), "2624462784.3904296875");
        assert_eq!(r(-(10i128.pow(30) + 1), 1000).to_string(), format!("-1{}.001", "0".repeat(27)));
        assert_eq!(r(-1, 20).to_string(), "-0.05");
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
    fn decoding_refuses_what_new_never_builds() {
        let decode = |num: i128, den: i128| {
            serde_json::from_str::<Rational>(&format!(r#"{{"num":{num},"den":{den}}}"#))
        };
        assert_eq!(decode(-1, 2).unwrap(), r(-1, 2));
        assert_eq!(decode(0, 1).unwrap(), Rational::ZERO);
        for (num, den) in [(1, 0), (1, -2), (2, 4), (0, 5), (i128::MIN, 1), (1, i128::MIN)] {
            assert!(decode(num, den).is_err(), "{num}/{den}");
        }
    }

    /// `num / den` in lowest terms, as `new` would give it without a limit.
    fn reference(num: BigInt, den: BigInt) -> Option<Rational> {
        if den == BigInt::from(0) {
            return None;
        }
        let (mut a, mut b) = (num.clone(), den.clone());
        while b != BigInt::from(0) {
            (a, b) = (b.clone(), a % b);
        }
        let divisor = if den < BigInt::from(0) { -abs(a) } else { abs(a) };
        let (num, den) = (num / &divisor, den / divisor);
        let fits = |v: &BigInt| i128::try_from(v).ok().filter(|v| *v != i128::MIN);
        Some(Rational { num: fits(&num)?, den: fits(&den)? })
    }

    fn abs(value: BigInt) -> BigInt {
        if value < BigInt::from(0) { -value } else { value }
    }

    /// Random integers of every size, leaning on the extremes and on shared factors.
    fn operand(next: &mut impl FnMut() -> u64) -> Rational {
        let mut integer = || {
            let wide = i128::from(next()) << 64 | i128::from(next());
            let near = i128::from(next() % 4);
            match next() % 6 {
                0 => near,
                1 => i128::MAX - near,
                2 => -i128::MAX + near,
                3 => 1 << (next() % 127),
                4 => 720_720i128.pow(1 + (next() % 6) as u32),
                _ => wide >> (next() % 127),
            }
        };
        loop {
            if let Some(value) = Rational::new(integer(), integer()) {
                return value;
            }
        }
    }

    #[test]
    fn arithmetic_agrees_with_wide_integers() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..5_000 {
            let (a, b) = (operand(&mut next), operand(&mut next));
            let (an, ad) = (BigInt::from(a.num), BigInt::from(a.den));
            let (bn, bd) = (BigInt::from(b.num), BigInt::from(b.den));
            let both = &ad * &bd;
            assert_eq!(a.add(b), reference(&an * &bd + &bn * &ad, both.clone()), "{a:?} + {b:?}");
            assert_eq!(a.sub(b), reference(&an * &bd - &bn * &ad, both.clone()), "{a:?} - {b:?}");
            assert_eq!(a.mul(b), reference(&an * &bn, both), "{a:?} * {b:?}");
            assert_eq!(a.div(b), reference(an * bd, ad * bn), "{a:?} / {b:?}");
        }
    }

    #[test]
    fn prints_short_decimals() {
        let shown: Vec<String> =
            [r(1, 20), r(5, 9), r(-3, 2), r(7, 1)].iter().map(|v| v.to_string()).collect();
        assert_eq!(shown, ["0.05", "5/9", "-1.5", "7"]);
    }
}
