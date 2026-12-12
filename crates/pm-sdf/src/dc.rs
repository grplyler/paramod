//! Dual contouring on a sparse grid. An octree over blocks of `B`^3 cells prunes space far from the
//! surface (bounded depth); surviving blocks are sampled densely, each surface cell gets one QEF
//! vertex (sharp edges/corners preserved), and each sign-changing grid edge emits one quad. All
//! leaf cells have the same size, so the output is watertight by construction.
use crate::linalg::Qef;
use crate::sdf::Node;
use pm_core::glam::DVec3;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

pub(crate) const B: i64 = 8;
const S: usize = (B + 1) as usize; // samples per block axis

#[derive(Default)]
pub(crate) struct Fx(u64);
impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
    fn write(&mut self, b: &[u8]) {
        for x in b {
            self.write_u64(*x as u64);
        }
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}
pub(crate) type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

#[inline]
pub(crate) fn key(i: i64, j: i64, k: i64) -> u64 {
    const M: u64 = (1 << 21) - 1;
    (i as u64 & M) | ((j as u64 & M) << 21) | ((k as u64 & M) << 42)
}

/// Corner bit layout: bit0 = +x, bit1 = +y, bit2 = +z.
const EDGES: [(usize, usize); 12] = [
    (0, 1), (2, 3), (4, 5), (6, 7), // x
    (0, 2), (1, 3), (4, 6), (5, 7), // y
    (0, 4), (1, 5), (2, 6), (3, 7), // z
];

pub(crate) struct Grid<'a> {
    pub node: &'a Node,
    pub origin: DVec3,
    pub h: f64,
    pub dims: [i64; 3],
}

pub(crate) struct Raw {
    pub positions: Vec<DVec3>,
    pub tris: Vec<[u32; 3]>,
}

fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(16);
    if n <= 1 || items.len() < 8 {
        return items.iter().map(&f).collect();
    }
    let chunk = items.len().div_ceil(n * 4);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let chunks: Vec<&[T]> = items.chunks(chunk).collect();
    let slots: Vec<std::sync::Mutex<Option<Vec<R>>>> = (0..chunks.len()).map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| loop {
                let c = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if c >= chunks.len() {
                    break;
                }
                let r: Vec<R> = chunks[c].iter().map(&f).collect();
                *slots[c].lock().unwrap() = Some(r);
            });
        }
    });
    slots.into_iter().flat_map(|s| s.into_inner().unwrap().unwrap_or_default()).collect()
}

