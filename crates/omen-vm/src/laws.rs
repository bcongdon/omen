//! Probability laws: validation, quantiles, supports, means and conjugate
//! updates.

use crate::fault::{Fault, Run};
use crate::math;
use crate::num::{self, Mode, Num};
use crate::rng::{self, Stream};
use crate::value::{Dist, Val};
use omen_diag::{Code, Phase};
use omen_mir::{Binary, Domain, Law};
use omen_types::Rational;
use std::sync::Arc;

/// Version of the samplers, part of every descriptor.
const SAMPLER: u8 = 1;
/// The widest integer range whose support is listed.
const WIDEST: u64 = 65_536;
const SIMPLEX_TOLERANCE: f64 = 1e-12;

fn bad(message: &str, parameter: &str) -> Box<Fault> {
    Fault::numeric(message).context("parameter", parameter)
}

fn over_budget() -> Box<Fault> {
    Fault::new(Code::EBudget, Phase::Vm, "An exact number outgrew 128 bits.")
        .context("limit", "2^127")
}

fn number(value: &Val) -> Run<Num> {
    value.number().ok_or_else(|| Fault::internal("a number was expected"))
}

fn items(value: &Val) -> Run<&[Val]> {
    match value {
        Val::List(items) => Ok(items),
        _ => Err(Fault::internal("a list was expected")),
    }
}

fn named(law: Law, args: &[Val]) -> Run<()> {
    let count = match law {
        Law::Uniform01 => 0,
        Law::Bernoulli | Law::Poisson => 1,
        _ => 2,
    };
    if args.len() == count {
        Ok(())
    } else {
        Err(Fault::internal("a law has the wrong number of parameters"))
    }
}

/// The two numeric parameters of a law.
fn pair(args: &[Val]) -> Run<(f64, f64)> {
    Ok((number(&args[0])?.to_f64(), number(&args[1])?.to_f64()))
}

/// The ends of an integer range.
fn range(args: &[Val]) -> Run<(i64, i64)> {
    let end =
        |v: &Val| number(v)?.to_i64().ok_or_else(|| bad("An end is not an integer.", "range"));
    Ok((end(&args[0])?, end(&args[1])?))
}

/// The ends of a law that is uniform over integers.
fn integers(law: Law, args: &[Val]) -> Run<(i64, i64)> {
    if law == Law::WindowStart { Ok((0, last_start(args)?)) } else { range(args) }
}

/// The last start of a window, which is at least zero.
fn last_start(args: &[Val]) -> Run<i64> {
    let length = items(&args[0])?.len() as i64;
    let count = number(&args[1])?.to_i64().unwrap_or(0);
    if count < 1 || count > length {
        let fault = Fault::numeric("A window needs between one item and all of its list.");
        return Err(fault.context("count", count).context("length", length));
    }
    Ok(length - count)
}

/// The outcomes and weights of a `Categorical`.
fn table(args: &[Val]) -> Run<(&[Val], &[Val])> {
    let (outcomes, weights) = (items(&args[0])?, items(&args[1])?);
    if outcomes.len() != weights.len() {
        return Err(bad("Each outcome needs one weight.", "weights"));
    }
    Ok((outcomes, weights))
}

/// The marginal laws of a copula and the factor of its correlations.
fn joint(args: &[Val]) -> Run<(Vec<&Dist>, Vec<Vec<f64>>)> {
    let Val::Product(laws) = &args[0] else {
        return Err(Fault::internal("a tuple of laws was expected"));
    };
    let law = |value: &Val| match value {
        Val::Law(_) => Ok(()),
        _ => Err(Fault::internal("a law was expected")),
    };
    laws.iter().try_for_each(law)?;
    let laws = laws.iter().filter_map(|value| match value {
        Val::Law(law) => Some(&**law),
        _ => None,
    });
    let laws: Vec<&Dist> = laws.collect();
    let row = |row: &Val| items(row)?.iter().map(|v| Ok(number(v)?.to_f64())).collect();
    let rows = items(&args[1])?.iter().map(row).collect::<Run<Vec<Vec<f64>>>>()?;
    if rows.len() != laws.len() {
        let message = "A correlation matrix has one row for each law.";
        return Err(bad(message, "correlations")
            .context("laws", laws.len())
            .context("rows", rows.len()));
    }
    let lower = omen_types::cholesky(&rows).map_err(|why| bad(&why, "correlations"))?;
    Ok((laws, lower))
}

