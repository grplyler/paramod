//! Face-on circles and arcs from chains of feature edges.
use crate::frame::Frame;
use crate::weld::Welder;
use pm_core::glam::{DVec2, DVec3};
use std::collections::HashSet;

const MAX_TURN: f64 = 50.0 * std::f64::consts::PI / 180.0;
const MIN_TURN: f64 = 0.5 * std::f64::consts::PI / 180.0;

pub fn find_circles(segs: &[[DVec3; 2]], fr: &Frame, diag: f64) -> Vec<(DVec2, f64)> {
    let mut w = Welder::new(1e-6 * diag);
    let mut edges: Vec<(u32, u32)> = Vec::new();
    let mut seen = HashSet::new();
    for s in segs {
        let (a, b) = (w.id(s[0]), w.id(s[1]));
        if a != b && seen.insert((a.min(b), a.max(b))) {
            edges.push((a, b));
        }
    }
    let nv = w.pts.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for (i, &(a, b)) in edges.iter().enumerate() {
        adj[a as usize].push(i);
        adj[b as usize].push(i);
    }
    let other = |e: usize, v: u32| if edges[e].0 == v { edges[e].1 } else { edges[e].0 };
    let mut used = vec![false; edges.len()];
    let mut paths: Vec<Vec<u32>> = Vec::new();
    let walk = |start: u32, first: usize, used: &mut Vec<bool>| -> Vec<u32> {
        let mut path = vec![start];
        let mut e = first;
        let mut cur = start;
        for _ in 0..edges.len() + 1 {
            used[e] = true;
            cur = other(e, cur);
            path.push(cur);
            if cur == start || adj[cur as usize].len() != 2 {
                break;
            }
            let Some(n) = adj[cur as usize].iter().copied().find(|&k| !used[k]) else { break };
            e = n;
        }
        path
    };
    for v in 0..nv as u32 {
        if adj[v as usize].len() != 2 {
            for k in 0..adj[v as usize].len() {
                let e = adj[v as usize][k];
                if !used[e] {
                    paths.push(walk(v, e, &mut used));
                }
            }
        }
    }
    for e in 0..edges.len() {
        if !used[e] {
            paths.push(walk(edges[e].0, e, &mut used));
        }
    }
    let mut found: Vec<(DVec2, f64)> = Vec::new();
    for p in paths {
        let pts: Vec<DVec3> = p.iter().map(|&i| w.pts[i as usize]).collect();
        analyze(&pts, p.first() == p.last(), fr, diag, &mut found);
    }
    // dedupe
    found.sort_by(|a, b| a.0.x.total_cmp(&b.0.x).then(a.0.y.total_cmp(&b.0.y)).then(a.1.total_cmp(&b.1)));
    // the same circle found on several outlines (top and bottom edge, noisy SDF meshes) is one circle
    let mut out: Vec<(DVec2, f64)> = Vec::new();
    let mut count: Vec<f64> = Vec::new();
    for c in found {
        match out.iter().position(|o| o.0.distance(c.0) < 0.2 * o.1.min(c.1) && (o.1 - c.1).abs() < 0.06 * o.1.max(c.1)) {
            Some(k) => {
                let n = count[k];
                out[k] = ((out[k].0 * n + c.0) / (n + 1.0), (out[k].1 * n + c.1) / (n + 1.0));
                count[k] = n + 1.0;
            }
            None => {
                out.push(c);
                count.push(1.0);
            }
        }
    }
    out
}

fn turn(a: DVec2, b: DVec2, c: DVec2) -> f64 {
    let u = b - a;
    let v = c - b;
    u.perp_dot(v).atan2(u.dot(v))
}

/// Turn at `b`, or NaN (never an arc turn) where the two edges differ too much in length: a
/// long straight edge meeting the short facets of a corner arc is a tangent junction, not a facet.
fn facet_turn(a: DVec2, b: DVec2, c: DVec2) -> f64 {
    let (l1, l2) = (a.distance(b), b.distance(c));
    if l1 > 8.0 * l2 || l2 > 8.0 * l1 { f64::NAN } else { turn(a, b, c) }
}

fn ok_turn(t: f64) -> bool {
    t.abs() >= MIN_TURN && t.abs() <= MAX_TURN
}

