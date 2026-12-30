//! Numbers: exact rationals under an exact root, binary64 in simulation.

use crate::fault::{Fault, Run};
use crate::math;
use omen_diag::{Code, Phase};
use omen_mir::{Binary, Domain};
use omen_types::Rational;
use std::cmp::Ordering;

/// How open arithmetic is computed. Fixed for a whole root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Exact,
    Sampled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    Rat(Rational),
    /// Always finite.
    Real(f64),
}

impl Num {
    pub const ZERO: Num = Num::Rat(Rational::ZERO);
    pub const ONE: Num = Num::Rat(Rational::ONE);

    pub fn int(value: i64) -> Num {
        Num::Rat(Rational::int(value))
    }

    /// Refuses infinities and NaN.
    pub fn real(value: f64) -> Run<Num> {
        if value.is_finite() {
            Ok(Num::Real(value))
        } else {
            Err(Fault::numeric("A result is not a finite number."))
        }
    }

    pub fn to_f64(self) -> f64 {
        match self {
            Num::Rat(value) => value.to_f64(),
            Num::Real(value) => value,
        }
    }

    /// The exact value, or an error where only binary64 is known.
    pub fn exact(self) -> Run<Rational> {
        match self {
            Num::Rat(value) => Ok(value),
            Num::Real(_) => Err(inexact()),
        }
    }

    pub fn to_i64(self) -> Option<i64> {
        match self {
            Num::Rat(value) => value.to_i64(),
            Num::Real(value) => {
                let whole = value.fract() == 0.0 && value.abs() < 9.007_199_254_740_992e15;
                whole.then_some(value as i64)
            }
        }
    }

    /// Exact values compare exactly, and anything else as binary64.
    pub fn order(self, other: Num) -> Ordering {
        match (self, other) {
            (Num::Rat(a), Num::Rat(b)) => a.cmp(&b),
            _ => self.to_f64().partial_cmp(&other.to_f64()).expect("numbers are finite"),
        }
    }
}

pub(crate) fn inexact() -> Box<Fault> {
    let message = "An exact check needs a value that exists only in simulation.";
    Fault::new(Code::EType, Phase::Vm, message)
}

fn exhausted(op: Binary) -> Box<Fault> {
    Fault::new(Code::EBudget, Phase::Vm, "An exact number outgrew 128 bits.")
        .context("limit", "2^127")
        .context("operation", format!("{op:?}"))
}

/// Whether an operation keeps exact values. In simulation a `Rat` may meet a
/// number that follows the query, and then the result is binary64 as well.
fn exact(domain: Domain, mode: Mode, operands: &[Num]) -> bool {
    match domain {
        Domain::Int => true,
        Domain::Rat => mode == Mode::Exact || operands.iter().all(|n| matches!(n, Num::Rat(_))),
        Domain::Real => false,
        Domain::Open => mode == Mode::Exact,
    }
}

pub fn negate(value: Num, domain: Domain, mode: Mode) -> Run<Num> {
    if domain == Domain::Int {
        return integer(value.exact()?.neg());
    }
    if exact(domain, mode, &[value]) {
        Ok(Num::Rat(value.exact()?.neg()))
    } else {
        Num::real(-value.to_f64())
    }
}

fn integer(value: Rational) -> Run<Num> {
    match value.to_i64() {
        Some(_) => Ok(Num::Rat(value)),
        None => Err(Fault::numeric("An integer left the signed 64-bit range.")),
    }
}

/// Arithmetic only. Comparisons go through [`compare`].
pub fn arithmetic(op: Binary, a: Num, b: Num, domain: Domain, mode: Mode) -> Run<Num> {
    if exact(domain, mode, &[a, b]) {
        let (a, b) = (a.exact()?, b.exact()?);
        let result = match op {
            Binary::Add => a.add(b),
            Binary::Sub => a.sub(b),
            Binary::Mul => a.mul(b),
            Binary::Div if b == Rational::ZERO => {
                return Err(Fault::numeric("Division by zero.").context("operation", "/"));
            }
            Binary::Div => a.div(b),
            Binary::Max => Some(a.max(b)),
            Binary::Min => Some(a.min(b)),
            Binary::Pow => {
                if !b.is_integer() {
                    return Err(inexact());
                }
                if a == Rational::ZERO && b.signum() < 0 {
                    return Err(outside("pow", "a negative power of zero"));
                }
                b.to_i64().and_then(|n| a.powi(n))
            }
            _ => return Err(Fault::internal("a comparison is not arithmetic")),
        };
        let result = result.ok_or_else(|| exhausted(op))?;
        return if domain == Domain::Int { integer(result) } else { Ok(Num::Rat(result)) };
    }
    if mode == Mode::Exact {
        return Err(inexact());
    }
    let (a, b) = (a.to_f64(), b.to_f64());
    Num::real(match op {
        Binary::Add => a + b,
        Binary::Sub => a - b,
        Binary::Mul => a * b,
        Binary::Div if b == 0.0 => {
            return Err(Fault::numeric("Division by zero.").context("operation", "/"));
        }
        Binary::Div => a / b,
        Binary::Max => {
            if a >= b {
                a
            } else {
                b
            }
        }
        Binary::Min => {
            if a <= b {
                a
            } else {
                b
            }
        }
        Binary::Pow => {
            let value = math::pow(a, b);
            if value.is_nan() {
                return Err(outside("pow", "a negative or zero base outside its powers"));
            }
            value
        }
        _ => return Err(Fault::internal("a comparison is not arithmetic")),
    })
}

/// An argument outside the domain of a function.
pub(crate) fn outside(operation: &str, what: &str) -> Box<Fault> {
    let message = format!("`{operation}` is not defined for {what}.");
    Fault::numeric(message).context("operation", operation)
}

pub fn compare(op: Binary, a: Num, b: Num, domain: Domain, mode: Mode) -> Run<bool> {
    let order = if exact(domain, mode, &[a, b]) {
        a.exact()?.cmp(&b.exact()?)
    } else {
        a.to_f64().partial_cmp(&b.to_f64()).expect("numbers are finite")
    };
    Ok(match op {
        Binary::Lt => order.is_lt(),
        Binary::Le => order.is_le(),
        Binary::Gt => order.is_gt(),
        Binary::Ge => order.is_ge(),
        Binary::Eq => order.is_eq(),
        Binary::Ne => order.is_ne(),
        _ => return Err(Fault::internal("arithmetic is not a comparison")),
    })
}