/// The value of a law at a normal score. `false` comes before `true`, so a
/// score raises the chance of `true` as it raises a number.
fn at_score(law: &Dist, score: f64) -> Run<Val> {
    // Far out in a tail the probability rounds to an end, which no law reaches.
    let inside = |p: f64| p.clamp(f64::MIN_POSITIVE, 1.0 - f64::EPSILON / 2.0);
    match law {
        Dist::Named(Law::Bernoulli, _) => quantile(law, inside(math::normal_cdf(-score))),
        _ => quantile(law, inside(math::normal_cdf(score))),
    }
}

/// Refuses weights that are negative or do not sum to one.
fn check_simplex(weights: &[Val]) -> Run<()> {
    let numbers = weights.iter().map(number).collect::<Run<Vec<_>>>()?;
    if numbers.iter().any(|w| w.order(Num::ZERO).is_lt()) {
        return Err(bad("A weight is negative.", "weights"));
    }
    let exact = numbers.iter().all(|w| matches!(w, Num::Rat(_)));
    let unit = if exact {
        let mut total = Rational::ZERO;
        for weight in &numbers {
            total = total.add(weight.exact()?).ok_or_else(over_budget)?;
        }
        total == Rational::ONE
    } else {
        let total: f64 = numbers.iter().map(|w| w.to_f64()).sum();
        (total - 1.0).abs() <= SIMPLEX_TOLERANCE
    };
    if unit { Ok(()) } else { Err(bad("Weights do not sum to one.", "weights")) }
}

/// Weights as a list that sums to one. Binary64 weights within 1e-12 of a unit
/// sum are divided by their total.
pub fn simplex(weights: &[Val], mode: Mode) -> Run<Val> {
    check_simplex(weights)?;
    let numbers = weights.iter().map(number).collect::<Run<Vec<_>>>()?;
    if numbers.iter().all(|w| matches!(w, Num::Rat(_))) {
        return Ok(Val::List(weights.into()));
    }
    if mode == Mode::Exact {
        for weight in &numbers {
            weight.exact()?;
        }
    }
    let total: f64 = numbers.iter().map(|w| w.to_f64()).sum();
    let scaled = numbers.iter().map(|w| Num::real(w.to_f64() / total).map(Val::Num));
    Ok(Val::List(scaled.collect::<Run<Vec<_>>>()?.into()))
}

/// Validates the parameters of a constructor.
pub fn law(law: Law, args: Vec<Val>) -> Run<Val> {
    named(law, &args)?;
    let require = |ok: bool, message: &str, parameter: &str| {
        if ok { Ok(()) } else { Err(bad(message, parameter)) }
    };
    let positive = |value: &Val, parameter: &str| {
        let value = number(value)?;
        require(value.order(Num::ZERO).is_gt(), "A parameter must be positive.", parameter)
    };
    match law {
        Law::Bernoulli => {
            let p = number(&args[0])?;
            let inside = p.order(Num::ZERO).is_ge() && p.order(Num::ONE).is_le();
            require(inside, "A probability lies between zero and one.", "p")?;
        }
        Law::Categorical => {
            let (outcomes, weights) = table(&args)?;
            require(!outcomes.is_empty(), "A law needs an outcome.", "outcomes")?;
            check_simplex(weights)?;
        }
        Law::Uniform01 => {}
        Law::UniformInt => {
            let (a, b) = range(&args)?;
            require(a <= b, "The lower end exceeds the upper end.", "range")?;
        }
        Law::WindowStart => drop(last_start(&args)?),
        Law::GaussianCopula => drop(joint(&args)?),
        Law::Beta => {
            positive(&args[0], "a")?;
            positive(&args[1], "b")?;
        }
        Law::Normal => {
            number(&args[0])?;
            positive(&args[1], "variance")?;
        }
        Law::Gamma => {
            positive(&args[0], "shape")?;
            positive(&args[1], "rate")?;
        }
        Law::Poisson => positive(&args[0], "mean")?,
        Law::Uniform | Law::LogNormal90 => {
            let (low, high) = (number(&args[0])?, number(&args[1])?);
            require(low.order(high).is_lt(), "The range is empty.", "range")?;
            if law == Law::LogNormal90 {
                positive(&args[0], "low")?;
            }
        }
    }
    Ok(Val::Law(Arc::new(Dist::Named(law, args))))
}