impl Grid<'_> {
    #[inline]
    fn pos(&self, i: i64, j: i64, k: i64) -> DVec3 {
        self.origin + DVec3::new(i as f64 * self.h, j as f64 * self.h, k as f64 * self.h)
    }

    /// Leaf blocks (lower corner in cell indices) that may contain surface.
    pub(crate) fn blocks(&self) -> Vec<[i64; 3]> {
        let n = self.dims.iter().copied().max().unwrap_or(1).max(1);
        let mut size = B;
        while size < n {
            size *= 2;
        }
        let mut out = Vec::new();
        self.collect([0, 0, 0], size, &mut out);
        out
    }

    fn collect(&self, lo: [i64; 3], size: i64, out: &mut Vec<[i64; 3]>) {
        if (0..3).any(|a| lo[a] >= self.dims[a]) {
            return;
        }
        let half = size as f64 * 0.5;
        let c = self.origin + DVec3::new(lo[0] as f64 + half, lo[1] as f64 + half, lo[2] as f64 + half) * self.h;
        let r = half * self.h * 3f64.sqrt();
        if self.node.eval(c).abs() > r * 1.25 + self.h {
            return;
        }
        if size <= B {
            out.push(lo);
            return;
        }
        let s = size / 2;
        for k in 0..8 {
            self.collect([lo[0] + (k & 1) * s, lo[1] + ((k >> 1) & 1) * s, lo[2] + ((k >> 2) & 1) * s], s, out);
        }
    }

    fn sample_block(&self, b: &[i64; 3]) -> Vec<f64> {
        let mut v = Vec::with_capacity(S * S * S);
        for k in 0..S as i64 {
            for j in 0..S as i64 {
                for i in 0..S as i64 {
                    v.push(self.node.eval(self.pos(b[0] + i, b[1] + j, b[2] + k)));
                }
            }
        }
        v
    }

    fn grad(&self, p: DVec3) -> DVec3 {
        let e = self.h * 1e-3;
        let k0 = DVec3::new(1.0, -1.0, -1.0);
        let k1 = DVec3::new(-1.0, -1.0, 1.0);
        let k2 = DVec3::new(-1.0, 1.0, -1.0);
        let k3 = DVec3::new(1.0, 1.0, 1.0);
        let g = k0 * self.node.eval(p + k0 * e)
            + k1 * self.node.eval(p + k1 * e)
            + k2 * self.node.eval(p + k2 * e)
            + k3 * self.node.eval(p + k3 * e);
        g.normalize_or_zero()
    }

    /// Zero crossing between a (value da) and b (value db) of opposite sign.
    fn crossing(&self, a: DVec3, b: DVec3, da: f64, db: f64) -> DVec3 {
        let (mut a, mut b, mut da, mut db) = (a, b, da, db);
        let mut p = a + (b - a) * (da / (da - db));
        for _ in 0..4 {
            let dp = self.node.eval(p);
            if dp.abs() < self.h * 1e-6 {
                break;
            }
            if (dp < 0.0) == (da < 0.0) {
                a = p;
                da = dp;
            } else {
                b = p;
                db = dp;
            }
            let t = (da / (da - db)).clamp(0.05, 0.95);
            p = a + (b - a) * t;
        }
        p
    }

    /// QEF vertices of the surface cells inside block `b`.
    fn block_vertices(&self, b: &[i64; 3], v: &[f64]) -> Vec<(u64, DVec3)> {
        let at = |i: usize, j: usize, k: usize| v[i + S * (j + S * k)];
        let mut out = Vec::new();
        for k in 0..B as usize {
            for j in 0..B as usize {
                for i in 0..B as usize {
                    let mut d = [0.0; 8];
                    let mut mask = 0u8;
                    for c in 0..8 {
                        d[c] = at(i + (c & 1), j + ((c >> 1) & 1), k + ((c >> 2) & 1));
                        if d[c] < 0.0 {
                            mask |= 1 << c;
                        }
                    }
                    if mask == 0 || mask == 0xff {
                        continue;
                    }
                    let (gi, gj, gk) = (b[0] + i as i64, b[1] + j as i64, b[2] + k as i64);
                    let lo = self.pos(gi, gj, gk);
                    let corner = |c: usize| lo + DVec3::new((c & 1) as f64, ((c >> 1) & 1) as f64, ((c >> 2) & 1) as f64) * self.h;
                    let mut q = Qef::default();
                    for &(e0, e1) in &EDGES {
                        if (d[e0] < 0.0) != (d[e1] < 0.0) {
                            let p = self.crossing(corner(e0), corner(e1), d[e0], d[e1]);
                            let n = self.grad(p);
                            if n != DVec3::ZERO {
                                q.add(p, n);
                            }
                        }
                    }
                    let hi = lo + DVec3::splat(self.h);
                    let x = if q.count() == 0 {
                        lo + DVec3::splat(0.5 * self.h)
                    } else {
                        let x = q.solve(0.02);
                        if x.is_finite() { x.clamp(lo, hi) } else { q.mass_point() }
                    };
                    out.push((key(gi, gj, gk), x));
                }
            }
        }
        out
    }

    pub(crate) fn contour(&self, blocks: &[[i64; 3]]) -> Raw {
        let samples: Vec<Vec<f64>> = par_map(blocks, |b| self.sample_block(b));
        let idx: Vec<usize> = (0..blocks.len()).collect();
        let verts: Vec<Vec<(u64, DVec3)>> = par_map(&idx, |&n| self.block_vertices(&blocks[n], &samples[n]));
        let mut cell: FxMap<u64, u32> = FxMap::default();
        let mut positions = Vec::new();
        for (key, p) in verts.into_iter().flatten() {
            cell.entry(key).or_insert_with(|| {
                positions.push(p);
                (positions.len() - 1) as u32
            });
        }
        let tris: Vec<Vec<[u32; 3]>> = par_map(&idx, |&n| self.block_quads(&blocks[n], &samples[n], &cell, &positions));
        Raw { positions, tris: tris.into_iter().flatten().collect() }
    }

    fn block_quads(&self, b: &[i64; 3], v: &[f64], cell: &FxMap<u64, u32>, pos: &[DVec3]) -> Vec<[u32; 3]> {
        let at = |i: usize, j: usize, k: usize| v[i + S * (j + S * k)];
        let mut out = Vec::new();
        for k in 0..B as usize {
            for j in 0..B as usize {
                for i in 0..B as usize {
                    let d0 = at(i, j, k);
                    let l = [i, j, k];
                    for axis in 0..3 {
                        let mut e = l;
                        e[axis] += 1;
                        let d1 = at(e[0], e[1], e[2]);
                        if (d0 < 0.0) == (d1 < 0.0) {
                            continue;
                        }
                        let g = [b[0] + i as i64, b[1] + j as i64, b[2] + k as i64];
                        let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
                        let mut ids = [0u32; 4];
                        let mut ok = true;
                        for (n, (du, dw)) in [(1, 1), (0, 1), (0, 0), (1, 0)].into_iter().enumerate() {
                            let mut c = g;
                            c[u] -= du;
                            c[w] -= dw;
                            match cell.get(&key(c[0], c[1], c[2])) {
                                Some(&id) => ids[n] = id,
                                None => ok = false,
                            }
                        }
                        if !ok {
                            continue;
                        }
                        if d0 >= 0.0 {
                            ids.reverse();
                        }
                        self.emit_quad(ids, pos, &mut out);
                    }
                }
            }
        }
        out
    }

    fn emit_quad(&self, q: [u32; 4], pos: &[DVec3], out: &mut Vec<[u32; 3]>) {
        let p = q.map(|i| pos[i as usize]);
        let tn = |a: usize, b: usize, c: usize| (p[b] - p[a]).cross(p[c] - p[a]);
        let (a1, a2) = (tn(0, 1, 2), tn(0, 2, 3));
        let (b1, b2) = (tn(0, 1, 3), tn(1, 2, 3));
        let fold = |x: DVec3, y: DVec3| x.normalize_or_zero().dot(y.normalize_or_zero());
        let (fa, fb) = (fold(a1, a2), fold(b1, b2));
        let use_a = if fa > 0.996 && fb > 0.996 {
            (p[0] - p[2]).length_squared() <= (p[1] - p[3]).length_squared()
        } else {
            // Pick the split whose triangles agree with the field's normals at their centroids.
            let score = |n: DVec3, c: DVec3| {
                let g = self.grad(c);
                n.normalize_or_zero().dot(g)
            };
            let sa = score(a1, (p[0] + p[1] + p[2]) / 3.0) + score(a2, (p[0] + p[2] + p[3]) / 3.0);
            let sb = score(b1, (p[0] + p[1] + p[3]) / 3.0) + score(b2, (p[1] + p[2] + p[3]) / 3.0);
            sa >= sb
        };
        if use_a {
            out.push([q[0], q[1], q[2]]);
            out.push([q[0], q[2], q[3]]);
        } else {
            out.push([q[0], q[1], q[3]]);
            out.push([q[1], q[2], q[3]]);
        }
    }
}
