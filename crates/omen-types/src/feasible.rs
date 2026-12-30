//! Whether linear bounds leave any probability weighting, decided exactly.
//!
//! Phase one of the simplex method with Bland's rule, which cannot cycle.

use crate::rational::Rational;

/// `coefficients . w + constant >= 0`, or `== 0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Constraint {
    /// One per weight. Missing trailing entries are zero.
    pub coefficients: Vec<Rational>,
    pub constant: Rational,
    pub equal: bool,
}

/// An exact number left the 128-bit range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overflow;

/// A point `w` of the simplex over `n` weights (`w >= 0`, `sum w = 1`) that
/// meets every constraint, or `None` when there is none.
pub fn feasible(constraints: &[Constraint], n: usize) -> Result<Option<Vec<Rational>>, Overflow> {
    let mut tableau = Tableau::new(constraints, n)?;
    while tableau.step()? {}
    Ok((tableau.cost[tableau.width] == Rational::ZERO).then(|| tableau.point(n)))
}

/// Rows are `[coefficients.., right-hand side]`. Artificial variables start in
/// the basis and never return, so their columns are not stored.
struct Tableau {
    rows: Vec<Vec<Rational>>,
    /// Variable solved by each row. Indexes from `width` on are artificial.
    basis: Vec<usize>,
    /// Reduced costs, then minus the total of the artificial variables.
    cost: Vec<Rational>,
    /// Weights and slacks.
    width: usize,
}

impl Tableau {
    fn new(constraints: &[Constraint], n: usize) -> Result<Tableau, Overflow> {
        let width = n + constraints.iter().filter(|c| !c.equal).count();
        let mut rows = Vec::new();
        let mut slack = n;
        for constraint in constraints {
            let mut row = vec![Rational::ZERO; width + 1];
            for (cell, value) in row.iter_mut().zip(constraint.coefficients.iter().take(n)) {
                *cell = *value;
            }
            if !constraint.equal {
                row[slack] = Rational::ONE.neg();
                slack += 1;
            }
            row[width] = constraint.constant.neg();
            rows.push(row);
        }
        let mut total = vec![Rational::ZERO; width + 1];
        total[..n].fill(Rational::ONE);
        total[width] = Rational::ONE;
        rows.push(total);
        let mut cost = vec![Rational::ZERO; width + 1];
        for row in &mut rows {
            if row[width] < Rational::ZERO {
                row.iter_mut().for_each(|v| *v = v.neg());
            }
            for (sum, value) in cost.iter_mut().zip(row.iter()) {
                *sum = sum.sub(*value).ok_or(Overflow)?;
            }
        }
        let basis = (width..width + rows.len()).collect();
        Ok(Tableau { rows, basis, cost, width })
    }

    /// One pivot. `false` once no column can lower the total.
    fn step(&mut self) -> Result<bool, Overflow> {
        let Some(column) = (0..self.width).find(|j| self.cost[*j] < Rational::ZERO) else {
            return Ok(false);
        };
        let mut best: Option<(Rational, usize, usize)> = None;
        for (index, row) in self.rows.iter().enumerate() {
            if row[column] <= Rational::ZERO {
                continue;
            }
            let ratio = row[self.width].div(row[column]).ok_or(Overflow)?;
            let next = (ratio, self.basis[index], index);
            if best.is_none_or(|b| (next.0, next.1) < (b.0, b.1)) {
                best = Some(next);
            }
        }
        let Some((_, _, leaving)) = best else { return Ok(false) };
        self.pivot(leaving, column)?;
        Ok(true)
    }

    fn pivot(&mut self, leaving: usize, column: usize) -> Result<(), Overflow> {
        let scale = self.rows[leaving][column];
        for value in &mut self.rows[leaving] {
            *value = value.div(scale).ok_or(Overflow)?;
        }
        let solved = self.rows[leaving].clone();
        let others = self.rows.iter_mut().enumerate().filter(|(i, _)| *i != leaving);
        for row in others.map(|(_, row)| row).chain([&mut self.cost]) {
            let factor = row[column];
            if factor == Rational::ZERO {
                continue;
            }
            for (value, by) in row.iter_mut().zip(&solved) {
                *value = by.mul(factor).and_then(|d| value.sub(d)).ok_or(Overflow)?;
            }
        }
        self.basis[leaving] = column;
        Ok(())
    }

    fn point(&self, n: usize) -> Vec<Rational> {
        let mut point = vec![Rational::ZERO; n];
        for (row, variable) in self.rows.iter().zip(&self.basis) {
            if *variable < n {
                point[*variable] = row[self.width];
            }
        }
        point
    }
}

#[cfg(test)]
mod tests {
    use super::{Constraint, feasible};
    use crate::rational::Rational;

    fn r(num: i128, den: i128) -> Rational {
        Rational::new(num, den).unwrap()
    }

    fn at_least(coefficients: &[i128], constant: Rational) -> Constraint {
        let coefficients = coefficients.iter().map(|c| r(*c, 1)).collect();
        Constraint { coefficients, constant, equal: false }
    }

    fn holds(c: &Constraint, w: &[Rational]) -> bool {
        let dot = c.coefficients.iter().zip(w).map(|(c, w)| c.mul(*w).unwrap());
        let value = dot.fold(c.constant, |sum, x| sum.add(x).unwrap());
        if c.equal { value == Rational::ZERO } else { value >= Rational::ZERO }
    }

    fn check(constraints: &[Constraint], n: usize) -> bool {
        let Some(w) = feasible(constraints, n).unwrap() else { return false };
        assert!(w.iter().all(|w| *w >= Rational::ZERO), "{w:?}");
        assert_eq!(w.iter().fold(Rational::ZERO, |s, x| s.add(*x).unwrap()), Rational::ONE);
        assert!(constraints.iter().all(|c| holds(c, &w)), "{w:?}");
        true
    }

    #[test]
    fn finds_a_witness_or_refutes() {
        assert!(check(&[], 3));
        assert!(!check(&[], 0));
        // 3/5 <= w0 <= 4/5
        let low = at_least(&[1, 0], r(-3, 5));
        let high = at_least(&[-1, 0], r(4, 5));
        assert!(check(&[low.clone(), high], 2));
        assert!(!check(&[low, at_least(&[-1, 0], r(1, 2))], 2));
        // A single point, then just past it.
        let third = |constant| Constraint { equal: true, ..at_least(&[1, 0, 0], constant) };
        assert!(check(&[third(r(-1, 3)), at_least(&[0, 1, -1], Rational::ZERO)], 3));
        assert!(!check(&[third(r(-1, 3)), third(r(-1, 2))], 3));
        assert!(!check(&[at_least(&[1, 1], r(-2, 1))], 2));
        assert!(!check(&[at_least(&[0, 0], r(-1, 1))], 2));
    }

    /// Every constraint passes through one vertex, where careless pivoting cycles.
    #[test]
    fn degenerate_vertices_terminate() {
        let ties = [
            at_least(&[1, -1, 0, 0], Rational::ZERO),
            at_least(&[0, 1, -1, 0], Rational::ZERO),
            at_least(&[0, 0, 1, -1], Rational::ZERO),
            at_least(&[-1, 0, 0, 1], Rational::ZERO),
        ];
        assert!(check(&ties, 4));
    }
}