/// The location and scale of the logarithm of a `lognormal90`.
fn log_normal(low: f64, high: f64) -> (f64, f64) {
    let (low, high) = (math::ln(low), math::ln(high));
    ((low + high) / 2.0, (high - low) / (2.0 * math::normal_quantile(0.95)))
}

/// Index of the first cumulative mass strictly above `u`, skipping zero masses.
/// Rounding that leaves every sum at or below `u` picks the last positive one.
fn pick(masses: impl Iterator<Item = f64>, u: f64) -> Run<usize> {
    let (mut total, mut last) = (0.0, None);
    for (index, mass) in masses.enumerate() {
        if mass > 0.0 {
            total += mass;
            last = Some(index);
            if total > u {
                return Ok(index);
            }
        }
    }
    last.ok_or_else(|| bad("Every mass is zero.", "weights"))
}

/// [`pick`] with exact running sums where the weights are rationals.
fn pick_weight(weights: &[Val], u: f64) -> Run<usize> {
    // Validate the entire slice before choosing even an early outcome.
    let mut rational = true;
    for weight in weights {
        rational &= matches!(number(weight)?, Num::Rat(_));
    }
    if !rational {
        return pick(weights.iter().map(|w| w.number().expect("validated weight").to_f64()), u);
    }
    let (mut total, mut last) = (Rational::ZERO, None);
    for (index, weight) in weights.iter().enumerate() {
        let weight = number(weight)?.exact()?;
        if weight.signum() > 0 {
            total = total.add(weight).ok_or_else(over_budget)?;
            last = Some(index);
            if total.to_f64() > u {
                return Ok(index);
            }
        }
    }
    last.ok_or_else(|| bad("Every mass is zero.", "weights"))
}

/// The value at this address: the left quantile of its first uniform, and
/// rejection for `UniformInt`. A copula reads one uniform for each component,
/// in the order they are listed.
pub fn draw(dist: &Dist, stream: &Stream) -> Run<Val> {
    match dist {
        Dist::Named(Law::UniformInt, args) => {
            let (a, b) = range(args)?;
            Ok(Val::Num(Num::int(rng::uniform_int(stream, a, b))))
        }
        Dist::Named(Law::WindowStart, args) => {
            Ok(Val::Num(Num::int(rng::uniform_int(stream, 0, last_start(args)?))))
        }
        Dist::Named(Law::GaussianCopula, args) => {
            let (laws, lower) = joint(args)?;
            let normal = |i| math::normal_quantile(stream.uniform(i as u64));
            let normals: Vec<f64> = (0..laws.len()).map(normal).collect();
            let parts = laws.iter().zip(&lower).map(|(law, row)| {
                let score = row.iter().zip(&normals).fold(0.0, |sum, (l, z)| sum + l * z);
                at_score(law, score)
            });
            Ok(Val::Product(parts.collect::<Run<Vec<Val>>>()?.into()))
        }
        _ => quantile(dist, stream.uniform(0)),
    }
}

/// The left quantile at `u` in (0, 1). `Bernoulli` is `u < p`, and `UniformInt`
/// here inverts its distribution function, which is not how [`draw`] reads it.
pub fn quantile(dist: &Dist, u: f64) -> Run<Val> {
    let real = |x: f64| {
        if x.is_finite() {
            Ok(Val::Num(Num::Real(x)))
        } else {
            Err(Fault::numeric("A draw is not finite.").context("operation", "quantile"))
        }
    };
    let (law, args) = match dist {
        Dist::Particles { values, weights, .. } => {
            let index = pick(weights.iter().copied(), u)?;
            return real(values[index]);
        }
        Dist::Named(law, args) => (*law, args),
    };
    match law {
        Law::Bernoulli => Ok(Val::Bool(u < number(&args[0])?.to_f64())),
        Law::Categorical => {
            let (outcomes, weights) = table(args)?;
            Ok(outcomes[pick_weight(weights, u)?].clone())
        }
        Law::GaussianCopula => {
            let message = "A joint law has no single quantile.";
            Err(Fault::new(Code::EType, Phase::Vm, message).context("law", "GaussianCopula"))
        }
        Law::Uniform01 => real(u),
        Law::UniformInt | Law::WindowStart => {
            let (a, b) = integers(law, args)?;
            let count = (i128::from(b) - i128::from(a) + 1) as f64;
            let offset = (u * count).floor() as i128;
            let value = (i128::from(a) + offset).min(i128::from(b)) as i64;
            Ok(Val::Num(Num::int(value)))
        }
        Law::Beta => {
            let (a, b) = pair(args)?;
            real(math::beta_quantile(a, b, u)?)
        }
        Law::Normal => {
            let (mean, variance) = pair(args)?;
            real(mean + variance.sqrt() * math::normal_quantile(u))
        }
        Law::Gamma => {
            let (shape, rate) = pair(args)?;
            real(math::gamma_quantile(shape, rate, u)?)
        }
        Law::Poisson => {
            let mean = number(&args[0])?.to_f64();
            Ok(Val::Num(Num::int(math::poisson_quantile(mean, u)?)))
        }
        Law::Uniform => {
            let (low, high) = pair(args)?;
            // Rounding must not step over the end that the checker relied on.
            real((low + u * (high - low)).min(high))
        }
        Law::LogNormal90 => {
            let (low, high) = pair(args)?;
            let (location, scale) = log_normal(low, high);
            real(math::exp(location + scale * math::normal_quantile(u)))
        }
    }
}

