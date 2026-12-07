//! The little complex linear algebra [`crate::modal`] needs, ours (no
//! library): a complex number, the eigen-decomposition of a Hermitian
//! matrix (cyclic Jacobi), the eigenvalues of a small general matrix
//! (shifted QR) and a linear solve (Gaussian elimination, partial
//! pivoting). Sized for matrices of tens of rows, not thousands.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

use echlub_dsp::math;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct C64 {
    pub re: f64,
    pub im: f64,
}

pub const ZERO: C64 = C64 { re: 0.0, im: 0.0 };
pub const ONE: C64 = C64 { re: 1.0, im: 0.0 };

impl C64 {
    pub const fn new(re: f64, im: f64) -> C64 {
        C64 { re, im }
    }
    pub fn from_polar(r: f64, theta: f64) -> C64 {
        let (s, c) = math::sin_cos(theta);
        C64::new(r * c, r * s)
    }
    pub fn conj(self) -> C64 {
        C64::new(self.re, -self.im)
    }
    pub fn norm_sqr(self) -> f64 {
        self.re * self.re + self.im * self.im
    }
    pub fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    pub fn arg(self) -> f64 {
        math::atan2(self.im, self.re)
    }
    pub fn exp(self) -> C64 {
        C64::from_polar(math::exp(self.re), self.im)
    }
    /// Principal logarithm.
    pub fn ln(self) -> C64 {
        C64::new(math::ln(self.abs()), self.arg())
    }
    pub fn scale(self, k: f64) -> C64 {
        C64::new(self.re * k, self.im * k)
    }
    /// Principal square root.
    pub fn sqrt(self) -> C64 {
        let r = self.abs();
        if r == 0.0 {
            return ZERO;
        }
        let re = (0.5 * (r + self.re)).sqrt();
        let im = (0.5 * (r - self.re)).sqrt();
        C64::new(re, if self.im < 0.0 { -im } else { im })
    }
}

