//! Portable transcendental functions and quantiles.
//!
//! The standard library's `ln`, `exp` and friends call the platform's libm,
//! which differs between native and WASM. Everything here uses only IEEE-exact
//! operations (`+ - * / sqrt floor abs` and bit access), so results match bit
//! for bit. Never add `mul_add`.
//!
//! `ln`, `exp`, `erfc` and `ln_gamma` are ports of the FreeBSD msun routines:
//! Copyright (C) 1993, 2004 by Sun Microsystems, Inc. All rights reserved.
//! Permission to use, copy, modify, and distribute this software is freely
//! granted, provided that this notice is preserved.
//!
//! `normal_quantile` is Wichura's algorithm AS241 (PPND16).

// The constants keep their published digits.
#![allow(clippy::excessive_precision, clippy::approx_constant)]

use crate::fault::{Fault, Run};

/// Terms allowed in a series or continued fraction.
const TERMS: u32 = 20_000;
/// Steps allowed when inverting a distribution function.
const STEPS: u32 = 200;

/// `c[0] + c[1] x + c[2] x^2 + ...`
#[inline(always)]
fn poly<const N: usize>(x: f64, c: [f64; N]) -> f64 {
    let mut sum = c[N - 1];
    for i in (0..N - 1).rev() {
        sum = sum * x + c[i];
    }
    sum
}

/// Natural logarithm.
pub fn ln(x: f64) -> f64 {
    use log_c::*;
    let mut bits = x.to_bits();
    let mut high = (bits >> 32) as u32;
    let mut k: i32 = 0;
    if high < 0x0010_0000 || high >> 31 != 0 {
        if bits << 1 == 0 {
            return f64::NEG_INFINITY;
        }
        if high >> 31 != 0 {
            return f64::NAN;
        }
        // Scale a subnormal up.
        k -= 54;
        bits = (x * f64::from_bits(0x4350_0000_0000_0000)).to_bits();
        high = (bits >> 32) as u32;
    } else if high >= 0x7ff0_0000 {
        return x;
    } else if bits == 1.0f64.to_bits() {
        return 0.0;
    }
    // Reduce into [sqrt(2)/2, sqrt(2)].
    high += 0x3ff0_0000 - 0x3fe6_a09e;
    k += (high >> 20) as i32 - 0x3ff;
    high = (high & 0x000f_ffff) + 0x3fe6_a09e;
    let f = f64::from_bits((u64::from(high) << 32) | (bits & 0xffff_ffff)) - 1.0;
    let hfsq = 0.5 * f * f;
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let r = z * poly(w, [LG1, LG3, LG5, LG7]) + w * poly(w, [LG2, LG4, LG6]);
    let k = f64::from(k);
    s * (hfsq + r) + k * LN2_LO - hfsq + f + k * LN2_HI
}

/// `ln(1 + x)`, accurate for small `x`.
pub fn ln_1p(x: f64) -> f64 {
    let sum = 1.0 + x;
    if sum == 1.0 {
        x
    } else if sum == f64::INFINITY || sum <= 0.0 {
        ln(sum)
    } else {
        // The factor cancels the rounding of `1 + x`.
        ln(sum) * (x / (sum - 1.0))
    }
}

/// `2^k` for `k` in the normal range.
fn pow2(k: i32) -> f64 {
    f64::from_bits(((0x3ff + k) as u64) << 52)
}

/// `e^x`.
pub fn exp(x: f64) -> f64 {
    use exp_c::*;
    if x.is_nan() {
        return x;
    }
    if x > 709.782712893383973096 {
        return f64::INFINITY;
    }
    if x < -745.13321910194110842 {
        return 0.0;
    }
    let high = (x.to_bits() >> 32) as u32 & 0x7fff_ffff;
    let negative = x.is_sign_negative();
    // x = k ln 2 + (hi - lo).
    let (k, hi, lo) = if high > 0x3fd6_2e42 {
        let k = if high >= 0x3ff0_a2b2 {
            (INVLN2 * x + if negative { -0.5 } else { 0.5 }) as i32
        } else if negative {
            -1
        } else {
            1
        };
        (k, x - f64::from(k) * LN2HI, f64::from(k) * LN2LO)
    } else if high > 0x3e30_0000 {
        (0, x, 0.0)
    } else {
        return 1.0 + x;
    };
    let r = hi - lo;
    let rr = r * r;
    let c = r - rr * poly(rr, [P1, P2, P3, P4, P5]);
    let y = 1.0 + (r * c / (2.0 - c) - lo + hi);
    match k {
        0 => y,
        1024 => y * 2.0 * pow2(1023),
        k if k >= -1022 => y * pow2(k),
        k => y * pow2(k + 1000) * pow2(-1000),
    }
}

