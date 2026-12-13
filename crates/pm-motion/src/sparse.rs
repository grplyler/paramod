//! Block-sparse Cholesky for the normal equations, one 6x6 block per moving body. The body graph
//! of a mechanism is sparse (an engine is a star of short chains), so a minimum-degree ordering
//! keeps the factor almost fill-free and a solve costs microseconds.
pub type V6 = [f64; 6];
pub type M6 = [[f64; 6]; 6];

pub const Z6: M6 = [[0.0; 6]; 6];

/// Symbolic structure: elimination order and, per node, the later nodes it couples to.
pub struct Sym {
    pub n: usize,
    pub order: Vec<usize>,
    pub pos: Vec<usize>,
    /// Per node: later neighbours (by `pos`), sorted by `pos`.
    pub cols: Vec<Vec<usize>>,
    /// (earlier, later) node pair -> off-diagonal block index, dense n x n (usize::MAX = none).
    idx: Vec<usize>,
    pub n_edges: usize,
}

impl Sym {
    pub fn new(n: usize, pairs: impl IntoIterator<Item = (usize, usize)>) -> Sym {
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (a, b) in pairs {
            if a != b && !adj[a].contains(&b) {
                adj[a].push(b);
                adj[b].push(a);
            }
        }
        let mut alive = vec![true; n];
        let mut order = Vec::with_capacity(n);
        let mut later: Vec<Vec<usize>> = vec![Vec::new(); n];
        for _ in 0..n {
            let v = (0..n).filter(|&i| alive[i]).min_by_key(|&i| adj[i].len()).unwrap();
            alive[v] = false;
            order.push(v);
            let nb = std::mem::take(&mut adj[v]);
            for &a in &nb {
                adj[a].retain(|&x| x != v);
            }
            for (i, &a) in nb.iter().enumerate() {
                for &b in &nb[i + 1..] {
                    if !adj[a].contains(&b) {
                        adj[a].push(b);
                        adj[b].push(a);
                    }
                }
            }
            later[v] = nb;
        }
        let mut pos = vec![0; n];
        for (i, &v) in order.iter().enumerate() {
            pos[v] = i;
        }
        let mut idx = vec![usize::MAX; n * n];
        let mut n_edges = 0;
        for v in 0..n {
            later[v].sort_by_key(|&x| pos[x]);
            for &x in &later[v] {
                idx[v * n + x] = n_edges;
                n_edges += 1;
            }
        }
        Sym { n, order, pos, cols: later, idx, n_edges }
    }

    /// Block index of the (earlier, later) pair.
    #[inline]
    pub fn edge(&self, a: usize, b: usize) -> usize {
        self.idx[a * self.n + b]
    }

    /// Block index for the pair, oriented (earlier, later); `None` on the diagonal.
    #[inline]
    pub fn key(&self, a: usize, b: usize) -> Option<(usize, bool)> {
        if a == b {
            return None;
        }
        if self.pos[a] < self.pos[b] { Some((self.edge(a, b), false)) } else { Some((self.edge(b, a), true)) }
    }
}

/// The assembled symmetric system: diagonal blocks and upper off-diagonal blocks
/// `off[edge(k, i)] = A[k rows, i cols]` with `pos[k] < pos[i]`.
pub struct Blocks {
    pub diag: Vec<M6>,
    pub off: Vec<M6>,
}

impl Blocks {
    pub fn new(sym: &Sym) -> Blocks {
        Blocks { diag: vec![Z6; sym.n], off: vec![Z6; sym.n_edges] }
    }
    pub fn clear(&mut self) {
        self.diag.iter_mut().for_each(|m| *m = Z6);
        self.off.iter_mut().for_each(|m| *m = Z6);
    }
    /// Add `ga gbᵀ` at block (a, b) (and implicitly its transpose).
    #[inline]
    pub fn add_outer(&mut self, sym: &Sym, a: usize, ga: &V6, b: usize, gb: &V6) {
        match sym.key(a, b) {
            None => outer_add(&mut self.diag[a], ga, gb),
            Some((e, false)) => outer_add(&mut self.off[e], ga, gb),
            Some((e, true)) => outer_add(&mut self.off[e], gb, ga),
        }
    }
}

#[inline]
fn outer_add(m: &mut M6, a: &V6, b: &V6) {
    for i in 0..6 {
        if a[i] == 0.0 {
            continue;
        }
        for j in 0..6 {
            m[i][j] += a[i] * b[j];
        }
    }
}

/// Lower Cholesky factor of a 6x6 SPD block.
fn chol6(a: &M6) -> Option<M6> {
    let mut l = Z6;
    for j in 0..6 {
        let mut d = a[j][j];
        for k in 0..j {
            d -= l[j][k] * l[j][k];
        }
        if !(d > 0.0) || !d.is_finite() {
            return None;
        }
        let d = d.sqrt();
        l[j][j] = d;
        for i in j + 1..6 {
            let mut s = a[i][j];
            for k in 0..j {
                s -= l[i][k] * l[j][k];
            }
            l[i][j] = s / d;
        }
    }
    Some(l)
}

/// L^{-1} b
#[inline]
fn fwd(l: &M6, b: &V6) -> V6 {
    let mut y = *b;
    for i in 0..6 {
        let mut s = y[i];
        for k in 0..i {
            s -= l[i][k] * y[k];
        }
        y[i] = s / l[i][i];
    }
    y
}

