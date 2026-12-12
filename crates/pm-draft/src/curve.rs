//! True-surface positions along curved mesh edges. A mesh edge of a curved face is a chord; the
//! surface bulges out past it by the tessellation sag. The two end vertices and their normals
//! define the circular arc the chord stands in for (exactly so for cylinders, cones and spheres),
//! so a point where a plane crosses the edge is moved from the chord onto that arc.
use crate::extreme::{Key, key};
use pm_core::PartMesh;
use pm_core::glam::DVec3;
use std::collections::HashMap;

/// Arc standing in for the chord `a` -> `b` (canonical order, see `Curves::get`).
#[derive(Clone, Copy)]
pub struct Arc {
    a: DVec3,
    b: DVec3,
    na: DVec3,
    nb: DVec3,
    axis: DVec3,
    /// Total turn of the normal along the edge.
    phi: f64,
    /// Signed radius: positive when the normals point away from the arc centre.
    r: f64,
    /// Axial run of the edge (ch . axis).
    axial: f64,
}

impl Arc {
    fn new(a: DVec3, b: DVec3, na: DVec3, nb: DVec3) -> Option<Arc> {
        let (la, lb) = (na.length(), nb.length());
        if la < 0.5 || lb < 0.5 || !(la.is_finite() && lb.is_finite()) {
            return None;
        }
        let (na, nb) = (na / la, nb / lb);
        let phi = na.dot(nb).clamp(-1.0, 1.0).acos();
        if !(1e-4..=1.4).contains(&phi) {
            return None;
        }
        let axis = na.cross(nb);
        let al = axis.length();
        if al < 1e-9 {
            return None;
        }
        let axis = axis / al;
        let ch = b - a;
        let axial = ch.dot(axis);
        let ch_p = ch - axis * axial;
        let t = (nb - na) / (nb - na).length().max(1e-12);
        let c = ch_p.normalize_or_zero().dot(t);
        // the chord must run along the normals' change, else this is not a circular arc
        if c.abs() < 0.99 {
            return None;
        }
        let r = c.signum() * ch_p.length() / (2.0 * (phi / 2.0).sin());
        if !r.is_finite() || r == 0.0 {
            return None;
        }
        Some(Arc { a, b, na, nb, axis, phi, r, axial })
    }

    /// Point at normal angle `psi` in 0..=phi; `at(0)` is `a`, `at(phi)` is `b`.
    fn at(&self, psi: f64) -> DVec3 {
        let n = (self.na * (self.phi - psi).sin() + self.nb * psi.sin()) / self.phi.sin();
        let centre = self.a - self.na * self.r;
        let p = centre + n * self.r + self.axis * (self.axial * psi / self.phi);
        // absorb the small mismatch of a non-circular surface so both ends stay exact
        let end = centre + self.nb * self.r + self.axis * self.axial;
        p + (self.b - end) * (psi / self.phi)
    }

    /// Point of the arc where `f(p) = comp(p) - level` is zero (f has opposite signs at the ends).
    pub fn cross(&self, axis: usize, level: f64) -> DVec3 {
        let f = |psi: f64| self.at(psi)[axis] - level;
        let (mut lo, mut hi) = (0.0, self.phi);
        let flo = f(lo);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if (f(mid) <= 0.0) == (flo <= 0.0) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        self.at(0.5 * (lo + hi))
    }
}

#[derive(Default)]
pub struct Curves {
    map: HashMap<(Key, Key), Arc>,
}

fn v3(a: [f32; 3]) -> DVec3 {
    DVec3::new(a[0] as f64, a[1] as f64, a[2] as f64)
}

fn lex_le(a: DVec3, b: DVec3) -> bool {
    (a.x, a.y, a.z) <= (b.x, b.y, b.z)
}

impl Curves {
    pub fn build(parts: &[PartMesh]) -> Curves {
        let mut map: HashMap<(Key, Key), Arc> = HashMap::new();
        for pm in parts {
            let m = &pm.mesh;
            if m.normals.len() != m.positions.len() {
                continue;
            }
            let n = m.positions.len();
            for c in m.indices.chunks_exact(3) {
                for k in 0..3 {
                    let (ia, ib) = (c[k] as usize, c[(k + 1) % 3] as usize);
                    if ia >= n || ib >= n || ia == ib {
                        continue;
                    }
                    let (mut a, mut b) = (v3(m.positions[ia]), v3(m.positions[ib]));
                    let (mut na, mut nb) = (v3(m.normals[ia]), v3(m.normals[ib]));
                    if !lex_le(a, b) {
                        std::mem::swap(&mut a, &mut b);
                        std::mem::swap(&mut na, &mut nb);
                    }
                    let Some(arc) = Arc::new(a, b, na, nb) else { continue };
                    // a rim edge is seen by a flat cap triangle too: keep the most curved reading
                    let e = map.entry((key(a), key(b))).or_insert(arc);
                    if arc.phi > e.phi {
                        *e = arc;
                    }
                }
            }
        }
        Curves { map }
    }

    /// The arc behind the edge `p`-`q`, where `p` precedes `q` lexicographically.
    pub fn get(&self, p: DVec3, q: DVec3) -> Option<&Arc> {
        if self.map.is_empty() {
            return None;
        }
        self.map.get(&(key(p), key(q)))
    }
}
