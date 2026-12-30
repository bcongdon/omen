//! Unbounded exact rationals for the reference interpreter. Deliberately not
//! the engine's `Rational`.

use num_bigint::BigInt;
use num_integer::Integer;
use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// Reduced, with a positive denominator.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Rat(BigInt, BigInt);

impl Rat {
    pub fn new(num: impl Into<BigInt>, den: impl Into<BigInt>) -> Rat {
        let (mut n, mut d) = (num.into(), den.into());
        assert!(d != BigInt::ZERO, "zero denominator");
        if d < BigInt::ZERO {
            (n, d) = (-n, -d);
        }
        let g = n.gcd(&d);
        Rat(n / &g, d / g)
    }

    pub fn int(n: i64) -> Rat {
        Rat::new(n, 1)
    }

    pub fn zero() -> Rat {
        Rat::int(0)
    }

    pub fn one() -> Rat {
        Rat::int(1)
    }

    /// The greatest whole number at most this one.
    pub fn floor(&self) -> Rat {
        Rat::new(self.0.div_floor(&self.1), 1)
    }

    pub fn is_zero(&self) -> bool {
        self.0 == BigInt::ZERO
    }

    pub fn is_positive(&self) -> bool {
        self.0 > BigInt::ZERO
    }

    pub fn to_f64(&self) -> f64 {
        let n: f64 = self.0.to_string().parse().unwrap_or(f64::NAN);
        let d: f64 = self.1.to_string().parse().unwrap_or(f64::NAN);
        n / d
    }

    /// Reads `-3`, `7/24` or a terminating decimal such as `0.25`.
    pub fn parse(text: &str) -> Option<Rat> {
        if let Some((n, d)) = text.split_once('/') {
            let d = Rat::parse(d.trim())?;
            return (!d.is_zero()).then(|| Some(Rat::parse(n.trim())? / d))?;
        }
        let (whole, digits) = text.split_once('.').unwrap_or((text, ""));
        let scale = BigInt::from(10).pow(digits.len() as u32);
        Some(Rat::new(format!("{whole}{digits}").parse::<BigInt>().ok()?, scale))
    }

    /// A finite decimal, for quantities whose denominator divides a power of ten.
    pub fn decimal(&self) -> String {
        let value = self.to_f64().abs();
        let text = format!("{value}");
        if self.0 < BigInt::ZERO { format!("-{text}") } else { text }
    }
}

impl fmt::Display for Rat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.1 == BigInt::from(1) {
            write!(f, "{}", self.0)
        } else {
            write!(f, "{}/{}", self.0, self.1)
        }
    }
}

macro_rules! op {
    ($trait:ident, $method:ident, $a:ident, $b:ident, $num:expr, $den:expr) => {
        impl $trait<&Rat> for &Rat {
            type Output = Rat;
            fn $method(self, other: &Rat) -> Rat {
                let ($a, $b) = (self, other);
                Rat::new($num, $den)
            }
        }
        impl $trait for Rat {
            type Output = Rat;
            fn $method(self, other: Rat) -> Rat {
                (&self).$method(&other)
            }
        }
    };
}

op!(Add, add, a, b, &a.0 * &b.1 + &b.0 * &a.1, &a.1 * &b.1);
op!(Sub, sub, a, b, &a.0 * &b.1 - &b.0 * &a.1, &a.1 * &b.1);
op!(Mul, mul, a, b, &a.0 * &b.0, &a.1 * &b.1);
op!(Div, div, a, b, &a.0 * &b.1, &a.1 * &b.0);

impl Neg for Rat {
    type Output = Rat;
    fn neg(self) -> Rat {
        Rat(-self.0, self.1)
    }
}

impl Ord for Rat {
    fn cmp(&self, other: &Rat) -> Ordering {
        (&self.0 * &other.1).cmp(&(&other.0 * &self.1))
    }
}

impl PartialOrd for Rat {
    fn partial_cmp(&self, other: &Rat) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