impl Add for C64 {
    type Output = C64;
    fn add(self, o: C64) -> C64 {
        C64::new(self.re + o.re, self.im + o.im)
    }
}
impl AddAssign for C64 {
    fn add_assign(&mut self, o: C64) {
        self.re += o.re;
        self.im += o.im;
    }
}
impl Sub for C64 {
    type Output = C64;
    fn sub(self, o: C64) -> C64 {
        C64::new(self.re - o.re, self.im - o.im)
    }
}
impl SubAssign for C64 {
    fn sub_assign(&mut self, o: C64) {
        self.re -= o.re;
        self.im -= o.im;
    }
}
impl Mul for C64 {
    type Output = C64;
    fn mul(self, o: C64) -> C64 {
        C64::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
}
impl Div for C64 {
    type Output = C64;
    fn div(self, o: C64) -> C64 {
        let d = o.norm_sqr();
        C64::new(
            (self.re * o.re + self.im * o.im) / d,
            (self.im * o.re - self.re * o.im) / d,
        )
    }
}
impl Neg for C64 {
    type Output = C64;
    fn neg(self) -> C64 {
        C64::new(-self.re, -self.im)
    }
}

/// Square matrix, row-major: `m[r][c]`.
pub type Mat = Vec<Vec<C64>>;

/// Eigenvalues (descending) and eigenvectors (`vectors[r][j]`, column `j`
/// for value `j`) of a Hermitian matrix.
pub fn hermitian_eigen(mut a: Mat) -> (Vec<f64>, Mat) {
    let n = a.len();
    let mut v: Mat = (0..n)
        .map(|r| (0..n).map(|c| if r == c { ONE } else { ZERO }).collect())
        .collect();
    let scale: f64 = a.iter().flatten().map(|x| x.norm_sqr()).sum::<f64>().sqrt();
    for _sweep in 0..60 {
        let off: f64 = (0..n)
            .flat_map(|r| (0..n).filter(move |&c| c != r).map(move |c| (r, c)))
            .map(|(r, c)| a[r][c].norm_sqr())
            .sum::<f64>()
            .sqrt();
        if off <= 1e-15 * scale || scale == 0.0 {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                let apq = a[p][q];
                let mag = apq.abs();
                if mag <= 1e-300 {
                    continue;
                }
                // Rotate in the (p, q) plane: J = diag(1, e^-i phi) times a
                // real Jacobi rotation, so J^H A J has a zero at (p, q).
                let phase = apq.scale(1.0 / mag); // e^{i phi}
                let app = a[p][p].re;
                let aqq = a[q][q].re;
                let theta = (aqq - app) / (2.0 * mag);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                let jpp = C64::new(c, 0.0);
                let jpq = C64::new(s, 0.0);
                let jqp = phase.conj().scale(-s);
                let jqq = phase.conj().scale(c);
                // A <- A J (columns p and q).
                for row in a.iter_mut() {
                    let (x, y) = (row[p], row[q]);
                    row[p] = x * jpp + y * jqp;
                    row[q] = x * jpq + y * jqq;
                }
                // A <- J^H A (rows p and q).
                let (low, high) = a.split_at_mut(q);
                for (x, y) in low[p].iter_mut().zip(high[0].iter_mut()) {
                    let (u, w) = (*x, *y);
                    *x = jpp.conj() * u + jqp.conj() * w;
                    *y = jpq.conj() * u + jqq.conj() * w;
                }
                a[p][q] = ZERO;
                a[q][p] = ZERO;
                a[p][p] = C64::new(a[p][p].re, 0.0);
                a[q][q] = C64::new(a[q][q].re, 0.0);
                for row in v.iter_mut() {
                    let (x, y) = (row[p], row[q]);
                    row[p] = x * jpp + y * jqp;
                    row[q] = x * jpq + y * jqq;
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| a[j][j].re.total_cmp(&a[i][i].re));
    let values = order.iter().map(|&i| a[i][i].re).collect();
    let vectors = (0..n)
        .map(|r| order.iter().map(|&j| v[r][j]).collect())
        .collect();
    (values, vectors)
}

/// Solve `a x = b` for each column of `b` (`b[r][c]`); `None` when `a` is
/// singular to working precision.
pub fn solve(mut a: Mat, mut b: Mat) -> Option<Mat> {
    let n = a.len();
    let cols = b.first().map_or(0, |r| r.len());
    let scale = a.iter().flatten().map(|x| x.abs()).fold(0.0, f64::max);
    for k in 0..n {
        let piv = (k..n).max_by(|&i, &j| a[i][k].abs().total_cmp(&a[j][k].abs()))?;
        if a[piv][k].abs() <= 1e-14 * scale {
            return None;
        }
        a.swap(k, piv);
        b.swap(k, piv);
        for i in k + 1..n {
            let f = a[i][k] / a[k][k];
            if f == ZERO {
                continue;
            }
            let (top, rest) = a.split_at_mut(i);
            for (x, &v) in rest[0][k..].iter_mut().zip(&top[k][k..]) {
                *x -= f * v;
            }
            let (top, rest) = b.split_at_mut(i);
            for (x, &v) in rest[0].iter_mut().zip(&top[k]) {
                *x -= f * v;
            }
        }
    }
    let mut x = vec![vec![ZERO; cols]; n];
    for i in (0..n).rev() {
        for j in 0..cols {
            let mut s = b[i][j];
            for k in i + 1..n {
                s -= a[i][k] * x[k][j];
            }
            x[i][j] = s / a[i][i];
        }
    }
    Some(x)
}

/// Eigenvalues of a small general complex matrix (shifted QR with
/// deflation). For the handful-of-rows matrices of a matrix pencil.
pub fn eigenvalues(mut a: Mat) -> Vec<C64> {
    let mut out = Vec::new();
    let mut n = a.len();
    let mut iterations = 0;
    while n > 0 {
        if n == 1 {
            out.push(a[0][0]);
            break;
        }
        let last_row: f64 = (0..n - 1).map(|c| a[n - 1][c].abs()).sum();
        let diag = a[n - 1][n - 1].abs() + a[n - 2][n - 2].abs();
        if last_row <= 1e-14 * diag.max(1e-300) || iterations > 300 {
            out.push(a[n - 1][n - 1]);
            n -= 1;
            a.truncate(n);
            a.iter_mut().for_each(|r| r.truncate(n));
            iterations = 0;
            continue;
        }
        iterations += 1;
        // Wilkinson shift: the eigenvalue of the trailing 2x2 nearer its
        // last diagonal entry; an exceptional shift now and then.
        let (p, q, r, s) = (
            a[n - 2][n - 2],
            a[n - 2][n - 1],
            a[n - 1][n - 2],
            a[n - 1][n - 1],
        );
        let half_tr = (p + s).scale(0.5);
        let disc = (half_tr * half_tr - (p * s - q * r)).sqrt();
        let (e1, e2) = (half_tr + disc, half_tr - disc);
        let mut mu = if (e1 - s).abs() < (e2 - s).abs() {
            e1
        } else {
            e2
        };
        if iterations % 11 == 0 {
            mu += C64::new(last_row, 0.0);
        }
        for (i, row) in a.iter_mut().enumerate() {
            row[i] -= mu;
        }
        // QR by modified Gram-Schmidt on the columns: A = Q R.
        let mut qm: Mat = vec![vec![ZERO; n]; n]; // qm[c] = column c of Q
        let mut rm: Mat = vec![vec![ZERO; n]; n];
        for c in 0..n {
            let mut v: Vec<C64> = (0..n).map(|i| a[i][c]).collect();
            for k in 0..c {
                let mut dot = ZERO;
                for i in 0..n {
                    dot += qm[k][i].conj() * v[i];
                }
                rm[k][c] = dot;
                for i in 0..n {
                    v[i] -= qm[k][i] * dot;
                }
            }
            let norm = v.iter().map(|x| x.norm_sqr()).sum::<f64>().sqrt();
            rm[c][c] = C64::new(norm, 0.0);
            qm[c] = if norm > 1e-300 {
                v.iter().map(|x| x.scale(1.0 / norm)).collect()
            } else {
                (0..n).map(|i| if i == c { ONE } else { ZERO }).collect()
            };
        }
        // A <- R Q + mu I.
        for i in 0..n {
            for j in 0..n {
                let mut s = ZERO;
                for k in i..n {
                    s += rm[i][k] * qm[j][k];
                }
                a[i][j] = if i == j { s + mu } else { s };
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(re: f64, im: f64) -> C64 {
        C64::new(re, im)
    }

    #[test]
    fn hermitian_eigen_reconstructs_the_matrix() {
        let a: Mat = vec![
            vec![c(4.0, 0.0), c(1.0, 2.0), c(0.5, -1.0)],
            vec![c(1.0, -2.0), c(3.0, 0.0), c(0.0, 0.7)],
            vec![c(0.5, 1.0), c(0.0, -0.7), c(1.0, 0.0)],
        ];
        let (vals, vecs) = hermitian_eigen(a.clone());
        assert!(vals.windows(2).all(|w| w[0] >= w[1]));
        // A v_j = lambda_j v_j.
        for (j, &lambda) in vals.iter().enumerate() {
            for r in 0..3 {
                let mut av = ZERO;
                for k in 0..3 {
                    av += a[r][k] * vecs[k][j];
                }
                assert!((av - vecs[r][j].scale(lambda)).abs() < 1e-10);
            }
        }
        // Trace is preserved.
        assert!((vals.iter().sum::<f64>() - 8.0).abs() < 1e-10);
    }

    #[test]
    fn eigenvalues_of_a_known_matrix() {
        // Upper triangular after a similarity: values 2, 1+i, -0.5i.
        let d = [c(2.0, 0.0), c(1.0, 1.0), c(0.0, -0.5)];
        let s: Mat = vec![
            vec![c(1.0, 0.0), c(0.3, 0.1), c(0.0, 0.2)],
            vec![c(0.2, 0.0), c(1.0, 0.0), c(0.4, 0.0)],
            vec![c(0.0, 0.1), c(0.1, 0.0), c(1.0, 0.0)],
        ];
        let ident: Mat = (0..3)
            .map(|r| (0..3).map(|k| if r == k { ONE } else { ZERO }).collect())
            .collect();
        let s_inv = solve(s.clone(), ident).unwrap();
        // A = S D S^-1.
        let a: Mat = (0..3)
            .map(|r| {
                (0..3)
                    .map(|k| {
                        let mut x = ZERO;
                        for m in 0..3 {
                            x += s[r][m] * d[m] * s_inv[m][k];
                        }
                        x
                    })
                    .collect()
            })
            .collect();
        let mut got = eigenvalues(a);
        assert_eq!(got.len(), 3);
        for want in d {
            let (i, err) = got
                .iter()
                .enumerate()
                .map(|(i, g)| (i, (*g - want).abs()))
                .min_by(|x, y| x.1.total_cmp(&y.1))
                .unwrap();
            assert!(err < 1e-9, "{want:?}: {err}");
            got.remove(i);
        }
    }

    #[test]
    fn solve_and_singular() {
        let a: Mat = vec![
            vec![c(2.0, 0.0), c(0.0, 1.0)],
            vec![c(1.0, 0.0), c(3.0, 0.0)],
        ];
        let x = solve(a.clone(), vec![vec![c(1.0, 0.0)], vec![c(0.0, 1.0)]]).unwrap();
        for (row, want) in a.iter().zip([c(1.0, 0.0), c(0.0, 1.0)]) {
            let s = row[0] * x[0][0] + row[1] * x[1][0];
            assert!((s - want).abs() < 1e-12);
        }
        let sing: Mat = vec![
            vec![c(1.0, 0.0), c(2.0, 0.0)],
            vec![c(2.0, 0.0), c(4.0, 0.0)],
        ];
        assert!(solve(sing, vec![vec![ONE], vec![ONE]]).is_none());
    }
}