/// Outcomes with their exact masses, without those of mass zero.
pub type Support = Vec<(Val, Rational)>;

/// The finite support of a named law, or `None` where it is continuous or
/// infinite. Binary64 masses are not exact and are refused.
pub fn support(dist: &Dist) -> Run<Option<Support>> {
    let Dist::Named(law, args) = dist else { return Ok(None) };
    let mut support = match law {
        Law::Bernoulli => {
            let p = number(&args[0])?.exact()?;
            let q = Rational::ONE.sub(p).ok_or_else(over_budget)?;
            vec![(Val::Bool(false), q), (Val::Bool(true), p)]
        }
        Law::Categorical => {
            let (outcomes, weights) = table(args)?;
            let exact = |(v, w): (&Val, &Val)| Ok((v.clone(), number(w)?.exact()?));
            outcomes.iter().zip(weights).map(exact).collect::<Run<Vec<_>>>()?
        }
        Law::UniformInt | Law::WindowStart => {
            let (a, b) = integers(*law, args)?;
            let span = a.abs_diff(b);
            if span >= WIDEST {
                return Err(Fault::new(Code::EBudget, Phase::Vm, "An integer range is too wide.")
                    .context("limit", WIDEST)
                    .context("usage", u128::from(span) + 1));
            }
            let mass = Rational::new(1, i128::from(span) + 1).ok_or_else(over_budget)?;
            (a..=b).map(|v| (Val::Num(Num::int(v)), mass)).collect()
        }
        _ => return Ok(None),
    };
    support.retain(|(_, mass)| *mass != Rational::ZERO);
    Ok(Some(support))
}

/// Values with their masses as numbers, for a law of few values, in no order.
/// `None` where the law is continuous, infinite or has more than `most` values.
pub fn masses(dist: &Dist, most: u64) -> Run<Option<Vec<(Val, f64)>>> {
    let Dist::Named(law, args) = dist else { return Ok(None) };
    Ok(match law {
        Law::Categorical => {
            let (outcomes, weights) = table(args)?;
            let row = |(v, w): (&Val, &Val)| Ok((v.clone(), number(w)?.to_f64()));
            Some(outcomes.iter().zip(weights).map(row).collect::<Run<_>>()?)
        }
        Law::UniformInt | Law::WindowStart => {
            let (a, b) = integers(*law, args)?;
            let span = a.abs_diff(b);
            let mass = 1.0 / (span as f64 + 1.0);
            (span < most).then(|| (a..=b).map(|v| (Val::Num(Num::int(v)), mass)).collect())
        }
        _ => None,
    })
}