/// `x^y`. NaN outside the domain: a negative base with a fractional exponent,
/// or zero to a negative power. Overflow gives an infinity.
pub fn pow(x: f64, y: f64) -> f64 {
    if y == 0.0 || x == 1.0 {
        return 1.0;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 {
        return if y > 0.0 { 0.0 } else { f64::NAN };
    }
    // Every binary64 number at or above 2^53 is even.
    let huge = y.abs() >= 9_007_199_254_740_992.0;
    let whole = huge || y == (y as i64) as f64;
    if x < 0.0 && !whole {
        return f64::NAN;
    }
    let odd = whole && !huge && (y as i64) & 1 == 1;
    let base = x.abs();
    let size = if y == 0.5 {
        base.sqrt()
    } else if whole && y.abs() <= 64.0 {
        // Squaring is exact while the powers fit, and close otherwise.
        let (mut square, mut left, mut product) = (base, y.abs() as u32, 1.0);
        while left > 0 {
            if left & 1 == 1 {
                product *= square;
            }
            left >>= 1;
            square *= square;
        }
        // A reciprocal of an overflow or underflow would lose a small result.
        match product.is_normal() {
            true if y < 0.0 => 1.0 / product,
            true => product,
            false => exp(y * ln(base)),
        }
    } else {
        exp(y * ln(base))
    };
    if x < 0.0 && odd { -size } else { size }
}

/// The complementary error function.
pub fn erfc(x: f64) -> f64 {
    use erf_c::*;
    if x.is_nan() {
        return x;
    }
    let negative = x.is_sign_negative();
    let a = x.abs();
    if a < 0.84375 {
        if a < f64::from_bits(0x3c70_0000_0000_0000) {
            return 1.0 - x;
        }
        let z = x * x;
        let y = poly(z, [PP0, PP1, PP2, PP3, PP4]) / poly(z, [1.0, QQ1, QQ2, QQ3, QQ4, QQ5]);
        return if x < 0.25 { 1.0 - (x + x * y) } else { 0.5 - (x - 0.5 + x * y) };
    }
    if a >= 28.0 {
        return if negative { 2.0 } else { 0.0 };
    }
    let tail = if a < 1.25 {
        let s = a - 1.0;
        let p = poly(s, [PA0, PA1, PA2, PA3, PA4, PA5, PA6]);
        let q = poly(s, [1.0, QA1, QA2, QA3, QA4, QA5, QA6]);
        1.0 - ERX - p / q
    } else {
        let s = 1.0 / (a * a);
        // The bound is 1/0.35.
        let (r, big) = if a < f64::from_bits(0x4006_db6d_0000_0000) {
            (
                poly(s, [RA0, RA1, RA2, RA3, RA4, RA5, RA6, RA7]),
                poly(s, [1.0, SA1, SA2, SA3, SA4, SA5, SA6, SA7, SA8]),
            )
        } else {
            (
                poly(s, [RB0, RB1, RB2, RB3, RB4, RB5, RB6]),
                poly(s, [1.0, SB1, SB2, SB3, SB4, SB5, SB6, SB7]),
            )
        };
        // Dropping the low word makes `z * z` exact.
        let z = f64::from_bits(a.to_bits() & 0xffff_ffff_0000_0000);
        exp(-z * z - 0.5625) * exp((z - a) * (z + a) + r / big) / a
    };
    if negative { 2.0 - tail } else { tail }
}

/// `ln Γ(x)` for positive `x`.
pub fn ln_gamma(x: f64) -> f64 {
    use lg_c::*;
    if x.is_nan() || x <= 0.0 {
        return f64::NAN;
    }
    if x == f64::INFINITY || x == 1.0 || x == 2.0 {
        return if x == f64::INFINITY { x } else { 0.0 };
    }
    let high = (x.to_bits() >> 32) as u32;
    if high < (0x3ff - 70) << 20 {
        return -ln(x);
    }
    if x < 2.0 {
        // Below 0.9 use lgamma(x) = lgamma(x + 1) - ln x.
        let (base, y, form) = if high <= 0x3fec_cccc {
            let base = -ln(x);
            if high >= 0x3fe7_6944 {
                (base, 1.0 - x, 0)
            } else if high >= 0x3fcd_a661 {
                (base, x - (TC - 1.0), 1)
            } else {
                (base, x, 2)
            }
        } else if high >= 0x3ffb_b4c3 {
            (0.0, 2.0 - x, 0)
        } else if high >= 0x3ff3_b4c4 {
            (0.0, x - TC, 1)
        } else {
            (0.0, x - 1.0, 2)
        };
        return base
            + match form {
                0 => {
                    let z = y * y;
                    let p = y * poly(z, [A0, A2, A4, A6, A8, A10])
                        + z * poly(z, [A1, A3, A5, A7, A9, A11]);
                    p - 0.5 * y
                }
                1 => {
                    let z = y * y;
                    let w = z * y;
                    let p1 = poly(w, [T0, T3, T6, T9, T12]);
                    let p2 = poly(w, [T1, T4, T7, T10, T13]);
                    let p3 = poly(w, [T2, T5, T8, T11, T14]);
                    TF + (z * p1 - (TT - w * (p2 + y * p3)))
                }
                _ => {
                    let p = y * poly(y, [U0, U1, U2, U3, U4, U5]);
                    -0.5 * y + p / poly(y, [1.0, V1, V2, V3, V4, V5])
                }
            };
    }
    if x < 8.0 {
        let whole = x as i32;
        let y = x - f64::from(whole);
        let p = y * poly(y, [S0, S1, S2, S3, S4, S5, S6]);
        let mut r = 0.5 * y + p / poly(y, [1.0, R1, R2, R3, R4, R5, R6]);
        let mut product = 1.0;
        for step in (2..whole).rev() {
            product *= y + f64::from(step);
        }
        if whole >= 3 {
            r += ln(product);
        }
        return r;
    }
    if x < pow2(58) {
        let z = 1.0 / x;
        let w = W0 + z * poly(z * z, [W1, W2, W3, W4, W5, W6]);
        return (x - 0.5) * (ln(x) - 1.0) + w;
    }
    x * (ln(x) - 1.0)
}

/// Standard normal distribution function.
pub fn normal_cdf(x: f64) -> f64 {
    0.5 * erfc(-x * std::f64::consts::FRAC_1_SQRT_2)
}

/// Standard normal quantile for `p` in (0, 1). The ends give infinities and
/// anything else NaN.
pub fn normal_quantile(p: f64) -> f64 {
    let q = p - 0.5;
    if q.abs() <= 0.425 {
        let r = 0.180625 - q * q;
        return q * poly(r, NEAR_A) / poly(r, NEAR_B);
    }
    let tail = if q < 0.0 { p } else { 1.0 - p };
    if tail.is_nan() || tail <= 0.0 {
        return match tail == 0.0 {
            true => f64::INFINITY.copysign(q),
            false => f64::NAN,
        };
    }
    let r = (-ln(tail)).sqrt();
    let z = if r <= 5.0 {
        poly(r - 1.6, MID_C) / poly(r - 1.6, MID_D)
    } else {
        poly(r - 5.0, FAR_E) / poly(r - 5.0, FAR_F)
    };
    z.copysign(q)
}

/// Regularized lower and upper incomplete gamma, `(P(a, x), Q(a, x))`. The
/// smaller of the two is computed directly.
fn gamma_tails(a: f64, x: f64) -> Run<(f64, f64)> {
    const NAME: &str = "incomplete gamma";
    if !(a > 0.0 && a.is_finite() && x >= 0.0) {
        return Err(failed(NAME));
    }
    if x == 0.0 {
        return Ok((0.0, 1.0));
    }
    if x == f64::INFINITY {
        return Ok((1.0, 0.0));
    }
    let scale = exp(a * ln(x) - x - ln_gamma(a));
    if x < a + 1.0 {
        let (mut term, mut sum) = (1.0 / a, 1.0 / a);
        for n in 1..TERMS {
            term *= x / (a + f64::from(n));
            sum += term;
            if term <= sum * f64::EPSILON {
                let lower = finite(sum * scale, NAME)?.min(1.0);
                return Ok((lower, 1.0 - lower));
            }
        }
    } else {
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / TINY;
        let mut d = 1.0 / b;
        let mut h = d;
        for n in 1..TERMS {
            let an = -f64::from(n) * (f64::from(n) - a);
            b += 2.0;
            d = 1.0 / away(an * d + b);
            c = away(b + an / c);
            let delta = d * c;
            h *= delta;
            if (delta - 1.0).abs() <= 2.0 * f64::EPSILON {
                let upper = finite(h * scale, NAME)?.min(1.0);
                return Ok((1.0 - upper, upper));
            }
        }
    }
    Err(failed(NAME))
}

const TINY: f64 = 1e-300;

/// Keeps a denominator of a continued fraction off zero.
fn away(value: f64) -> f64 {
    if value.abs() < TINY { TINY } else { value }
}

/// The continued fraction of the incomplete beta, by Lentz's method.
fn beta_fraction(a: f64, b: f64, x: f64) -> Run<f64> {
    let mut c = 1.0;
    let mut d = 1.0 / away(1.0 - (a + b) * x / (a + 1.0));
    let mut h = d;
    for m in 1..TERMS {
        let m = f64::from(m);
        let even = m * (b - m) * x / ((a + 2.0 * m - 1.0) * (a + 2.0 * m));
        d = 1.0 / away(1.0 + even * d);
        c = away(1.0 + even / c);
        h *= d * c;
        let odd = -(a + m) * (a + b + m) * x / ((a + 2.0 * m) * (a + 2.0 * m + 1.0));
        d = 1.0 / away(1.0 + odd * d);
        c = away(1.0 + odd / c);
        let delta = d * c;
        h *= delta;
        if (delta - 1.0).abs() <= 2.0 * f64::EPSILON {
            return finite(h, "incomplete beta");
        }
    }
    Err(failed("incomplete beta"))
}

/// `ln B(a, b)`.
pub fn ln_beta(a: f64, b: f64) -> f64 {
    ln_gamma(a) + ln_gamma(b) - ln_gamma(a + b)
}

/// `(I_x(a, b), 1 - I_x(a, b))`, the smaller one computed directly.
fn beta_tails(a: f64, b: f64, x: f64) -> Run<(f64, f64)> {
    if !(a > 0.0 && b > 0.0 && (a + b).is_finite() && (0.0..=1.0).contains(&x)) {
        return Err(failed("incomplete beta"));
    }
    if x == 0.0 {
        return Ok((0.0, 1.0));
    }
    if x == 1.0 {
        return Ok((1.0, 0.0));
    }
    let scale = exp(a * ln(x) + b * ln_1p(-x) - ln_beta(a, b));
    Ok(if x < (a + 1.0) / (a + b + 2.0) {
        let lower = finite(scale * beta_fraction(a, b, x)? / a, "incomplete beta")?.min(1.0);
        (lower, 1.0 - lower)
    } else {
        let upper = finite(scale * beta_fraction(b, a, 1.0 - x)? / b, "incomplete beta")?.min(1.0);
        (1.0 - upper, upper)
    })
}

/// Beta distribution function.
pub fn beta_cdf(a: f64, b: f64, x: f64) -> Run<f64> {
    Ok(beta_tails(a, b, x)?.0)
}

/// Distribution function of a gamma with unit rate.
pub fn gamma_cdf(a: f64, x: f64) -> Run<f64> {
    Ok(gamma_tails(a, x)?.0)
}

fn failed(operation: &str) -> Box<Fault> {
    Fault::numeric(format!("The {operation} did not converge to a finite value."))
        .context("operation", operation)
}

fn finite(value: f64, operation: &str) -> Run<f64> {
    if value.is_finite() { Ok(value) } else { Err(failed(operation)) }
}

fn probability(p: f64, operation: &str) -> Run<()> {
    if p > 0.0 && p < 1.0 { Ok(()) } else { Err(failed(operation)) }
}

/// Solves `cdf(x) = p` for a continuous law on `[0, high]`. `tails` returns the
/// lower and upper mass and `density` the derivative.
///
/// Newton's method inside a shrinking bracket. A step that leaves the bracket,
/// or fails to halve the error, becomes a bisection over the bit patterns,
/// which reaches adjacent numbers within 64 halvings at any magnitude.
fn invert(
    p: f64,
    high: f64,
    guess: f64,
    tails: impl Fn(f64) -> Run<(f64, f64)>,
    density: impl Fn(f64) -> f64,
    operation: &str,
) -> Run<f64> {
    let (mut low, mut high) = (0.0f64, high);
    let halfway = |low: f64, high: f64| f64::from_bits((low.to_bits() + high.to_bits()) / 2);
    let mut x = if guess > low && guess < high { guess } else { halfway(low, high) };
    let mut last = f64::INFINITY;
    for _ in 0..STEPS {
        let (lower, upper) = tails(x)?;
        // Compare in the tail that keeps its digits.
        let error = if p <= 0.5 { lower - p } else { (1.0 - p) - upper };
        if error == 0.0 {
            return Ok(x);
        }
        if error < 0.0 {
            low = x;
        } else {
            high = x;
        }
        if high.to_bits() - low.to_bits() <= 1 {
            return Ok(high);
        }
        let step = error / density(x);
        let next = x - step;
        let halved = error.abs() <= 0.5 * last;
        last = error.abs();
        if step.abs() <= 4.0 * f64::EPSILON * x && next > low && next < high {
            return Ok(next);
        }
        x = if halved && next > low && next < high { next } else { halfway(low, high) };
    }
    Err(failed(operation))
}

/// Left quantile of `Beta(a, b)`.
pub fn beta_quantile(a: f64, b: f64, p: f64) -> Run<f64> {
    const NAME: &str = "beta quantile";
    probability(p, NAME)?;
    if !(a > 0.0 && b > 0.0 && (a + b).is_finite()) {
        return Err(failed(NAME));
    }
    let mean = a / (a + b);
    let spread = (mean * (1.0 - mean) / (a + b + 1.0)).sqrt();
    let guess = mean + spread * normal_quantile(p);
    let guess = if guess > 0.0 && guess < 1.0 { guess } else { mean };
    let scale = ln_beta(a, b);
    let density = |x: f64| exp((a - 1.0) * ln(x) + (b - 1.0) * ln_1p(-x) - scale);
    invert(p, 1.0, guess, |x| beta_tails(a, b, x), density, NAME)
}

/// Left quantile of `Gamma(shape, rate)`.
pub fn gamma_quantile(shape: f64, rate: f64, p: f64) -> Run<f64> {
    const NAME: &str = "gamma quantile";
    probability(p, NAME)?;
    if !(shape > 0.0 && shape.is_finite() && rate > 0.0 && rate.is_finite()) {
        return Err(failed(NAME));
    }
    // Wilson and Hilferty's cube, where it is positive.
    let ninth = 1.0 / (9.0 * shape);
    let root = 1.0 - ninth + normal_quantile(p) * ninth.sqrt();
    let guess = if root > 0.0 { shape * root * root * root } else { shape };
    // Far enough out that the upper tail is below any representable `1 - p`.
    let high = shape + 40.0 * shape.sqrt() + 800.0;
    let scale = ln_gamma(shape);
    let density = |x: f64| exp((shape - 1.0) * ln(x) - x - scale);
    let x = invert(p, high, guess, |x| gamma_tails(shape, x), density, NAME)?;
    finite(x / rate, NAME)
}

/// The smallest `k` with `P(X <= k) > p` for `X ~ Poisson(mean)`.
pub fn poisson_quantile(mean: f64, p: f64) -> Run<i64> {
    const NAME: &str = "poisson quantile";
    probability(p, NAME)?;
    if !(mean > 0.0 && mean <= 1e15) {
        return Err(failed(NAME));
    }
    // `P(X <= k) = Q(k + 1, mean)`.
    let above = |k: i64| -> Run<bool> {
        let (upper_tail, cdf) = gamma_tails(k as f64 + 1.0, mean)?;
        Ok(if p <= 0.5 { cdf > p } else { upper_tail < 1.0 - p })
    };
    let (mut low, mut high) = (-1i64, (mean + 10.0 * mean.sqrt() + 10.0) as i64);
    for _ in 0..64 {
        if above(high)? {
            break;
        }
        (low, high) = (high, high.saturating_mul(2));
    }
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if above(middle)? {
            high = middle;
        } else {
            low = middle;
        }
    }
    Ok(high)
}