fn analyze(pts3: &[DVec3], closed: bool, fr: &Frame, diag: f64, out: &mut Vec<(DVec2, f64)>) {
    let mut pts: Vec<DVec3> = pts3.to_vec();
    let cyclic = closed && pts.len() >= 5;
    if cyclic {
        pts.pop();
    }
    let n = pts.len();
    if n < 4 {
        return;
    }
    let q: Vec<DVec2> = pts.iter().map(|&p| fr.p2(p)).collect();
    let z: Vec<f64> = pts.iter().map(|&p| fr.depth(p)).collect();
    // sequence to scan linearly
    let (q, z) = if cyclic {
        let tn: Vec<f64> = (0..n).map(|i| facet_turn(q[(i + n - 1) % n], q[i], q[(i + 1) % n])).collect();
        let all_ok = tn.iter().all(|&t| ok_turn(t)) && tn.iter().all(|t| t.signum() == tn[0].signum());
        if all_ok {
            try_fit(&q, &z, diag, true, out);
            return;
        }
        let b = (0..n).find(|&i| !ok_turn(tn[i])).unwrap_or(0);
        let idx: Vec<usize> = (0..=n).map(|k| (b + k) % n).collect();
        (idx.iter().map(|&i| q[i]).collect::<Vec<_>>(), idx.iter().map(|&i| z[i]).collect::<Vec<_>>())
    } else {
        (q, z)
    };
    let m = q.len();
    let tn: Vec<f64> = (0..m).map(|i| if i == 0 || i + 1 == m { 0.0 } else { facet_turn(q[i - 1], q[i], q[i + 1]) }).collect();
    let mut i = 1;
    while i + 1 < m {
        if !ok_turn(tn[i]) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j + 2 < m && ok_turn(tn[j + 1]) && tn[j + 1].signum() == tn[i].signum() {
            j += 1;
        }
        // vertices i..=j are arc turns; points i-1..=j+1
        let (a, b) = (i - 1, j + 1);
        for (da, db) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            if b < db || a + da + 3 > b - db {
                continue;
            }
            let (sa, sb) = (a + da, b - db);
            let tot: f64 = (sa + 1..sb).map(|k| turn(q[k - 1], q[k], q[k + 1]).abs()).sum();
            if tot < 50.0f64.to_radians() {
                continue;
            }
            if try_fit(&q[sa..=sb], &z[sa..=sb], diag, false, out) {
                break;
            }
        }
        i = j + 1;
    }
}

fn try_fit(q: &[DVec2], z: &[f64], diag: f64, _full: bool, out: &mut Vec<(DVec2, f64)>) -> bool {
    let (zmin, zmax) = z.iter().fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
    if zmax - zmin > 1e-4 * diag {
        return false;
    }
    let nn = q.len() as f64;
    let m = q.iter().fold(DVec2::ZERO, |a, &p| a + p) / nn;
    let (mut sxx, mut sxy, mut syy, mut sx3, mut sy3, mut sr) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for &p in q {
        let (x, y) = (p.x - m.x, p.y - m.y);
        let r2 = x * x + y * y;
        sxx += x * x;
        sxy += x * y;
        syy += y * y;
        sx3 += x * r2;
        sy3 += y * r2;
        sr += r2;
    }
    let det = sxx * syy - sxy * sxy;
    if det.abs() < 1e-18 * (sxx + syy).powi(2).max(1e-300) {
        return false;
    }
    let a = (-sx3 * syy + sy3 * sxy) / det;
    let b = (-sy3 * sxx + sx3 * sxy) / det;
    let c = -sr / nn;
    let r2 = (a * a + b * b) / 4.0 - c;
    if r2 <= 0.0 {
        return false;
    }
    let r = r2.sqrt();
    let ctr = DVec2::new(-a / 2.0, -b / 2.0) + m;
    if r < 1e-4 * diag || r > 10.0 * diag {
        return false;
    }
    // B-rep meshes sit on the circle to 1e-6; SDF meshes only to a few hundredths of a unit
    let tol = 2e-3 * r + 4e-4 * diag;
    if q.iter().any(|&p| (p.distance(ctr) - r).abs() > tol) {
        return false;
    }
    out.push((ctr, r));
    true
}
