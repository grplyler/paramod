//! Hidden-line removal: a uniform grid over the projected triangles; each segment is clipped
//! against every triangle it can touch, and the span where a triangle is nearer is occluded.
use crate::frame::Frame;
use pm_core::glam::{DVec2, DVec3};

struct OccTri {
    n: [DVec2; 3],
    k: [f64; 3],
    da: f64,
    db: f64,
    dc: f64,
}

pub struct Occluders {
    tris: Vec<OccTri>,
    cells: Vec<Vec<u32>>,
    n: usize,
    min: DVec2,
    inv: DVec2,
    stamp: Vec<u32>,
    epoch: u32,
    eps_in: f64,
    eps_d: f64,
}

/// Clip t-range [t0,t1] to where f(t) = f0 + t (f1 - f0) >= 0. False when empty.
fn clip_ge0(f0: f64, f1: f64, t0: &mut f64, t1: &mut f64) -> bool {
    if f0 < 0.0 && f1 < 0.0 {
        return false;
    }
    if f0 < 0.0 {
        *t0 = t0.max(-f0 / (f1 - f0));
    } else if f1 < 0.0 {
        *t1 = t1.min(f0 / (f0 - f1));
    }
    *t0 < *t1
}

impl Occluders {
    /// `diag` is the model size; tolerances scale with it.
    pub fn build(tris: impl Iterator<Item = [DVec3; 3]>, fr: &Frame, diag: f64) -> Occluders {
        let eps_in = 1e-7 * diag;
        let eps_d = 2e-5 * diag;
        let mut out: Vec<OccTri> = Vec::new();
        let mut bb: Vec<(DVec2, DVec2)> = Vec::new();
        for t in tris {
            let mut p = [fr.p2(t[0]), fr.p2(t[1]), fr.p2(t[2])];
            let mut z = [fr.depth(t[0]), fr.depth(t[1]), fr.depth(t[2])];
            let e1 = p[1] - p[0];
            let e2 = p[2] - p[0];
            let det = e1.perp_dot(e2);
            if det.abs() < 1e-10 * diag * diag {
                continue;
            }
            if det < 0.0 {
                p.swap(1, 2);
                z.swap(1, 2);
            }
            let e1 = p[1] - p[0];
            let e2 = p[2] - p[0];
            let det = e1.perp_dot(e2);
            let (dz1, dz2) = (z[1] - z[0], z[2] - z[0]);
            let da = (dz1 * e2.y - dz2 * e1.y) / det;
            let db = (dz2 * e1.x - dz1 * e2.x) / det;
            let dc = z[0] - da * p[0].x - db * p[0].y;
            let mut n = [DVec2::ZERO; 3];
            let mut k = [0.0; 3];
            for i in 0..3 {
                let a = p[i];
                let b = p[(i + 1) % 3];
                let e = b - a;
                let nn = DVec2::new(-e.y, e.x) / e.length();
                n[i] = nn;
                k[i] = -nn.dot(a);
            }
            bb.push((p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2])));
            out.push(OccTri { n, k, da, db, dc });
        }
        let mut min = DVec2::splat(f64::MAX);
        let mut max = DVec2::splat(f64::MIN);
        for (a, b) in &bb {
            min = min.min(*a);
            max = max.max(*b);
        }
        if out.is_empty() {
            min = DVec2::ZERO;
            max = DVec2::ONE;
        }
        let n = ((out.len() as f64).sqrt() * 0.7).clamp(4.0, 200.0) as usize;
        let ext = (max - min).max(DVec2::splat(1e-9));
        let inv = DVec2::new(n as f64 / ext.x, n as f64 / ext.y);
        let mut cells = vec![Vec::new(); n * n];
        for (i, (a, b)) in bb.iter().enumerate() {
            let (x0, y0) = cell_of(*a, min, inv, n);
            let (x1, y1) = cell_of(*b, min, inv, n);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    cells[y * n + x].push(i as u32);
                }
            }
        }
        let stamp = vec![0; out.len()];
        Occluders { tris: out, cells, n, min, inv, stamp, epoch: 0, eps_in, eps_d }
    }

    /// Occluded t-intervals of segment p0-p1 (depths z0, z1), unsorted and unmerged.
    pub fn occluded(&mut self, p0: DVec2, p1: DVec2, z0: f64, z1: f64) -> Vec<(f64, f64)> {
        let mut res = Vec::new();
        if self.tris.is_empty() {
            return res;
        }
        self.epoch = self.epoch.wrapping_add(1);
        let n = self.n;
        let cs = DVec2::new(1.0 / self.inv.x, 1.0 / self.inv.y);
        let (cx0, _) = cell_of(p0.min(p1), self.min, self.inv, n);
        let (cx1, _) = cell_of(p0.max(p1), self.min, self.inv, n);
        let mut cand: Vec<u32> = Vec::new();
        for cx in cx0..=cx1 {
            let xl = self.min.x + cx as f64 * cs.x;
            let xr = xl + cs.x;
            // y range of the segment within this column
            let (mut ya, mut yb) = (p0.y, p1.y);
            let dx = p1.x - p0.x;
            if dx.abs() > 1e-300 {
                let ta = ((xl - p0.x) / dx).clamp(0.0, 1.0);
                let tb = ((xr - p0.x) / dx).clamp(0.0, 1.0);
                ya = p0.y + (p1.y - p0.y) * ta;
                yb = p0.y + (p1.y - p0.y) * tb;
            }
            let ylo = ya.min(yb);
            let yhi = ya.max(yb);
            let r0 = (((ylo - self.min.y) * self.inv.y).floor().max(0.0) as usize).min(n - 1);
            let r1 = (((yhi - self.min.y) * self.inv.y).floor().max(0.0) as usize).min(n - 1);
            for cy in r0..=r1 {
                for &t in &self.cells[cy * n + cx] {
                    if self.stamp[t as usize] != self.epoch {
                        self.stamp[t as usize] = self.epoch;
                        cand.push(t);
                    }
                }
            }
        }
        for t in cand {
            let tr = &self.tris[t as usize];
            let (mut t0, mut t1) = (0.0f64, 1.0f64);
            let mut ok = true;
            for i in 0..3 {
                let f0 = tr.n[i].dot(p0) + tr.k[i] - self.eps_in;
                let f1 = tr.n[i].dot(p1) + tr.k[i] - self.eps_in;
                if !clip_ge0(f0, f1, &mut t0, &mut t1) {
                    ok = false;
                    break;
                }
            }
            if !ok {
                continue;
            }
            let zt0 = tr.da * p0.x + tr.db * p0.y + tr.dc;
            let zt1 = tr.da * p1.x + tr.db * p1.y + tr.dc;
            let g0 = z0 - zt0 - self.eps_d;
            let g1 = z1 - zt1 - self.eps_d;
            if clip_ge0(g0, g1, &mut t0, &mut t1) {
                res.push((t0, t1));
            }
        }
        res
    }
}

fn cell_of(p: DVec2, min: DVec2, inv: DVec2, n: usize) -> (usize, usize) {
    let x = ((p.x - min.x) * inv.x).floor().max(0.0) as usize;
    let y = ((p.y - min.y) * inv.y).floor().max(0.0) as usize;
    (x.min(n - 1), y.min(n - 1))
}

/// Merge intervals, bridging gaps shorter than `gap` (in t), then drop intervals shorter than `min`.
pub fn union_intervals(mut v: Vec<(f64, f64)>, gap: f64, min: f64) -> Vec<(f64, f64)> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a <= l.1 + gap => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out.retain(|&(a, b)| b - a >= min);
    out
}
