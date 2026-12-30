//! Correlation matrices.

/// Pivots at or below this are taken for zero. Entries are at most one, so it
/// is far above what rounding leaves of a singular matrix.
const PIVOT: f64 = 1e-12;

/// The unpivoted lower Cholesky factor, by rows, of a correlation matrix.
///
/// # Errors
/// Says what keeps the matrix from being one: its shape, its diagonal, its
/// symmetry, or no joint law having these correlations.
pub fn cholesky(matrix: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, String> {
    let n = matrix.len();
    if n == 0 || matrix.iter().any(|row| row.len() != n) {
        return Err("A correlation matrix is square.".into());
    }
    for (i, row) in matrix.iter().enumerate() {
        if row[i] != 1.0 {
            let place = i + 1;
            return Err(format!(
                "Entry ({place}, {place}) of a correlation matrix is 1, not {}.",
                row[i]
            ));
        }
        if let Some(j) = (0..i).find(|j| row[*j] != matrix[*j][i]) {
            return Err(format!(
                "A correlation matrix is symmetric, but ({0}, {1}) is {2} and ({1}, {0}) is {3}.",
                i + 1,
                j + 1,
                row[j],
                matrix[j][i]
            ));
        }
    }
    let mut lower: Vec<Vec<f64>> = Vec::with_capacity(n);
    for (i, given) in matrix.iter().enumerate() {
        let mut row = Vec::with_capacity(i + 1);
        for j in 0..=i {
            let mut rest = given[j];
            for k in 0..j {
                let other: f64 = if i == j { row[k] } else { lower[j][k] };
                rest -= row[k] * other;
            }
            if i > j {
                row.push(rest / lower[j][j]);
            } else if rest > PIVOT {
                row.push(rest.sqrt());
            } else {
                return Err("No joint law has these correlations: the matrix is not positive \
                            definite."
                    .into());
            }
        }
        lower.push(row);
    }
    Ok(lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_factor_multiplies_back() {
        let matrix = vec![vec![1.0, 0.6, -0.3], vec![0.6, 1.0, 0.2], vec![-0.3, 0.2, 1.0]];
        let lower = cholesky(&matrix).unwrap();
        for i in 0..3 {
            for j in 0..=i {
                let sum: f64 = (0..=j).map(|k| lower[i][k] * lower[j][k]).sum();
                assert!((sum - matrix[i][j]).abs() < 1e-15);
            }
        }
        assert_eq!(cholesky(&[vec![1.0, 0.6], vec![0.6, 1.0]]).unwrap()[1], [0.6, 0.8]);
    }

    #[test]
    fn what_is_no_correlation_matrix_says_why() {
        let bad = |rows: &[&[f64]], why: &str| {
            let rows: Vec<Vec<f64>> = rows.iter().map(|r| r.to_vec()).collect();
            let found = cholesky(&rows).unwrap_err();
            assert!(found.contains(why), "{found}");
        };
        bad(&[], "square");
        bad(&[&[1.0, 0.5]], "square");
        bad(&[&[1.0, 0.5], &[0.5, 0.9]], "(2, 2)");
        bad(&[&[1.0, 0.5], &[0.4, 1.0]], "symmetric");
        bad(&[&[1.0, 1.0], &[1.0, 1.0]], "positive definite");
        bad(&[&[1.0, 1.5], &[1.5, 1.0]], "positive definite");
        bad(&[&[1.0, f64::NAN], &[f64::NAN, 1.0]], "symmetric");
        // Pairs that cannot hold together, and a rank of two up to rounding.
        bad(&[&[1.0, 0.9, -0.9], &[0.9, 1.0, 0.9], &[-0.9, 0.9, 1.0]], "positive definite");
        bad(&[&[1.0, 0.6, 0.8], &[0.6, 1.0, 0.0], &[0.8, 0.0, 1.0]], "positive definite");
    }
}