/// Appends bytes that tell a value from every other: a tag, then parts that are
/// fixed in width or counted. Law parameters in [`descriptor`] use them too.
///
/// Returns false for a value whose bytes do not identify it, which therefore
/// must not be part of a cache key.
pub fn encode(value: &Val, out: &mut Vec<u8>) -> bool {
    fn count(len: usize, out: &mut Vec<u8>) {
        out.extend_from_slice(&(len as u64).to_le_bytes());
    }
    fn text(text: &str, out: &mut Vec<u8>) {
        count(text.len(), out);
        out.extend_from_slice(text.as_bytes());
    }
    fn list(tag: u8, items: &[Val], out: &mut Vec<u8>) -> bool {
        out.push(tag);
        count(items.len(), out);
        items.iter().all(|item| encode(item, out))
    }
    fn optional(value: Option<&Val>, out: &mut Vec<u8>) -> bool {
        out.push(u8::from(value.is_some()));
        value.is_none_or(|value| encode(value, out))
    }
    match value {
        Val::Unit => out.push(0),
        Val::Bool(value) => out.extend([1, u8::from(*value)]),
        Val::Num(Num::Rat(value)) => {
            out.push(2);
            out.extend_from_slice(&value.numerator().to_le_bytes());
            out.extend_from_slice(&value.denominator().to_le_bytes());
        }
        Val::Num(Num::Real(value)) => {
            out.push(3);
            // Negative zero is the same parameter as zero.
            out.extend_from_slice(&(value + 0.0).to_bits().to_le_bytes());
        }
        Val::Date(day) => {
            out.push(4);
            out.extend_from_slice(&day.to_le_bytes());
        }
        Val::Str(value) => {
            out.push(5);
            text(value, out);
        }
        Val::Variant(tag, args) => {
            out.push(6);
            out.extend_from_slice(&tag.to_le_bytes());
            return list(7, args.as_deref().unwrap_or_default(), out);
        }
        Val::Product(items) => return list(8, items, out),
        Val::List(items) => return list(9, items, out),
        Val::Law(law) => {
            out.push(12);
            descriptor(law, out);
        }
        Val::Event(timing, day) => {
            out.extend([13, *timing as u8]);
            out.extend_from_slice(&day.to_le_bytes());
        }
        Val::By(parts) => {
            out.push(14);
            let bound = encode(&parts.0, out);
            return optional(parts.1.as_ref(), out) && bound;
        }
        Val::Series(versions) => {
            out.push(15);
            count(versions.len(), out);
            let mut known = true;
            for version in versions.iter() {
                text(&version.id, out);
                for number in [version.event, version.available, version.revision] {
                    out.extend_from_slice(&number.to_le_bytes());
                }
                known &= optional(version.value.as_ref(), out);
            }
            return known;
        }
        Val::Strata(items) => return list(16, items, out),
        Val::Table(items) => return list(17, items, out),
        Val::Opaque(_) => {
            out.push(18);
            return false;
        }
    }
    true
}

/// Canonical bytes of a law: family, sampler version and parameters, or the
/// digest of a fit.
pub fn descriptor(dist: &Dist, out: &mut Vec<u8>) {
    match dist {
        Dist::Named(law, args) => {
            let family = match law {
                Law::Bernoulli => 1,
                Law::Categorical => 2,
                Law::Beta => 3,
                Law::Uniform01 => 4,
                Law::UniformInt => 5,
                Law::Normal => 6,
                Law::Gamma => 7,
                Law::Poisson => 8,
                Law::Uniform => 9,
                Law::LogNormal90 => 10,
                // 11 is a fit.
                Law::WindowStart => 12,
                Law::GaussianCopula => 13,
            };
            out.extend([family, SAMPLER]);
            args.iter().for_each(|arg| {
                encode(arg, out);
            });
        }
        Dist::Particles { digest, .. } => {
            out.extend([11, SAMPLER]);
            out.extend_from_slice(digest);
        }
    }
}

fn op(op: Binary, a: Num, b: Num, mode: Mode) -> Run<Num> {
    num::arithmetic(op, a, b, Domain::Open, mode)
}

/// The sum of `value * weight`.
fn dot(values: &[Val], weights: &[Val], mode: Mode) -> Run<Num> {
    let mut total = Num::ZERO;
    for (value, weight) in values.iter().zip(weights) {
        let term = op(Binary::Mul, number(value)?, number(weight)?, mode)?;
        total = op(Binary::Add, total, term, mode)?;
    }
    // A sampled mean is binary64 even where every input was a literal.
    if mode == Mode::Sampled { Num::real(total.to_f64()) } else { Ok(total) }
}

