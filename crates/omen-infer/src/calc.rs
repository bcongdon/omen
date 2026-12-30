//! Weighted sums over rows, exact or binary64 as the root requires.

use omen_diag::{Code, Phase};
use omen_mir::{Binary, Domain};
use omen_types::Rational;
use omen_vm::num::{Mode, Num, arithmetic};
use omen_vm::{Fault, Run};
use std::cmp::Ordering;

/// One number per row, stored without tags.
#[derive(Clone, Debug, PartialEq)]
pub enum Column {
    Exact(Vec<Rational>),
    Real(Vec<f64>),
}

impl Column {
    pub fn new(mode: Mode) -> Column {
        match mode {
            Mode::Exact => Column::Exact(Vec::new()),
            Mode::Sampled => Column::Real(Vec::new()),
        }
    }

    pub fn push(&mut self, value: Num) -> Run<()> {
        match self {
            Column::Exact(all) => all.push(value.exact()?),
            Column::Real(all) => all.push(value.to_f64()),
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        match self {
            Column::Exact(all) => all.len(),
            Column::Real(all) => all.len(),
        }
    }

    pub fn get(&self, row: usize) -> Num {
        match self {
            Column::Exact(all) => Num::Rat(all[row]),
            Column::Real(all) => Num::Real(all[row]),
        }
    }

    pub fn real(&self) -> Vec<f64> {
        match self {
            Column::Exact(all) => all.iter().map(|v| v.to_f64()).collect(),
            Column::Real(all) => all.clone(),
        }
    }
}

/// Binary64 results this close, relative to their size, differ by rounding
/// alone. About 4,000 units in the last place, which covers long sums.
const ROUNDING: f64 = 1.0 / (1u64 << 40) as f64;

/// Whether two binary64 outcomes or scores are the same up to rounding.
pub fn tied(a: f64, b: f64) -> bool {
    (a - b).abs() <= ROUNDING * a.abs().max(b.abs())
}

/// [`Num::order`] with rounding noise ignored. Rationals compare exactly.
pub fn order(a: Num, b: Num) -> Ordering {
    match (a, b) {
        (Num::Rat(a), Num::Rat(b)) => a.cmp(&b),
        _ if tied(a.to_f64(), b.to_f64()) => Ordering::Equal,
        _ => a.order(b),
    }
}

/// Arithmetic in the domain of a root.
#[derive(Clone, Copy)]
pub struct Calc(pub Mode);

impl Calc {
    pub fn zero(self) -> Num {
        self.of(Rational::ZERO)
    }

    pub fn of(self, value: Rational) -> Num {
        match self.0 {
            Mode::Exact => Num::Rat(value),
            Mode::Sampled => Num::Real(value.to_f64()),
        }
    }

    fn op(self, op: Binary, a: Num, b: Num) -> Run<Num> {
        arithmetic(op, a, b, Domain::Open, self.0).map_err(|mut fault| {
            fault.phase = if fault.code == Code::EType { Phase::Vm } else { Phase::Infer };
            fault
        })
    }

    pub fn add(self, a: Num, b: Num) -> Run<Num> {
        self.op(Binary::Add, a, b)
    }

    pub fn sub(self, a: Num, b: Num) -> Run<Num> {
        self.op(Binary::Sub, a, b)
    }

    pub fn mul(self, a: Num, b: Num) -> Run<Num> {
        self.op(Binary::Mul, a, b)
    }

    pub fn div(self, a: Num, b: Num) -> Run<Num> {
        self.op(Binary::Div, a, b)
    }

    /// Weighted mean. Rows add in order, so the result never depends on how
    /// they were scheduled.
    pub fn mean(self, weights: &Column, values: &Column) -> Run<Num> {
        if let (Column::Real(w), Column::Real(y)) = (weights, values) {
            let (mut total, mut sum) = (0.0, 0.0);
            for (w, y) in w.iter().zip(y) {
                total += w;
                sum += w * y;
            }
            return if total > 0.0 { Num::real(sum / total) } else { Err(self.no_support()) };
        }
        let (mut total, mut sum) = (self.zero(), self.zero());
        for row in 0..weights.len() {
            total = self.add(total, weights.get(row))?;
            sum = self.add(sum, self.mul(weights.get(row), values.get(row))?)?;
        }
        if total.order(Num::ZERO).is_gt() { self.div(sum, total) } else { Err(self.no_support()) }
    }

    /// Weighted population variance.
    pub fn variance(self, weights: &Column, values: &Column) -> Run<Num> {
        let mean = self.mean(weights, values)?;
        let mut squares = Column::new(self.0);
        for row in 0..values.len() {
            let off = self.sub(values.get(row), mean)?;
            squares.push(self.mul(off, off)?)?;
        }
        self.mean(weights, &squares)
    }

    pub fn no_support(self) -> Box<Fault> {
        let (message, status) = match self.0 {
            Mode::Exact => ("The observations contradict the model in every world.", "impossible"),
            Mode::Sampled => {
                ("No sampled world agrees with the observations.", "not found by sampling")
            }
        };
        Fault::new(Code::ESupport, Phase::Infer, message).context("support", status)
    }

    /// Mean of the lowest `share` of the law, splitting the atom at the edge.
    pub fn lower_tail(self, weights: &Column, values: &Column, share: Num) -> Run<Num> {
        let mut total = self.zero();
        for row in 0..weights.len() {
            total = self.add(total, weights.get(row))?;
        }
        if total.order(Num::ZERO).is_le() {
            return Err(self.no_support());
        }
        let target = self.mul(share, total)?;
        let (mut left, mut sum) = (target, self.zero());
        for row in sorted(values) {
            let weight = weights.get(row);
            let part = if weight.order(left).is_lt() { weight } else { left };
            sum = self.add(sum, self.mul(part, values.get(row))?)?;
            left = self.sub(left, part)?;
            if left.order(Num::ZERO).is_le() {
                break;
            }
        }
        self.div(sum, target)
    }
}

/// Row numbers by ascending value, ties in row order.
pub fn sorted(values: &Column) -> Vec<usize> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|a, b| values.get(*a).order(values.get(*b)));
    order
}

/// Kish effective sample size.
pub fn effective(weights: &[f64]) -> f64 {
    let (sum, squares) = weights.iter().fold((0.0, 0.0), |(s, q), w| (s + w, q + w * w));
    if squares > 0.0 { sum * sum / squares } else { 0.0 }
}

/// Weighted mean and its standard error, treating rows as independent draws and
/// the weights as self-normalized importance weights.
pub fn mean_error(weights: &[f64], values: &[f64]) -> (f64, Option<f64>) {
    let total: f64 = weights.iter().sum();
    let mean = weights.iter().zip(values).map(|(w, y)| w * y).sum::<f64>() / total;
    let n = values.len() as f64;
    let square: f64 =
        weights.iter().zip(values).map(|(w, y)| (w / total * (y - mean)).powi(2)).sum();
    (mean, (n > 1.0).then(|| (square * n / (n - 1.0)).sqrt()))
}