mod log_c {
    pub const LN2_HI: f64 = 6.931_471_803_691_238_164_90e-01;
    pub const LN2_LO: f64 = 1.908_214_929_270_587_700_02e-10;
    pub const LG1: f64 = 6.666_666_666_666_735_130e-01;
    pub const LG2: f64 = 3.999_999_999_940_941_908e-01;
    pub const LG3: f64 = 2.857_142_874_366_239_149e-01;
    pub const LG4: f64 = 2.222_219_843_214_978_396e-01;
    pub const LG5: f64 = 1.818_357_216_161_805_012e-01;
    pub const LG6: f64 = 1.531_383_769_920_937_332e-01;
    pub const LG7: f64 = 1.479_819_860_511_658_591e-01;
}

mod exp_c {
    pub const LN2HI: f64 = 6.931_471_803_691_238_164_90e-01;
    pub const LN2LO: f64 = 1.908_214_929_270_587_700_02e-10;
    pub const INVLN2: f64 = 1.442_695_040_888_963_387_00e+00;
    pub const P1: f64 = 1.666_666_666_666_660_190_37e-01;
    pub const P2: f64 = -2.777_777_777_701_559_338_42e-03;
    pub const P3: f64 = 6.613_756_321_437_934_361_17e-05;
    pub const P4: f64 = -1.653_390_220_546_525_153_90e-06;
    pub const P5: f64 = 4.138_136_797_057_238_460_39e-08;
}