/// The analytic mean of a numeric law.
pub fn mean(dist: &Dist, mode: Mode) -> Run<Num> {
    let (law, args) = match dist {
        Dist::Particles { values, weights, .. } => {
            if mode == Mode::Exact {
                return Num::Real(0.0).exact().map(Num::Rat);
            }
            return Num::real(values.iter().zip(weights.iter()).map(|(v, w)| v * w).sum());
        }
        Dist::Named(law, args) => (*law, args),
    };
    let two = Num::int(2);
    let half = |a: Num, b: Num| op(Binary::Div, op(Binary::Add, a, b, mode)?, two, mode);
    let ratio = |a: Num, b: Num| op(Binary::Div, a, b, mode);
    let result = match law {
        Law::Bernoulli | Law::GaussianCopula => {
            return Err(Fault::internal("a law without a mean"));
        }
        Law::Categorical => {
            let (outcomes, weights) = table(args)?;
            return dot(outcomes, weights, mode);
        }
        Law::Beta => {
            let (a, b) = (number(&args[0])?, number(&args[1])?);
            ratio(a, op(Binary::Add, a, b, mode)?)?
        }
        Law::Uniform01 => ratio(Num::ONE, two)?,
        Law::UniformInt | Law::Uniform => half(number(&args[0])?, number(&args[1])?)?,
        Law::WindowStart => half(Num::ZERO, Num::int(last_start(args)?))?,
        Law::Normal | Law::Poisson => number(&args[0])?,
        Law::Gamma => ratio(number(&args[0])?, number(&args[1])?)?,
        Law::LogNormal90 => {
            if mode == Mode::Exact {
                Num::Real(0.0).exact()?;
            }
            let (low, high) = pair(args)?;
            let (location, scale) = log_normal(low, high);
            Num::real(math::exp(location + scale * scale / 2.0))?
        }
    };
    match mode {
        Mode::Exact => result.exact().map(Num::Rat),
        Mode::Sampled => Num::real(result.to_f64()),
    }
}

/// `ln p(observation | parameter)`. An impossible observation gives minus
/// infinity, which is a weight of zero.
pub fn log_likelihood(
    family: Law,
    parameter: f64,
    variance: Option<f64>,
    observation: &Val,
) -> Run<f64> {
    let count = || match observation.number().and_then(Num::to_i64) {
        Some(x) if x >= 0 => Ok(x),
        _ => Err(bad("A count is a nonnegative integer.", "observation")),
    };
    match family {
        Law::Bernoulli => {
            let Val::Bool(success) = observation else {
                return Err(Fault::internal("a Bernoulli observation is a Boolean"));
            };
            if !(0.0..=1.0).contains(&parameter) {
                return Err(bad("A probability lies between zero and one.", "p"));
            }
            Ok(if *success { math::ln(parameter) } else { math::ln_1p(-parameter) })
        }
        Law::Poisson => {
            let x = count()?;
            if !(parameter >= 0.0 && parameter.is_finite()) {
                return Err(bad("A rate is nonnegative.", "mean"));
            }
            if parameter == 0.0 {
                return Ok(if x == 0 { 0.0 } else { f64::NEG_INFINITY });
            }
            let x = x as f64;
            Ok(x * math::ln(parameter) - parameter - math::ln_gamma(x + 1.0))
        }
        Law::Normal => {
            let variance = known(variance)?;
            let x = number(observation)?.to_f64();
            Ok(log_density(x, parameter, variance))
        }
        _ => Err(Fault::internal("not a likelihood")),
    }
}

fn known(variance: Option<f64>) -> Run<f64> {
    variance
        .filter(|v| *v > 0.0 && v.is_finite())
        .ok_or_else(|| bad("A variance must be positive.", "variance"))
}

fn log_density(x: f64, mean: f64, variance: f64) -> f64 {
    let d = x - mean;
    -0.5 * (math::ln(2.0 * std::f64::consts::PI * variance) + d * d / variance)
}

/// The number of successes, or the total count.
fn total(family: Law, log: &[Val]) -> Run<i64> {
    let mut sum = 0i64;
    for observation in log {
        let x = match (family, observation) {
            (Law::Bernoulli, Val::Bool(success)) => i64::from(*success),
            (Law::Poisson, value) => number(value)?
                .to_i64()
                .filter(|x| *x >= 0)
                .ok_or_else(|| bad("A count is a nonnegative integer.", "observation"))?,
            _ => return Err(Fault::internal("unexpected observation")),
        };
        sum = sum.checked_add(x).ok_or_else(|| bad("Counts overflow.", "observation"))?;
    }
    Ok(sum)
}

