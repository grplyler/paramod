//! True silhouette extremes of curved faces. A tessellated cylinder only has vertices at fixed
//! angles, so its tangent extreme (the real width) falls between them. Vertex normals tell where
//! the surface turns edge-on to the view; the circular arc through the edge's end points and
//! normals gives that point exactly (for circles, cylinders and other circular sections).
use pm_core::PartMesh;
use pm_core::glam::DVec3;
use std::collections::HashMap;

pub type Key = [u64; 3];

pub fn key(p: DVec3) -> Key {
    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
}

#[derive(Default)]
pub struct Extremes {
    /// True silhouette points (3D, on the surface).
    pub points: Vec<DVec3>,
    /// Vertex -> in-plane move onto the true silhouette (applied to silhouette edge ends).
    pub shift: HashMap<Key, DVec3>,
}

fn v3(a: [f32; 3]) -> DVec3 {
    DVec3::new(a[0] as f64, a[1] as f64, a[2] as f64)
}

pub fn find(parts: &[PartMesh], d: DVec3) -> Extremes {
    let mut out = Extremes::default();
    let mut seen: std::collections::HashSet<(Key, Key)> = Default::default();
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
                let (a, b) = (v3(m.positions[ia]), v3(m.positions[ib]));
                let (na, nb) = (v3(m.normals[ia]), v3(m.normals[ib]));
                let (ka, kb) = (key(a), key(b));
                if !seen.insert((ka.min(kb), ka.max(kb))) {
                    continue;
                }
                edge(a, b, na, nb, d, &mut out);
            }
        }
    }
    out
}

fn edge(a: DVec3, b: DVec3, na: DVec3, nb: DVec3, d: DVec3, out: &mut Extremes) {
    let (la, lb) = (na.length(), nb.length());
    if la < 0.5 || lb < 0.5 || !(la.is_finite() && lb.is_finite()) {
        return;
    }
    let (na, nb) = (na / la, nb / lb);
    let (sa, sb) = (na.dot(d), nb.dot(d));
    // strictly opposite signs: the silhouette crosses this edge (zero means the vertex is already on it)
    if sa * sb >= 0.0 || sa.abs() < 1e-9 || sb.abs() < 1e-9 {
        return;
    }
    let phi = na.dot(nb).clamp(-1.0, 1.0).acos();
    if phi < 1e-4 || phi > 1.4 {
        return;
    }
    let axis = na.cross(nb);
    let al = axis.length();
    if al < 1e-9 {
        return;
    }
    let axis = axis / al;
    let ch = b - a;
    let ch_p = ch - axis * ch.dot(axis);
    let r = ch_p.length() / (2.0 * (phi / 2.0).sin());
    // outward normals: a = c + r na, b = c + r nb, so the chord runs along nb - na
    let t = (nb - na) / (nb - na).length().max(1e-12);
    if r <= 0.0 || !r.is_finite() || ch_p.normalize_or_zero().dot(t) < 0.95 {
        return;
    }
    // n(psi) = (sin(phi-psi) na + sin(psi) nb) / sin(phi); n.d = 0 gives tan(psi) = sa sin(phi) / (sa cos(phi) - sb)
    let psi0 = (sa * phi.sin()).atan2(sa * phi.cos() - sb);
    let Some(psi) = [psi0, psi0 + std::f64::consts::PI, psi0 - std::f64::consts::PI].into_iter().find(|p| (0.0..=phi).contains(p)) else {
        return;
    };
    let nps = (na * (phi - psi).sin() + nb * psi.sin()) / phi.sin();
    let centre = a - na * r;
    let inplane = centre + nps * r;
    let axial = ch.dot(axis) * (psi / phi);
    let p = inplane + axis * axial;
    if !p.is_finite() {
        return;
    }
    out.points.push(p);
    // in-plane displacement of each end onto the true silhouette
    let sh = |v: DVec3| {
        let dd = p - v;
        dd - axis * dd.dot(axis)
    };
    for (v, _) in [(a, 0), (b, 1)] {
        let e = out.shift.entry(key(v)).or_insert(DVec3::ZERO);
        let cand = sh(v);
        if e.length_squared() == 0.0 || cand.length_squared() < e.length_squared() {
            *e = cand;
        }
    }
}