mod erf_c {
    pub const ERX: f64 = 8.450_629_115_104_675_292_97e-01;
    pub const PP0: f64 = 1.283_791_670_955_125_585_61e-01;
    pub const PP1: f64 = -3.250_421_072_470_014_993_70e-01;
    pub const PP2: f64 = -2.848_174_957_559_851_047_66e-02;
    pub const PP3: f64 = -5.770_270_296_489_441_591_57e-03;
    pub const PP4: f64 = -2.376_301_665_665_016_260_84e-05;
    pub const QQ1: f64 = 3.979_172_239_591_553_528_19e-01;
    pub const QQ2: f64 = 6.502_224_998_876_729_444_85e-02;
    pub const QQ3: f64 = 5.081_306_281_875_765_627_76e-03;
    pub const QQ4: f64 = 1.324_947_380_043_216_445_26e-04;
    pub const QQ5: f64 = -3.960_228_278_775_368_123_20e-06;
    pub const PA0: f64 = -2.362_118_560_752_659_440_77e-03;
    pub const PA1: f64 = 4.148_561_186_837_483_316_66e-01;
    pub const PA2: f64 = -3.722_078_760_357_013_238_47e-01;
    pub const PA3: f64 = 3.183_466_199_011_617_536_74e-01;
    pub const PA4: f64 = -1.108_946_942_823_966_774_76e-01;
    pub const PA5: f64 = 3.547_830_432_561_823_593_71e-02;
    pub const PA6: f64 = -2.166_375_594_868_790_843_00e-03;
    pub const QA1: f64 = 1.064_208_804_008_442_282_86e-01;
    pub const QA2: f64 = 5.403_979_177_021_710_489_37e-01;
    pub const QA3: f64 = 7.182_865_441_419_626_628_68e-02;
    pub const QA4: f64 = 1.261_712_198_087_616_421_12e-01;
    pub const QA5: f64 = 1.363_708_391_202_905_073_62e-02;
    pub const QA6: f64 = 1.198_449_984_679_910_741_70e-02;
    pub const RA0: f64 = -9.864_944_034_847_148_227_05e-03;
    pub const RA1: f64 = -6.938_585_727_071_817_643_72e-01;
    pub const RA2: f64 = -1.055_862_622_532_329_098_14e+01;
    pub const RA3: f64 = -6.237_533_245_032_600_603_96e+01;
    pub const RA4: f64 = -1.623_966_694_625_734_703_55e+02;
    pub const RA5: f64 = -1.846_050_929_067_110_359_94e+02;
    pub const RA6: f64 = -8.128_743_550_630_659_342_46e+01;
    pub const RA7: f64 = -9.814_329_344_169_145_485_92e+00;
    pub const SA1: f64 = 1.965_127_166_743_925_712_92e+01;
    pub const SA2: f64 = 1.376_577_541_435_190_426_00e+02;
    pub const SA3: f64 = 4.345_658_774_752_292_288_21e+02;
    pub const SA4: f64 = 6.453_872_717_332_678_803_36e+02;
    pub const SA5: f64 = 4.290_081_400_275_678_333_86e+02;
    pub const SA6: f64 = 1.086_350_055_417_794_351_34e+02;
    pub const SA7: f64 = 6.570_249_770_319_281_701_35e+00;
    pub const SA8: f64 = -6.042_441_521_485_809_874_38e-02;
    pub const RB0: f64 = -9.864_942_924_700_099_285_97e-03;
    pub const RB1: f64 = -7.992_832_376_805_230_065_74e-01;
    pub const RB2: f64 = -1.775_795_491_775_475_198_89e+01;
    pub const RB3: f64 = -1.606_363_848_558_219_160_62e+02;
    pub const RB4: f64 = -6.375_664_433_683_896_277_22e+02;
    pub const RB5: f64 = -1.025_095_131_611_077_249_54e+03;
    pub const RB6: f64 = -4.835_191_916_086_513_970_19e+02;
    pub const SB1: f64 = 3.033_806_074_348_245_829_24e+01;
    pub const SB2: f64 = 3.257_925_129_965_739_188_26e+02;
    pub const SB3: f64 = 1.536_729_586_084_436_959_94e+03;
    pub const SB4: f64 = 3.199_858_219_508_595_539_08e+03;
    pub const SB5: f64 = 2.553_050_406_433_164_425_83e+03;
    pub const SB6: f64 = 4.745_285_412_069_553_672_15e+02;
    pub const SB7: f64 = -2.244_095_244_658_581_833_62e+01;
}