/// L^{-T} y
#[inline]
fn bwd(l: &M6, b: &V6) -> V6 {
    let mut x = *b;
    for i in (0..6).rev() {
        let mut s = x[i];
        for k in i + 1..6 {
            s -= l[k][i] * x[k];
        }
        x[i] = s / l[i][i];
    }
    x
}

/// The factor A = UᵀU with U's diagonal blocks Lᵀ (stored as L) and off-diagonal blocks U_ki.
pub struct Factor {
    l: Vec<M6>,
    u: Vec<M6>,
}

impl Factor {
    /// Factor `a + lambda * (diag(a) + floor)`; `None` if not positive definite.
    pub fn new(sym: &Sym, a: &Blocks, lambda: f64) -> Option<Factor> {
        let mut diag = a.diag.clone();
        let mut off = a.off.clone();
        let mut maxd: f64 = 0.0;
        for m in &diag {
            for i in 0..6 {
                maxd = maxd.max(m[i][i]);
            }
        }
        let floor = 1e-14 * maxd.max(1e-300);
        for m in diag.iter_mut() {
            for i in 0..6 {
                m[i][i] += lambda * (m[i][i] + floor) + floor * 1e-6;
            }
        }
        let mut l = vec![Z6; sym.n];
        for &k in &sym.order {
            let lk = chol6(&diag[k])?;
            let cols = &sym.cols[k];
            // U_ki = L^{-1} B(k, i), column by column.
            for &i in cols {
                let e = sym.edge(k, i);
                let b = off[e];
                let mut u = Z6;
                for c in 0..6 {
                    let col = [b[0][c], b[1][c], b[2][c], b[3][c], b[4][c], b[5][c]];
                    let y = fwd(&lk, &col);
                    for r in 0..6 {
                        u[r][c] = y[r];
                    }
                }
                off[e] = u;
            }
            // Schur complement: A_ij -= U_kiᵀ U_kj for i before-or-equal j.
            for (ii, &i) in cols.iter().enumerate() {
                let ui = off[sym.edge(k, i)];
                for &j in &cols[ii..] {
                    let uj = off[sym.edge(k, j)];
                    let target = if i == j { &mut diag[i] } else { &mut off[sym.edge(i, j)] };
                    for r in 0..6 {
                        for c in 0..6 {
                            let mut s = 0.0;
                            for t in 0..6 {
                                s += ui[t][r] * uj[t][c];
                            }
                            target[r][c] -= s;
                        }
                    }
                }
            }
            l[k] = lk;
        }
        Some(Factor { l, u: off })
    }

    pub fn solve(&self, sym: &Sym, b: &[V6]) -> Vec<V6> {
        let mut b = b.to_vec();
        let mut y = vec![[0.0; 6]; sym.n];
        for &k in &sym.order {
            y[k] = fwd(&self.l[k], &b[k]);
            for &i in &sym.cols[k] {
                let u = &self.u[sym.edge(k, i)];
                for c in 0..6 {
                    let mut s = 0.0;
                    for r in 0..6 {
                        s += u[r][c] * y[k][r];
                    }
                    b[i][c] -= s;
                }
            }
        }
        let mut x = vec![[0.0; 6]; sym.n];
        for &k in sym.order.iter().rev() {
            let mut t = y[k];
            for &i in &sym.cols[k] {
                let u = &self.u[sym.edge(k, i)];
                for r in 0..6 {
                    let mut s = 0.0;
                    for c in 0..6 {
                        s += u[r][c] * x[i][c];
                    }
                    t[r] -= s;
                }
            }
            x[k] = bwd(&self.l[k], &t);
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solves_a_chain_against_dense() {
        // Random-ish SPD system on a 4-node graph with a cycle (forces fill).
        let pairs = [(0, 1), (1, 2), (2, 3), (3, 0)];
        let sym = Sym::new(4, pairs);
        let mut a = Blocks::new(&sym);
        let mut dense = vec![vec![0.0; 24]; 24];
        let mut seed = 1u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as f64 / (1u64 << 31) as f64) - 0.5
        };
        for _ in 0..40 {
            let (p, q) = pairs[(rnd().abs() * 7.9) as usize % 4];
            let gp: V6 = std::array::from_fn(|_| rnd());
            let gq: V6 = std::array::from_fn(|_| rnd());
            for (x, gx) in [(p, gp), (q, gq)] {
                for (y, gy) in [(p, gp), (q, gq)] {
                    if sym.key(x, y).map_or(true, |(_, t)| !t) {
                        a.add_outer(&sym, x, &gx, y, &gy);
                    }
                    for i in 0..6 {
                        for j in 0..6 {
                            dense[x * 6 + i][y * 6 + j] += gx[i] * gy[j];
                        }
                    }
                }
            }
        }
        for i in 0..24 {
            dense[i][i] += 1.0;
        }
        for m in a.diag.iter_mut() {
            for i in 0..6 {
                m[i][i] += 1.0;
            }
        }
        let rhs: Vec<V6> = (0..4).map(|_| std::array::from_fn(|_| rnd())).collect();
        let f = Factor::new(&sym, &a, 0.0).unwrap();
        let x = f.solve(&sym, &rhs);
        for r in 0..24 {
            let s: f64 = (0..24).map(|c| dense[r][c] * x[c / 6][c % 6]).sum();
            assert!((s - rhs[r / 6][r % 6]).abs() < 1e-9, "row {r}: {s}");
        }
    }
}
