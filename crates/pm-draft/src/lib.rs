//! Projection, hidden-line removal and sections: meshes -> 2D view linework. CONTRACT (T0):
//! signature fixed, body owned by the draft thread.
//!
//! Conventions: third-angle frames (see `frame`), `origin` is the model origin, `cut_loops` are
//! closed polygons without a repeated first point, collinear pieces are merged, visible wins over
//! hidden where lines coincide (a hidden edge directly behind a visible one is reported visible).
use pm_core::glam::{DVec2, DVec3};
use pm_core::{PartMesh, SectionAxis, ViewGeom, ViewKind, ViewSpec};

mod circles;
mod curve;
mod extreme;
mod frame;
mod hlr;
mod merge;
mod section;
mod silhouette;
mod weld;
#[cfg(test)]
mod tests;

use frame::Frame;

type Tri = [DVec3; 3];

/// Project every part into one view (model units). Feature edges + silhouettes, split into
/// visible and hidden; section views cut the meshes and return the cut loops.
pub fn project(parts: &[PartMesh], spec: &ViewSpec) -> ViewGeom {
    let fr = Frame::of(&spec.kind);
    let mut geom = ViewGeom {
        spec: spec.clone(),
        origin: DVec3::ZERO,
        u: fr.u,
        v: fr.v,
        visible: vec![],
        hidden: vec![],
        cut_loops: vec![],
        circles: vec![],
        min: DVec2::ZERO,
        max: DVec2::ZERO,
    };
    // gather world-space data
    let mut part_tris: Vec<Vec<Tri>> = Vec::new();
    let mut edges: Vec<[DVec3; 2]> = Vec::new();
    let (mut lo, mut hi) = (DVec3::splat(f64::MAX), DVec3::splat(f64::MIN));
    for pm in parts {
        let m = &pm.mesh;
        let pos: Vec<DVec3> = m.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
        let mut tris = Vec::with_capacity(m.indices.len() / 3);
        for c in m.indices.chunks_exact(3) {
            let (a, b, c) = (c[0] as usize, c[1] as usize, c[2] as usize);
            if a < pos.len() && b < pos.len() && c < pos.len() {
                tris.push([pos[a], pos[b], pos[c]]);
            }
        }
        for p in &pos {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        for e in &m.edges {
            let a = DVec3::new(e[0][0] as f64, e[0][1] as f64, e[0][2] as f64);
            let b = DVec3::new(e[1][0] as f64, e[1][1] as f64, e[1][2] as f64);
            if a.is_finite() && b.is_finite() && a != b {
                edges.push([a, b]);
            }
        }
        part_tris.push(tris);
    }
    if part_tris.iter().all(|t| t.is_empty()) && edges.is_empty() {
        return geom;
    }
    for e in &edges {
        for p in e {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
    }
    let diag = (hi - lo).length().max(1e-9);
    let min_len = 5e-5 * diag;
    let merge_tol = 1e-4 * diag;

    // sections
    let mut cut_segs: Vec<[DVec3; 2]> = Vec::new();
    let mut skip = None;
    let mut plane_depth = 0.0;
    if let ViewKind::Section { axis, offset, .. } = &spec.kind {
        let ax = match axis {
            SectionAxis::X => 0,
            SectionAxis::Y => 1,
            SectionAxis::Z => 2,
        };
        let delta = 1e-7 * diag;
        let curves = curve::Curves::build(parts);
        part_tris = part_tris.iter().map(|t| section::clip_tris(t, ax, *offset, delta, &curves, &mut cut_segs)).collect();
        edges = edges.into_iter().filter_map(|e| section::clip_edge(e, ax, *offset, delta, &curves)).collect();
        edges.retain(|e| e[0].distance(e[1]) > min_len);
        skip = Some((ax, *offset));
        let mut p = DVec3::ZERO;
        p[ax] = *offset;
        plane_depth = fr.depth(p);
    }
    let loops3 = if skip.is_some() { section::stitch(&cut_segs, 1e-6 * diag) } else { vec![] };
    let loops2: Vec<Vec<DVec2>> = loops3.iter().map(|l| l.iter().map(|&p| fr.p2(p)).collect()).collect();

    // candidate edges: feature edges + silhouettes
    let mut cands: Vec<[DVec3; 2]> = edges.clone();
    // curved faces: silhouette lines sit on the true tangent line, not on the nearest mesh vertices
    let ext = extreme::find(parts, fr.d);
    for t in &part_tris {
        for mut e in silhouette::silhouette_edges(t, fr.d, 1e-6 * diag, skip) {
            for p in e.iter_mut() {
                if let Some(s) = ext.shift.get(&extreme::key(*p)) {
                    *p += *s;
                }
            }
            cands.push(e);
        }
    }

    // occlusion
    let mut occ = hlr::Occluders::build(part_tris.iter().flatten().copied(), &fr, diag);
    let mut visible: Vec<[DVec2; 2]> = Vec::new();
    let mut hidden: Vec<[DVec2; 2]> = Vec::new();
    let cap = !loops2.is_empty();
    for c in &cands {
        let (p0, p1) = (fr.p2(c[0]), fr.p2(c[1]));
        let (z0, z1) = (fr.depth(c[0]), fr.depth(c[1]));
        let len = p0.distance(p1);
        if len < min_len {
            continue;
        }
        let (gap, mn) = (merge_tol / len, min_len / len);
        let iu = hlr::union_intervals(occ.occluded(p0, p1, z0, z1), gap, mn);
        let ic = if cap { hlr::union_intervals(cap_intervals(p0, p1, z0, z1, &loops2, plane_depth, merge_tol, 2e-5 * diag), gap, mn) } else { vec![] };
        let all = hlr::union_intervals(iu.iter().chain(ic.iter()).copied().collect(), gap, mn);
        let at = |t: f64| p0 + (p1 - p0) * t;
        let mut t = 0.0;
        for &(a, b) in &all {
            if (a - t) * len >= min_len {
                visible.push([at(t), at(a)]);
            }
            t = b;
        }
        if (1.0 - t) * len >= min_len {
            visible.push([at(t), at(1.0)]);
        }
        if spec.hidden_lines {
            // hidden = occluded by geometry but not under the cut face
            for &(a, b) in &iu {
                let mut cur = a;
                for &(ca, cb) in &ic {
                    if cb <= cur || ca >= b {
                        continue;
                    }
                    if ca > cur && (ca - cur) * len >= min_len {
                        hidden.push([at(cur), at(ca)]);
                    }
                    cur = cur.max(cb);
                }
                if b > cur && (b - cur) * len >= min_len {
                    hidden.push([at(cur), at(b)]);
                }
            }
        }
    }
    for l in &loops2 {
        for i in 0..l.len() {
            visible.push([l[i], l[(i + 1) % l.len()]]);
        }
    }
    geom.visible = merge::merge_segments(&visible, merge_tol);
    geom.hidden = merge::merge_segments(&hidden, merge_tol);
    drop_shadowed(&mut geom.hidden, &geom.visible, 1e-3 * diag);
    geom.cut_loops = loops2;

    // circles from feature edges + loops
    let mut chain_src = edges;
    for l in &loops3 {
        for i in 0..l.len() {
            chain_src.push([l[i], l[(i + 1) % l.len()]]);
        }
    }
    geom.circles = circles::find_circles(&chain_src, &fr, diag);

    // extents
    let (mut mn, mut mx) = (DVec2::splat(f64::MAX), DVec2::splat(f64::MIN));
    let mut any = false;
    for s in geom.visible.iter().chain(if geom.visible.is_empty() { geom.hidden.iter() } else { [].iter() }) {
        for p in s {
            mn = mn.min(*p);
            mx = mx.max(*p);
            any = true;
        }
    }
    for l in &geom.cut_loops {
        for p in l {
            mn = mn.min(*p);
            mx = mx.max(*p);
            any = true;
        }
    }
    if skip.is_none() {
        for p in &ext.points {
            let q = fr.p2(*p);
            mn = mn.min(q);
            mx = mx.max(q);
            any = true;
        }
    }
    if any {
        geom.min = mn;
        geom.max = mx;
    }
    geom
}

/// Intervals of the segment lying under the cut face (inside the loops, farther than the plane).
#[allow(clippy::too_many_arguments)]
fn cap_intervals(p0: DVec2, p1: DVec2, z0: f64, z1: f64, loops: &[Vec<DVec2>], plane_depth: f64, tol: f64, eps_d: f64) -> Vec<(f64, f64)> {
    let d = p1 - p0;
    let mut ts = vec![0.0, 1.0];
    for l in loops {
        for i in 0..l.len() {
            let (a, b) = (l[i], l[(i + 1) % l.len()]);
            let e = b - a;
            let den = d.perp_dot(e);
            if den.abs() < 1e-300 {
                continue;
            }
            let t = (a - p0).perp_dot(e) / den;
            let s = (a - p0).perp_dot(d) / den;
            if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&s) {
                ts.push(t);
            }
        }
    }
    ts.sort_by(|a, b| a.total_cmp(b));
    let mut out = Vec::new();
    for w in ts.windows(2) {
        if w[1] - w[0] < 1e-12 {
            continue;
        }
        let tm = 0.5 * (w[0] + w[1]);
        let m = p0 + d * tm;
        let zm = z0 + (z1 - z0) * tm;
        if zm <= plane_depth + eps_d {
            continue;
        }
        // even-odd + boundary distance
        let mut inside = false;
        let mut near = false;
        for l in loops {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                if (a.y > m.y) != (b.y > m.y) && m.x < a.x + (m.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                    inside = !inside;
                }
                let e = b - a;
                let t = ((m - a).dot(e) / e.length_squared().max(1e-300)).clamp(0.0, 1.0);
                if m.distance(a + e * t) < tol {
                    near = true;
                }
            }
        }
        if inside || near {
            out.push((w[0], w[1]));
        }
    }
    out
}

