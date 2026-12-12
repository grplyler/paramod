//! Small dense helpers: symmetric 3x3 eigen decomposition (Jacobi) and the QEF solve.
use pm_core::glam::{DMat3, DVec3};

/// Eigenvalues ascending and the matching unit eigenvectors (columns).
pub(crate) fn sym3_eigen(m: DMat3) -> ([f64; 3], [DVec3; 3]) {
    let mut a = m.to_cols_array_2d(); // a[col][row]; symmetric so orientation is moot
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..24 {
        let off = a[0][1].abs() + a[0][2].abs() + a[1][2].abs();
        if off < 1e-15 * (a[0][0].abs() + a[1][1].abs() + a[2][2].abs() + 1e-300) {
            break;
        }
        for (p, q) in [(0usize, 1usize), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1e-300 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let t = if theta == 0.0 { 1.0 } else { t };
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            for k in 0..3 {
                let (akp, akq) = (a[k][p], a[k][q]);
                a[k][p] = c * akp - s * akq;
                a[k][q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for row in v.iter_mut() {
                let (vp, vq) = (row[p], row[q]);
                row[p] = c * vp - s * vq;
                row[q] = s * vp + c * vq;
            }
        }
    }
    let mut idx = [0usize, 1, 2];
    idx.sort_by(|&i, &j| a[i][i].total_cmp(&a[j][j]));
    let vals = [a[idx[0]][idx[0]], a[idx[1]][idx[1]], a[idx[2]][idx[2]]];
    let vec = |c: usize| DVec3::new(v[0][c], v[1][c], v[2][c]);
    (vals, [vec(idx[0]), vec(idx[1]), vec(idx[2])])
}

/// Quadric error accumulator for dual contouring.
#[derive(Default, Clone, Copy)]
pub(crate) struct Qef {
    ata: [f64; 6], // xx xy xz yy yz zz
    atb: DVec3,
    mass: DVec3,
    n: u32,
}

impl Qef {
    pub(crate) fn add(&mut self, p: DVec3, n: DVec3) {
        let a = &mut self.ata;
        a[0] += n.x * n.x;
        a[1] += n.x * n.y;
        a[2] += n.x * n.z;
        a[3] += n.y * n.y;
        a[4] += n.y * n.z;
        a[5] += n.z * n.z;
        self.atb += n * n.dot(p);
        self.mass += p;
        self.n += 1;
    }

    pub(crate) fn count(&self) -> u32 {
        self.n
    }

    pub(crate) fn mass_point(&self) -> DVec3 {
        self.mass / self.n.max(1) as f64
    }

    /// Minimiser biased toward the mass point (truncated pseudo-inverse).
    pub(crate) fn solve(&self, rel_eps: f64) -> DVec3 {
        let c = self.mass_point();
        let a = &self.ata;
        let m = DMat3::from_cols(
            DVec3::new(a[0], a[1], a[2]),
            DVec3::new(a[1], a[3], a[4]),
            DVec3::new(a[2], a[4], a[5]),
        );
        let rhs = self.atb - m * c;
        let (vals, vecs) = sym3_eigen(m);
        let lim = vals[2].abs() * rel_eps;
        let mut x = DVec3::ZERO;
        for k in 0..3 {
            if vals[k].abs() > lim && vals[k].abs() > 1e-12 {
                x += vecs[k] * (vecs[k].dot(rhs) / vals[k]);
            }
        }
        c + x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eigen_diag_and_rotated() {
        let (v, _) = sym3_eigen(DMat3::from_diagonal(DVec3::new(3.0, 1.0, 2.0)));
        assert!((v[0] - 1.0).abs() < 1e-12 && (v[2] - 3.0).abs() < 1e-12);
        let r = DMat3::from_rotation_y(0.4) * DMat3::from_rotation_x(0.7);
        let m = r * DMat3::from_diagonal(DVec3::new(5.0, 0.5, 2.0)) * r.transpose();
        let (v, e) = sym3_eigen(m);
        assert!((v[0] - 0.5).abs() < 1e-9 && (v[1] - 2.0).abs() < 1e-9 && (v[2] - 5.0).abs() < 1e-9);
        for k in 0..3 {
            assert!((m * e[k] - e[k] * v[k]).length() < 1e-9);
        }
    }

    #[test]
    fn qef_corner() {
        let mut q = Qef::default();
        q.add(DVec3::new(1.0, 0.3, 0.2), DVec3::X);
        q.add(DVec3::new(0.2, 1.0, 0.7), DVec3::Y);
        q.add(DVec3::new(0.5, 0.1, 1.0), DVec3::Z);
        assert!((q.solve(0.02) - DVec3::ONE).length() < 1e-9);
    }
}
