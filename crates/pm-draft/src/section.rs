//! Clipping meshes by an axis plane and stitching the cut into closed loops.
use crate::curve::Curves;
use crate::weld::Welder;
use pm_core::glam::DVec3;
use std::cmp::Ordering;

type Tri = [DVec3; 3];

fn comp(p: DVec3, axis: usize) -> f64 {
    p[axis]
}

fn lex(a: DVec3, b: DVec3) -> Ordering {
    a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z))
}

/// Intersection of edge a-b with the plane, computed from canonically ordered endpoints so two
/// triangles sharing the edge get bit-identical points.
fn cross_point(a: DVec3, b: DVec3, axis: usize, offset: f64, delta: f64, cv: &Curves) -> DVec3 {
    let (p, q) = if lex(a, b) == Ordering::Greater { (b, a) } else { (a, b) };
    // a chord of a curved face: the surface crosses the plane on the true arc, not the chord
    if let Some(arc) = cv.get(p, q) {
        let mut r = arc.cross(axis, offset + delta);
        r[axis] = offset;
        return r;
    }
    let cp = comp(p, axis) - offset - delta;
    let cq = comp(q, axis) - offset - delta;
    let t = if cp == cq { 0.0 } else { cp / (cp - cq) };
    let mut r = p + (q - p) * t;
    r[axis] = offset;
    r
}

/// Keep the half-space `p[axis] <= offset`. Returns clipped triangles; cut segments are pushed
/// to `cut`.
pub fn clip_tris(tris: &[Tri], axis: usize, offset: f64, delta: f64, cv: &Curves, cut: &mut Vec<[DVec3; 2]>) -> Vec<Tri> {
    let mut out = Vec::with_capacity(tris.len());
    for t in tris {
        let c: [f64; 3] = std::array::from_fn(|i| comp(t[i], axis) - offset - delta);
        let inside: [bool; 3] = std::array::from_fn(|i| c[i] <= 0.0);
        let n_in = inside.iter().filter(|&&b| b).count();
        if n_in == 3 {
            out.push(*t);
            continue;
        }
        if n_in == 0 {
            continue;
        }
        // Sutherland-Hodgman on one plane, remembering the two crossing points.
        let mut poly: Vec<DVec3> = Vec::with_capacity(4);
        let mut xs: Vec<DVec3> = Vec::with_capacity(2);
        for i in 0..3 {
            let j = (i + 1) % 3;
            if inside[i] {
                poly.push(t[i]);
            }
            if inside[i] != inside[j] {
                let x = cross_point(t[i], t[j], axis, offset, delta, cv);
                poly.push(x);
                xs.push(x);
            }
        }
        for k in 1..poly.len().saturating_sub(1) {
            out.push([poly[0], poly[k], poly[k + 1]]);
        }
        if xs.len() == 2 {
            cut.push([xs[0], xs[1]]);
        }
    }
    out
}

/// Clip a segment to `p[axis] <= offset`.
pub fn clip_edge(s: [DVec3; 2], axis: usize, offset: f64, delta: f64, cv: &Curves) -> Option<[DVec3; 2]> {
    let c0 = comp(s[0], axis) - offset - delta;
    let c1 = comp(s[1], axis) - offset - delta;
    match (c0 <= 0.0, c1 <= 0.0) {
        (true, true) => Some(s),
        (false, false) => None,
        (true, false) => Some([s[0], cross_point(s[0], s[1], axis, offset, delta, cv)]),
        (false, true) => Some([cross_point(s[0], s[1], axis, offset, delta, cv), s[1]]),
    }
}

/// Chain segments into closed loops (open chains are dropped). Collinear vertices are removed.
pub fn stitch(cut: &[[DVec3; 2]], tol: f64) -> Vec<Vec<DVec3>> {
    let mut w = Welder::new(tol);
    let mut segs: Vec<(u32, u32)> = Vec::new();
    for s in cut {
        let (a, b) = (w.id(s[0]), w.id(s[1]));
        if a != b {
            segs.push((a, b));
        }
    }
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); w.pts.len()];
    for (i, &(a, b)) in segs.iter().enumerate() {
        adj[a as usize].push(i);
        adj[b as usize].push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut loops = Vec::new();
    for s0 in 0..segs.len() {
        if used[s0] {
            continue;
        }
        used[s0] = true;
        let start = segs[s0].0;
        let mut cur = segs[s0].1;
        let mut path = vec![start];
        let mut closed = false;
        for _ in 0..segs.len() + 1 {
            path.push(cur);
            if cur == start {
                closed = true;
                break;
            }
            let next = adj[cur as usize].iter().copied().find(|&k| !used[k]);
            let Some(k) = next else { break };
            used[k] = true;
            cur = if segs[k].0 == cur { segs[k].1 } else { segs[k].0 };
        }
        if closed && path.len() >= 4 {
            path.pop();
            let pts: Vec<DVec3> = path.iter().map(|&i| w.pts[i as usize]).collect();
            let pts = simplify(pts, tol * 10.0);
            if pts.len() >= 3 {
                loops.push(pts);
            }
        }
    }
    loops
}

fn simplify(mut pts: Vec<DVec3>, tol: f64) -> Vec<DVec3> {
    loop {
        let n = pts.len();
        if n < 4 {
            return pts;
        }
        let mut removed = false;
        let mut i = 0;
        while i < pts.len() && pts.len() > 3 {
            let n = pts.len();
            let (a, b, c) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
            let ac = c - a;
            let l = ac.length();
            let dist = if l < 1e-300 { b.distance(a) } else { ac.cross(b - a).length() / l };
            if dist <= tol {
                pts.remove(i);
                removed = true;
            } else {
                i += 1;
            }
        }
        if !removed {
            return pts;
        }
    }
}