mod lg_c {
    pub const A0: f64 = 7.721_566_490_153_286_554_94e-02;
    pub const A1: f64 = 3.224_670_334_241_135_916_11e-01;
    pub const A2: f64 = 6.735_230_105_312_926_818_24e-02;
    pub const A3: f64 = 2.058_080_843_251_673_328_06e-02;
    pub const A4: f64 = 7.385_550_860_814_028_839_57e-03;
    pub const A5: f64 = 2.890_513_836_734_156_290_91e-03;
    pub const A6: f64 = 1.192_707_631_833_620_678_45e-03;
    pub const A7: f64 = 5.100_697_921_535_113_366_08e-04;
    pub const A8: f64 = 2.208_627_907_139_083_855_57e-04;
    pub const A9: f64 = 1.080_115_672_475_839_399_54e-04;
    pub const A10: f64 = 2.521_445_654_512_573_269_39e-05;
    pub const A11: f64 = 4.486_409_496_189_151_601_50e-05;
    pub const TC: f64 = 1.461_632_144_968_362_245_76e+00;
    pub const TF: f64 = -1.214_862_905_358_496_114_61e-01;
    pub const TT: f64 = -3.638_676_997_039_505_365_41e-18;
    pub const T0: f64 = 4.838_361_227_238_100_470_42e-01;
    pub const T1: f64 = -1.475_877_229_945_939_117_52e-01;
    pub const T2: f64 = 6.462_494_023_913_338_547_78e-02;
    pub const T3: f64 = -3.278_854_107_598_596_495_65e-02;
    pub const T4: f64 = 1.797_067_508_118_203_871_26e-02;
    pub const T5: f64 = -1.031_422_412_983_414_374_50e-02;
    pub const T6: f64 = 6.100_538_702_462_913_326_35e-03;
    pub const T7: f64 = -3.684_520_167_811_382_567_60e-03;
    pub const T8: f64 = 2.259_647_809_006_124_722_50e-03;
    pub const T9: f64 = -1.403_464_699_892_328_438_13e-03;
    pub const T10: f64 = 8.810_818_824_376_540_113_82e-04;
    pub const T11: f64 = -5.385_953_053_567_405_467_15e-04;
    pub const T12: f64 = 3.156_320_709_036_259_503_61e-04;
    pub const T13: f64 = -3.127_541_683_751_208_605_18e-04;
    pub const T14: f64 = 3.355_291_926_355_190_735_43e-04;
    pub const U0: f64 = -7.721_566_490_153_286_554_94e-02;
    pub const U1: f64 = 6.328_270_640_250_933_665_17e-01;
    pub const U2: f64 = 1.454_922_501_372_347_687_37e+00;
    pub const U3: f64 = 9.777_175_279_633_727_456_03e-01;
    pub const U4: f64 = 2.289_637_280_646_924_510_92e-01;
    pub const U5: f64 = 1.338_109_185_367_876_603_77e-02;
    pub const V1: f64 = 2.455_977_937_130_411_348_22e+00;
    pub const V2: f64 = 2.128_489_763_798_933_953_61e+00;
    pub const V3: f64 = 7.692_851_504_566_727_838_25e-01;
    pub const V4: f64 = 1.042_226_455_933_691_342_54e-01;
    pub const V5: f64 = 3.217_092_422_824_239_118_10e-03;
    pub const S0: f64 = -7.721_566_490_153_286_554_94e-02;
    pub const S1: f64 = 2.149_824_159_606_088_525_01e-01;
    pub const S2: f64 = 3.257_787_964_089_309_817_87e-01;
    pub const S3: f64 = 1.463_504_726_524_644_528_05e-01;
    pub const S4: f64 = 2.664_227_030_336_386_095_60e-02;
    pub const S5: f64 = 1.840_284_514_073_377_156_52e-03;
    pub const S6: f64 = 3.194_753_265_841_008_676_17e-05;
    pub const R1: f64 = 1.392_005_334_676_210_459_58e+00;
    pub const R2: f64 = 7.219_355_475_671_380_695_25e-01;
    pub const R3: f64 = 1.719_338_656_328_030_789_93e-01;
    pub const R4: f64 = 1.864_591_917_156_529_013_44e-02;
    pub const R5: f64 = 7.779_424_963_818_935_964_34e-04;
    pub const R6: f64 = 7.326_684_307_446_256_361_89e-06;
    pub const W0: f64 = 4.189_385_332_046_727_250_52e-01;
    pub const W1: f64 = 8.333_333_333_333_296_788_49e-02;
    pub const W2: f64 = -2.777_777_777_287_755_364_70e-03;
    pub const W3: f64 = 7.936_505_586_430_195_585_00e-04;
    pub const W4: f64 = -5.951_875_574_503_399_631_35e-04;
    pub const W5: f64 = 8.363_399_189_962_821_391_26e-04;
    pub const W6: f64 = -1.630_929_340_965_752_739_89e-03;
}