fn impossible() -> Box<Fault> {
    Fault::new(Code::ESupport, Phase::Infer, "The log has zero probability under the prior.")
}

/// Terms `ln w + ln p(log | x)` for each outcome of a categorical prior.
fn log_joint(args: &[Val], family: Law, variance: Option<f64>, log: &[Val]) -> Run<Vec<f64>> {
    let (outcomes, weights) = table(args)?;
    let mut terms = Vec::with_capacity(outcomes.len());
    for (outcome, weight) in outcomes.iter().zip(weights) {
        let mut term = math::ln(number(weight)?.to_f64());
        // A zero weight stays zero whatever the outcome means.
        if term > f64::NEG_INFINITY {
            let parameter = number(outcome)?.to_f64();
            for observation in log {
                term += log_likelihood(family, parameter, variance, observation)?;
            }
        }
        terms.push(term);
    }
    Ok(terms)
}

/// `ln Σ e^t` with the largest term factored out.
fn log_sum_exp(terms: &[f64]) -> f64 {
    let top = terms.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if top == f64::NEG_INFINITY {
        return top;
    }
    top + math::ln(terms.iter().map(|t| math::exp(t - top)).sum())
}

/// `base` to a nonnegative power.
fn power(base: Rational, mut exponent: i64) -> Run<Rational> {
    if base == Rational::ZERO || base == Rational::ONE {
        return Ok(if exponent == 0 { Rational::ONE } else { base });
    }
    let (mut result, mut square) = (Rational::ONE, base);
    loop {
        if exponent & 1 == 1 {
            result = result.mul(square).ok_or_else(over_budget)?;
        }
        exponent >>= 1;
        if exponent == 0 {
            return Ok(result);
        }
        square = square.mul(square).ok_or_else(over_budget)?;
    }
}

/// Exact Bayes over a finite prior with Bernoulli data.
fn exact_weights(args: &[Val], log: &[Val]) -> Run<Vec<Val>> {
    let (outcomes, weights) = table(args)?;
    let successes = total(Law::Bernoulli, log)?;
    let failures = log.len() as i64 - successes;
    let mut joint = Vec::with_capacity(outcomes.len());
    let mut evidence = Rational::ZERO;
    for (outcome, weight) in outcomes.iter().zip(weights) {
        let mut mass = number(weight)?.exact()?;
        if mass != Rational::ZERO {
            let p = number(outcome)?.exact()?;
            if p.signum() < 0 || p > Rational::ONE {
                return Err(bad("A probability lies between zero and one.", "p"));
            }
            let q = Rational::ONE.sub(p).ok_or_else(over_budget)?;
            let likelihood =
                power(p, successes)?.mul(power(q, failures)?).ok_or_else(over_budget)?;
            mass = mass.mul(likelihood).ok_or_else(over_budget)?;
        }
        evidence = evidence.add(mass).ok_or_else(over_budget)?;
        joint.push(mass);
    }
    if evidence == Rational::ZERO {
        return Err(impossible());
    }
    let posterior = |mass: Rational| mass.div(evidence).ok_or_else(over_budget);
    joint.into_iter().map(|m| Ok(Val::Num(Num::Rat(posterior(m)?)))).collect()
}

fn sampled_weights(args: &[Val], family: Law, variance: Option<f64>, log: &[Val]) -> Run<Vec<Val>> {
    let terms = log_joint(args, family, variance, log)?;
    let evidence = log_sum_exp(&terms);
    if evidence == f64::NEG_INFINITY {
        return Err(impossible());
    }
    terms.iter().map(|t| Num::real(math::exp(t - evidence)).map(Val::Num)).collect()
}