fn dist_to_seg(p: DVec2, s: &[DVec2; 2]) -> f64 {
    let e = s[1] - s[0];
    let t = ((p - s[0]).dot(e) / e.length_squared().max(1e-300)).clamp(0.0, 1.0);
    p.distance(s[0] + e * t)
}

/// Visible wins: drop hidden pieces lying within `tol` of one visible segment (tessellation sag
/// puts hidden copies of curved edges a hair under the surface).
fn drop_shadowed(hidden: &mut Vec<[DVec2; 2]>, visible: &[[DVec2; 2]], tol: f64) {
    let boxes: Vec<(DVec2, DVec2)> = visible.iter().map(|s| (s[0].min(s[1]) - DVec2::splat(tol), s[0].max(s[1]) + DVec2::splat(tol))).collect();
    hidden.retain(|h| {
        let pts = [h[0], (h[0] + h[1]) * 0.5, h[1]];
        let (hl, hh) = (h[0].min(h[1]), h[0].max(h[1]));
        !visible.iter().zip(&boxes).any(|(v, (bl, bh))| {
            hh.x >= bl.x && hl.x <= bh.x && hh.y >= bl.y && hl.y <= bh.y && pts.iter().all(|p| dist_to_seg(*p, v) <= tol)
        })
    });
}
