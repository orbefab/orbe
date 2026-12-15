//! Small dense matrices, k by k and row-major. Plus, minus, times and divide only, each sum taken
//! in one fixed order, so every target rounds them alike.

/// `out = a b`.
pub(super) fn mul(k: usize, a: &[f64], b: &[f64], out: &mut [f64]) {
    for i in 0..k {
        for j in 0..k {
            let mut sum = 0.0;
            for l in 0..k {
                sum += a[i * k + l] * b[l * k + j];
            }
            out[i * k + j] = sum;
        }
    }
}

/// `out = a v`.
pub(super) fn apply(k: usize, a: &[f64], v: &[f64], out: &mut [f64]) {
    for (row, out) in a.chunks_exact(k).zip(out.iter_mut()) {
        *out = dot(row, v);
    }
}

/// `out = a^T v`.
pub(super) fn apply_transposed(k: usize, a: &[f64], v: &[f64], out: &mut [f64]) {
    for (j, out) in out.iter_mut().enumerate() {
        let mut sum = 0.0;
        for (i, &v) in v.iter().enumerate() {
            sum += a[i * k + j] * v;
        }
        *out = sum;
    }
}

pub(super) fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut sum = 0.0;
    for (a, b) in a.iter().zip(b) {
        sum += a * b;
    }
    sum
}

pub(super) fn identity(k: usize) -> Vec<f64> {
    let mut out = vec![0.0; k * k];
    for i in 0..k {
        out[i * k + i] = 1.0;
    }
    out
}

/// The largest row sum of absolute values.
pub(super) fn norm(k: usize, a: &[f64]) -> f64 {
    a.chunks_exact(k)
        .map(|row| row.iter().map(|v| v.abs()).sum::<f64>())
        .fold(0.0, f64::max)
}

/// An LU factorization with partial pivoting. The pivot of each column is its largest entry
/// in magnitude, the first of any tie.
pub(crate) struct Lu {
    k: usize,
    lu: Vec<f64>,
    rows: Vec<usize>,
}

impl Lu {
    /// `None` when a pivot is zero or any entry is not finite.
    pub(crate) fn new(k: usize, a: &[f64]) -> Option<Lu> {
        let mut lu = a.to_vec();
        let mut rows: Vec<usize> = (0..k).collect();
        for col in 0..k {
            let mut pivot = col;
            for row in col + 1..k {
                if lu[row * k + col].abs() > lu[pivot * k + col].abs() {
                    pivot = row;
                }
            }
            let p = lu[pivot * k + col];
            if p == 0.0 || !p.is_finite() {
                return None;
            }
            if pivot != col {
                for j in 0..k {
                    lu.swap(pivot * k + j, col * k + j);
                }
                rows.swap(pivot, col);
            }
            for row in col + 1..k {
                let factor = lu[row * k + col] / p;
                lu[row * k + col] = factor;
                for j in col + 1..k {
                    lu[row * k + j] -= factor * lu[col * k + j];
                }
            }
        }
        lu.iter()
            .all(|v| v.is_finite())
            .then_some(Lu { k, lu, rows })
    }

    /// Solves `a x = b` in place of `b`.
    pub(crate) fn solve(&self, b: &mut [f64]) {
        let k = self.k;
        let mut x: Vec<f64> = self.rows.iter().map(|&row| b[row]).collect();
        for i in 0..k {
            let (done, rest) = x.split_at_mut(i);
            let mut sum = rest[0];
            for (l, x) in self.lu[i * k..i * k + i].iter().zip(done.iter()) {
                sum -= l * x;
            }
            rest[0] = sum;
        }
        for i in (0..k).rev() {
            let (head, done) = x.split_at_mut(i + 1);
            let mut sum = head[i];
            for (u, x) in self.lu[i * k + i + 1..(i + 1) * k].iter().zip(done.iter()) {
                sum -= u * x;
            }
            head[i] = sum / self.lu[i * k + i];
        }
        b.copy_from_slice(&x);
    }

    /// `a^-1 m`, column by column.
    pub(crate) fn solve_matrix(&self, m: &[f64]) -> Vec<f64> {
        let k = self.k;
        let mut out = vec![0.0; k * k];
        let mut column = vec![0.0; k];
        for j in 0..k {
            for (i, c) in column.iter_mut().enumerate() {
                *c = m[i * k + j];
            }
            self.solve(&mut column);
            for (i, c) in column.iter().enumerate() {
                out[i * k + j] = *c;
            }
        }
        out
    }
}