/// The posterior in closed form, or `None` where there is none. Observations
/// are bare values: Booleans or numbers.
pub fn update(
    prior: &Dist,
    family: Law,
    variance: Option<Num>,
    log: &[Val],
    mode: Mode,
) -> Run<Option<Dist>> {
    if log.is_empty() {
        return Ok(Some(prior.clone()));
    }
    let Dist::Named(law, args) = prior else { return Ok(None) };
    let likelihood = matches!(family, Law::Bernoulli | Law::Poisson | Law::Normal);
    if !likelihood {
        return Ok(None);
    }
    let count = i64::try_from(log.len()).map_err(|_| bad("The log is too long.", "log"))?;
    let posterior = match (law, family) {
        (Law::Beta, Law::Bernoulli) => {
            let successes = total(family, log)?;
            let a = op(Binary::Add, number(&args[0])?, Num::int(successes), mode)?;
            let b = op(Binary::Add, number(&args[1])?, Num::int(count - successes), mode)?;
            vec![Val::Num(a), Val::Num(b)]
        }
        (Law::Gamma, Law::Poisson) => {
            let shape = op(Binary::Add, number(&args[0])?, Num::int(total(family, log)?), mode)?;
            let rate = op(Binary::Add, number(&args[1])?, Num::int(count), mode)?;
            vec![Val::Num(shape), Val::Num(rate)]
        }
        (Law::Normal, Law::Normal) => {
            let noise = variance.ok_or_else(|| bad("A variance must be positive.", "variance"))?;
            known(Some(noise.to_f64()))?;
            let (m, v) = (number(&args[0])?, number(&args[1])?);
            let mut sum = Num::ZERO;
            for observation in log {
                sum = op(Binary::Add, sum, number(observation)?, mode)?;
            }
            let precision = op(
                Binary::Add,
                op(Binary::Div, Num::ONE, v, mode)?,
                op(Binary::Div, Num::int(count), noise, mode)?,
                mode,
            )?;
            let weighted = op(
                Binary::Add,
                op(Binary::Div, m, v, mode)?,
                op(Binary::Div, sum, noise, mode)?,
                mode,
            )?;
            let variance = op(Binary::Div, Num::ONE, precision, mode)?;
            let mean = op(Binary::Mul, variance, weighted, mode)?;
            vec![Val::Num(mean), Val::Num(variance)]
        }
        (Law::Categorical, _) => {
            let outcomes = table(args)?.0;
            if !outcomes.iter().all(|o| o.number().is_some()) {
                return Ok(None);
            }
            let noise = variance.map(Num::to_f64);
            let weights = match (mode, family) {
                (Mode::Exact, Law::Bernoulli) => exact_weights(args, log)?,
                (Mode::Exact, _) => return Ok(None),
                (Mode::Sampled, _) => sampled_weights(args, family, noise, log)?,
            };
            vec![args[0].clone(), Val::List(weights.into())]
        }
        _ => return Ok(None),
    };
    Ok(Some(Dist::Named(*law, posterior)))
}

/// `ln p(log)` under the prior, for the conjugate and categorical cases.
pub fn log_evidence(
    prior: &Dist,
    family: Law,
    variance: Option<f64>,
    log: &[Val],
) -> Run<Option<f64>> {
    if log.is_empty() {
        return Ok(Some(0.0));
    }
    let Dist::Named(law, args) = prior else { return Ok(None) };
    let count = log.len() as f64;
    let evidence = match (law, family) {
        (Law::Beta, Law::Bernoulli) => {
            let (a, b) = pair(args)?;
            let s = total(family, log)? as f64;
            math::ln_beta(a + s, b + count - s) - math::ln_beta(a, b)
        }
        (Law::Gamma, Law::Poisson) => {
            let (a, b) = pair(args)?;
            let s = total(family, log)? as f64;
            let mut evidence = a * math::ln(b) - math::ln_gamma(a) + math::ln_gamma(a + s)
                - (a + s) * math::ln(b + count);
            for observation in log {
                evidence -= math::ln_gamma(number(observation)?.to_f64() + 1.0);
            }
            evidence
        }
        (Law::Normal, Law::Normal) => {
            // Each observation is predicted from those before it.
            let noise = known(variance)?;
            let (mut m, mut v) = pair(args)?;
            let mut evidence = 0.0;
            for observation in log {
                let x = number(observation)?.to_f64();
                evidence += log_density(x, m, v + noise);
                let gain = v / (v + noise);
                m += gain * (x - m);
                v *= noise / (v + noise);
            }
            evidence
        }
        (Law::Categorical, Law::Bernoulli | Law::Poisson | Law::Normal) => {
            if !table(args)?.0.iter().all(|o| o.number().is_some()) {
                return Ok(None);
            }
            let evidence = log_sum_exp(&log_joint(args, family, variance, log)?);
            if evidence == f64::NEG_INFINITY {
                return Err(impossible());
            }
            evidence
        }
        _ => return Ok(None),
    };
    if evidence.is_finite() {
        Ok(Some(evidence))
    } else {
        Err(Fault::numeric("The evidence is not finite.").context("operation", "log evidence"))
    }
}