const NEAR_A: [f64; 8] = [
    3.387_132_872_796_366_608_0e+0,
    1.331_416_678_917_843_774_5e+2,
    1.971_590_950_306_551_442_7e+3,
    1.373_169_376_550_946_112_5e+4,
    4.592_195_393_154_987_145_7e+4,
    6.726_577_092_700_870_085_3e+4,
    3.343_057_558_358_812_810_5e+4,
    2.509_080_928_730_122_672_7e+3,
];
const NEAR_B: [f64; 8] = [
    1.0,
    4.231_333_070_160_091_125_2e+1,
    6.871_870_074_920_579_083_0e+2,
    5.394_196_021_424_751_107_7e+3,
    2.121_379_430_158_659_586_7e+4,
    3.930_789_580_009_271_061_0e+4,
    2.872_908_573_572_194_267_4e+4,
    5.226_495_278_852_854_561_0e+3,
];
const MID_C: [f64; 8] = [
    1.423_437_110_749_683_577_34e+0,
    4.630_337_846_156_545_295_90e+0,
    5.769_497_221_460_691_405_50e+0,
    3.647_848_324_763_204_605_04e+0,
    1.270_458_252_452_368_382_58e+0,
    2.417_807_251_774_506_117_70e-1,
    2.272_384_498_926_918_458_33e-2,
    7.745_450_142_783_414_076_40e-4,
];
const MID_D: [f64; 8] = [
    1.0,
    2.053_191_626_637_758_821_87e+0,
    1.676_384_830_183_803_849_40e+0,
    6.897_673_349_851_000_045_50e-1,
    1.481_039_764_274_800_745_90e-1,
    1.519_866_656_361_645_719_66e-2,
    5.475_938_084_995_344_946_00e-4,
    1.050_750_071_644_416_843_24e-9,
];
const FAR_E: [f64; 8] = [
    6.657_904_643_501_103_777_20e+0,
    5.463_784_911_164_114_369_90e+0,
    1.784_826_539_917_291_335_80e+0,
    2.965_605_718_285_048_912_30e-1,
    2.653_218_952_657_612_309_30e-2,
    1.242_660_947_388_078_438_60e-3,
    2.711_555_568_743_487_578_15e-5,
    2.010_334_399_292_288_132_65e-7,
];
const FAR_F: [f64; 8] = [
    1.0,
    5.998_322_065_558_879_376_90e-1,
    1.369_298_809_227_358_053_10e-1,
    1.487_536_129_085_061_485_25e-2,
    7.868_691_311_456_132_591_00e-4,
    1.846_318_317_510_054_681_80e-5,
    1.421_511_758_316_445_888_70e-7,
    2.044_263_103_389_939_785_64e-15,
];
