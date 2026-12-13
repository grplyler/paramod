//! Constraint model: rigid-body poses as unknowns, joints/couplings/drivers as residual rows with
//! analytic Jacobians, and a damped Gauss-Newton (Levenberg-Marquardt) solve on the block-sparse
//! normal equations.
//!
//! Each moving body has a pose (R, p): a point at `x0` as built is at `R x0 + p`. Rotations are
//! unit quaternions updated multiplicatively, `R <- exp(dθ) R`, so there is no singular
//! parametrisation; the six unknowns per step are `[dp, dθ]` in world axes.
use crate::MotionError;
use crate::sparse::{Blocks, Factor, Sym, V6};
use pm_core::glam::{DAffine3, DMat3, DQuat, DVec3};
use pm_core::{JointKind, Mechanism, MotionFrame};
use std::f64::consts::{PI, TAU};

pub(crate) struct JointF {
    pub name: String,
    pub kind: JointKind,
    pub a: usize,
    pub b: usize,
    pub o: DVec3,
    pub u: DVec3,
    pub v: DVec3,
    pub w: DVec3,
    pub limits: Option<(f64, f64)>,
}

pub(crate) struct CouplingF {
    pub driver: usize,
    pub driven: usize,
    pub ratio: f64,
    pub offset: f64,
}

pub(crate) struct Model {
    pub nb: usize,
    /// Body -> unknown slot (`None` for the ground).
    pub slot: Vec<Option<usize>>,
    pub nvar: usize,
    pub joints: Vec<JointF>,
    pub couplings: Vec<CouplingF>,
    /// Characteristic length: angle rows are multiplied by it so every row reads in model units.
    pub scale: f64,
    pub sym: Sym,
}

#[derive(Clone)]
pub(crate) struct State {
    pub rot: Vec<DQuat>,
    pub pos: Vec<DVec3>,
}

/// One residual row with its gradient on up to four bodies.
#[derive(Clone, Copy)]
pub(crate) struct Row {
    pub r: f64,
    pub n: usize,
    pub e: [(usize, V6); 4],
}

impl Row {
    fn new(r: f64) -> Row {
        Row { r, n: 0, e: [(0, [0.0; 6]); 4] }
    }
    fn add(&mut self, slot: Option<usize>, g: V6, k: f64) {
        let Some(s) = slot else { return };
        for i in 0..self.n {
            if self.e[i].0 == s {
                for j in 0..6 {
                    self.e[i].1[j] += k * g[j];
                }
                return;
            }
        }
        let mut gg = g;
        gg.iter_mut().for_each(|x| *x *= k);
        self.e[self.n] = (s, gg);
        self.n += 1;
    }
    pub fn ents(&self) -> &[(usize, V6)] {
        &self.e[..self.n]
    }
}

#[inline]
fn g(dp: DVec3, dr: DVec3) -> V6 {
    [dp.x, dp.y, dp.z, dr.x, dr.y, dr.z]
}

pub(crate) fn wrap(a: f64) -> f64 {
    let r = (a + PI).rem_euclid(TAU) - PI;
    if r <= -PI { r + TAU } else { r }
}

pub(crate) fn unwrap(raw: f64, reference: f64) -> f64 {
    raw + TAU * ((reference - raw) / TAU).round()
}

pub(crate) fn is_angle(k: JointKind) -> bool {
    matches!(k, JointKind::Revolute | JointKind::Cylindrical)
}

fn has_value(k: JointKind) -> bool {
    matches!(k, JointKind::Revolute | JointKind::Cylindrical | JointKind::Slider)
}

/// Gradient of a joint value on its two bodies.
pub(crate) struct Value {
    pub raw: f64,
    pub ga: V6,
    pub gb: V6,
}

/// Largest substep of a driven angle (rad) or slider (fraction of the model scale) inside one
/// solve, so Newton always starts close and stays on the branch it is on.
const MAX_ANGLE_STEP: f64 = 0.5;
const MAX_SLIDE_STEP: f64 = 0.1;

impl Model {
    pub fn new(mech: &Mechanism) -> Result<Model, MotionError> {
        let nb = mech.bodies.len();
        if let Some(g) = mech.ground {
            if g >= nb {
                return Err(MotionError::BadIndex(format!("ground body {g} (there are {nb} bodies)")));
            }
        }
        let mut slot = vec![None; nb];
        let mut nvar = 0;
        for (i, s) in slot.iter_mut().enumerate() {
            if Some(i) != mech.ground {
                *s = Some(nvar);
                nvar += 1;
            }
        }
        let mut scale: f64 = 1.0;
        let mut joints = Vec::new();
        for j in &mech.joints {
            if j.a >= nb || j.b >= nb {
                return Err(MotionError::BadIndex(format!("joint '{}' names body {} or {} (there are {nb})", j.name, j.a, j.b)));
            }
            if j.a == j.b {
                return Err(MotionError::BadIndex(format!("joint '{}' joins body {} to itself", j.name, j.a)));
            }
            let u = j.axis.try_normalize().unwrap_or(DVec3::Z);
            let (v, _) = u.any_orthonormal_pair();
            let w = u.cross(v);
            if !j.origin.is_finite() {
                return Err(MotionError::BadIndex(format!("joint '{}' has a non-finite origin", j.name)));
            }
            scale = scale.max(j.origin.length());
            joints.push(JointF { name: j.name.clone(), kind: j.kind, a: j.a, b: j.b, o: j.origin, u, v, w, limits: j.limits });
        }
        let mut couplings = Vec::new();
        for c in &mech.couplings {
            for (what, j) in [("driver", c.driver), ("driven", c.driven)] {
                if j >= joints.len() || !has_value(joints[j].kind) {
                    return Err(MotionError::BadIndex(format!("coupling '{}' {what} joint {j} is missing or has no value", c.name)));
                }
            }
            couplings.push(CouplingF { driver: c.driver, driven: c.driven, ratio: c.ratio, offset: c.offset });
        }
        let mut pairs = Vec::new();
        for j in &joints {
            if let (Some(a), Some(b)) = (slot[j.a], slot[j.b]) {
                pairs.push((a, b));
            }
        }
        for c in &couplings {
            let bs: Vec<usize> = [joints[c.driver].a, joints[c.driver].b, joints[c.driven].a, joints[c.driven].b]
                .iter()
                .filter_map(|&b| slot[b])
                .collect();
            for i in 0..bs.len() {
                for k in i + 1..bs.len() {
                    pairs.push((bs[i], bs[k]));
                }
            }
        }
        let sym = Sym::new(nvar, pairs);
        Ok(Model { nb, slot, nvar, joints, couplings, scale, sym })
    }

    pub fn check_driven(&self, driven: &[(usize, f64)]) -> Result<(), MotionError> {
        for &(j, v) in driven {
            if j >= self.joints.len() || !has_value(self.joints[j].kind) {
                return Err(MotionError::BadIndex(format!("driven joint {j} is missing or has no value")));
            }
            if !v.is_finite() {
                return Err(MotionError::BadIndex(format!("driven joint '{}' has a non-finite value", self.joints[j].name)));
            }
        }
        Ok(())
    }

    pub fn identity_state(&self) -> State {
        State { rot: vec![DQuat::IDENTITY; self.nb], pos: vec![DVec3::ZERO; self.nb] }
    }

    pub fn state_from(&self, f: &MotionFrame) -> State {
        let mut st = self.identity_state();
        for i in 0..self.nb.min(f.bodies.len()) {
            if self.slot[i].is_some() {
                st.rot[i] = DQuat::from_mat3(&f.bodies[i].matrix3).normalize();
                st.pos[i] = f.bodies[i].translation;
            }
        }
        st
    }

    pub fn value(&self, j: usize, st: &State) -> Value {
        let jf = &self.joints[j];
        let (ra_q, rb_q) = (st.rot[jf.a], st.rot[jf.b]);
        let (ra_m, rb_m) = (DMat3::from_quat(ra_q), DMat3::from_quat(rb_q));
        if is_angle(jf.kind) {
            let va = ra_m * jf.v;
            let wa = ra_m * jf.w;
            let vb = rb_m * jf.v;
            let x = vb.dot(va);
            let y = vb.dot(wa);
            let n2 = (x * x + y * y).max(1e-300);
            // dx: θa·(va×vb) + θb·(vb×va); dy: θa·(wa×vb) + θb·(vb×wa)
            let ga = (y * va.cross(vb) * -1.0 + x * wa.cross(vb)) / n2;
            let gb = (-y * vb.cross(va) + x * vb.cross(wa)) / n2;
            Value { raw: y.atan2(x), ga: g(DVec3::ZERO, ga), gb: g(DVec3::ZERO, gb) }
        } else if jf.kind == JointKind::Slider {
            let ra = ra_m * jf.o;
            let rb = rb_m * jf.o;
            let d = (rb + st.pos[jf.b]) - (ra + st.pos[jf.a]);
            let ua = ra_m * jf.u;
            Value { raw: d.dot(ua), ga: g(-ua, -ra.cross(ua) + ua.cross(d)), gb: g(ua, rb.cross(ua)) }
        } else {
            Value { raw: 0.0, ga: [0.0; 6], gb: [0.0; 6] }
        }
    }

    /// Unwrapped value of every joint near `refs`.
    pub fn values(&self, st: &State, refs: &[f64]) -> Vec<f64> {
        (0..self.joints.len())
            .map(|j| {
                let v = self.value(j, st).raw;
                if is_angle(self.joints[j].kind) { unwrap(v, refs[j]) } else { v }
            })
            .collect()
    }

    /// Joint and coupling rows (the mechanism itself), then one row per driven value.
    pub fn rows(&self, st: &State, refs: &[f64], driven: &[(usize, f64)], out: &mut Vec<Row>) {
        out.clear();
        let l = self.scale;
        for jf in &self.joints {
            let (sa, sb) = (self.slot[jf.a], self.slot[jf.b]);
            let ra_m = DMat3::from_quat(st.rot[jf.a]);
            let rb_m = DMat3::from_quat(st.rot[jf.b]);
            let ra = ra_m * jf.o;
            let rb = rb_m * jf.o;
            let pa = ra + st.pos[jf.a];
            let pb = rb + st.pos[jf.b];
            let (va, wa) = (ra_m * jf.v, ra_m * jf.w);
            let (ub, vb) = (rb_m * jf.u, rb_m * jf.v);
            let d = pb - pa;
            let point = |out: &mut Vec<Row>| {
                for e in [DVec3::X, DVec3::Y, DVec3::Z] {
                    let mut r = Row::new((pa - pb).dot(e));
                    r.add(sa, g(e, ra.cross(e)), 1.0);
                    r.add(sb, g(e, rb.cross(e)), -1.0);
                    out.push(r);
                }
            };
            // e on b, f on a: e·f, scaled by l.
            let dot = |out: &mut Vec<Row>, e: DVec3, f: DVec3| {
                let mut r = Row::new(e.dot(f) * l);
                r.add(sb, g(DVec3::ZERO, e.cross(f)), l);
                r.add(sa, g(DVec3::ZERO, f.cross(e)), l);
                out.push(r);
            };
            let perp = |out: &mut Vec<Row>, n: DVec3| {
                let mut r = Row::new(d.dot(n));
                r.add(sb, g(n, rb.cross(n)), 1.0);
                r.add(sa, g(-n, -ra.cross(n) + n.cross(d)), 1.0);
                out.push(r);
            };
            match jf.kind {
                JointKind::Fixed => {
                    point(out);
                    dot(out, ub, va);
                    dot(out, ub, wa);
                    dot(out, vb, wa);
                }
                JointKind::Revolute => {
                    point(out);
                    dot(out, ub, va);
                    dot(out, ub, wa);
                }
                JointKind::Ball => point(out),
                JointKind::Slider => {
                    perp(out, va);
                    perp(out, wa);
                    dot(out, ub, va);
                    dot(out, ub, wa);
                    dot(out, vb, wa);
                }
                JointKind::Cylindrical => {
                    perp(out, va);
                    perp(out, wa);
                    dot(out, ub, va);
                    dot(out, ub, wa);
                }
            }
        }
        for c in &self.couplings {
            let dr = self.value(c.driver, st);
            let dn = self.value(c.driven, st);
            let dr_kind = self.joints[c.driver].kind;
            let dn_kind = self.joints[c.driven].kind;
            let dr_val = if is_angle(dr_kind) { unwrap(dr.raw, refs[c.driver]) } else { dr.raw };
            let target = c.ratio * dr_val + c.offset;
            let (res, k) = if is_angle(dn_kind) { (wrap(dn.raw - target) * l, l) } else { (dn.raw - target, 1.0) };
            let mut r = Row::new(res);
            let (jd, jr) = (&self.joints[c.driven], &self.joints[c.driver]);
            r.add(self.slot[jd.a], dn.ga, k);
            r.add(self.slot[jd.b], dn.gb, k);
            r.add(self.slot[jr.a], dr.ga, -k * c.ratio);
            r.add(self.slot[jr.b], dr.gb, -k * c.ratio);
            out.push(r);
        }
        for &(j, target) in driven {
            let v = self.value(j, st);
            let jf = &self.joints[j];
            let (res, k) = if is_angle(jf.kind) { (wrap(v.raw - target) * l, l) } else { (v.raw - target, 1.0) };
            let mut r = Row::new(res);
            r.add(self.slot[jf.a], v.ga, k);
            r.add(self.slot[jf.b], v.gb, k);
            out.push(r);
        }
    }

    pub fn n_mech_rows(&self) -> usize {
        self.joints
            .iter()
            .map(|j| match j.kind {
                JointKind::Fixed => 6,
                JointKind::Revolute | JointKind::Slider => 5,
                JointKind::Cylindrical => 4,
                JointKind::Ball => 3,
            })
            .sum::<usize>()
            + self.couplings.len()
    }

    /// Normal equations JᵀJ and Jᵀb for the given rows and right-hand side.
    pub fn assemble(&self, rows: &[Row], b: impl Fn(usize, &Row) -> f64, a: &mut Blocks, rhs: &mut [V6]) {
        a.clear();
        rhs.iter_mut().for_each(|x| *x = [0.0; 6]);
        for (ri, row) in rows.iter().enumerate() {
            let e = row.ents();
            let bv = b(ri, row);
            for (i, (si, gi)) in e.iter().enumerate() {
                for k in 0..6 {
                    rhs[*si][k] += gi[k] * bv;
                }
                for (sj, gj) in &e[i..] {
                    a.add_outer(&self.sym, *si, gi, *sj, gj);
                }
            }
        }
    }

    pub fn apply(&self, st: &State, dx: &[V6], k: f64) -> State {
        let mut s = st.clone();
        for i in 0..self.nb {
            if let Some(sl) = self.slot[i] {
                let d = dx[sl];
                s.pos[i] += DVec3::new(d[0], d[1], d[2]) * k;
                let dr = DVec3::new(d[3], d[4], d[5]) * k;
                s.rot[i] = (DQuat::from_scaled_axis(dr) * s.rot[i]).normalize();
            }
        }
        s
    }

    /// Levenberg-Marquardt on the full row set. Returns the final max-abs residual.
    pub fn newton(&self, st: &mut State, refs: &mut Vec<f64>, driven: &[(usize, f64)], tol: f64, max_iter: usize) -> f64 {
        let mut rows = Vec::new();
        self.rows(st, refs, driven, &mut rows);
        let mut norm2: f64 = rows.iter().map(|r| r.r * r.r).sum();
        let mut maxr = rows.iter().fold(0.0f64, |m, r| m.max(r.r.abs()));
        if self.nvar == 0 {
            return maxr;
        }
        let mut a = Blocks::new(&self.sym);
        let mut rhs = vec![[0.0; 6]; self.nvar];
        let mut lambda = 1e-12;
        let mut trial_rows = Vec::new();
        let mut it = 0;
        while maxr > tol && it < max_iter {
            it += 1;
            self.assemble(&rows, |_, r| -r.r, &mut a, &mut rhs);
            let mut accepted = false;
            while lambda < 1e8 {
                let Some(f) = Factor::new(&self.sym, &a, lambda) else {
                    lambda = (lambda * 10.0).max(1e-9);
                    continue;
                };
                let dx = f.solve(&self.sym, &rhs);
                let trial = self.apply(st, &dx, 1.0);
                let trial_refs = self.values(&trial, refs);
                self.rows(&trial, &trial_refs, driven, &mut trial_rows);
                let n2: f64 = trial_rows.iter().map(|r| r.r * r.r).sum();
                if n2.is_finite() && n2 < norm2 {
                    *st = trial;
                    *refs = trial_refs;
                    std::mem::swap(&mut rows, &mut trial_rows);
                    let improved = n2 < 0.25 * norm2;
                    norm2 = n2;
                    maxr = rows.iter().fold(0.0f64, |m, r| m.max(r.r.abs()));
                    lambda = if improved { (lambda * 0.1).max(1e-15) } else { lambda };
                    accepted = true;
                    break;
                }
                lambda = (lambda * 10.0).max(1e-9);
            }
            if !accepted {
                break;
            }
        }
        maxr
    }

    /// Solve one position from `guess`, substepping large driver moves.
    pub fn solve(&self, driven: &[(usize, f64)], guess: Option<&MotionFrame>) -> Result<MotionFrame, MotionError> {
        self.check_driven(driven)?;
        let (mut st, mut refs) = match guess {
            Some(f) if f.bodies.len() == self.nb && f.joint_values.len() == self.joints.len() => (self.state_from(f), f.joint_values.clone()),
            _ => (self.identity_state(), vec![0.0; self.joints.len()]),
        };
        // Start values of the driven joints, then step towards the targets.
        let start = self.values(&st, &refs);
        let start_state = (st.clone(), refs.clone());
        let mut steps = 1usize;
        for &(j, t) in driven {
            let d = (t - start[j]).abs();
            let n = if is_angle(self.joints[j].kind) { d / MAX_ANGLE_STEP } else { d / (MAX_SLIDE_STEP * self.scale) };
            steps = steps.max(n.ceil().min(1e6) as usize);
        }
        let tight = 1e-12 * self.scale;
        let loose = 1e-7 * self.scale;
        let mut prev: Option<State> = None;
        for s in 1..=steps {
            let k = s as f64 / steps as f64;
            let sub: Vec<(usize, f64)> = driven.iter().map(|&(j, t)| (j, start[j] + (t - start[j]) * k)).collect();
            // Secant predictor from the last two substeps.
            if let Some(p) = &prev {
                let cur = st.clone();
                st = self.extrapolate(p, &cur);
                prev = Some(cur);
            } else if steps > 1 {
                prev = Some(st.clone());
            }
            refs = self.values(&st, &refs);
            for &(j, t) in &sub {
                if is_angle(self.joints[j].kind) {
                    refs[j] = t;
                }
            }
            let last = s == steps;
            let r = self.newton(&mut st, &mut refs, &sub, if last { tight } else { loose }, if last { 60 } else { 30 });
            if last || r > 1e-3 * self.scale {
                return self.finish(st, refs, driven, r, &start_state);
            }
        }
        unreachable!()
    }

    fn extrapolate(&self, a: &State, b: &State) -> State {
        let mut s = b.clone();
        for i in 0..self.nb {
            if self.slot[i].is_some() {
                s.pos[i] = b.pos[i] * 2.0 - a.pos[i];
                let d = b.rot[i] * a.rot[i].inverse();
                s.rot[i] = (d * b.rot[i]).normalize();
            }
        }
        s
    }

    fn finish(&self, st: State, refs: Vec<f64>, driven: &[(usize, f64)], residual: f64, start: &(State, Vec<f64>)) -> Result<MotionFrame, MotionError> {
        if residual > 1e-7 * self.scale || !residual.is_finite() {
            // Distinguish drivers fighting the mechanism (their rows depend on the joints' at the
            // start pose) from a position it cannot reach.
            let mut rows = Vec::new();
            self.rows(&start.0, &start.1, driven, &mut rows);
            let nm = self.n_mech_rows();
            let r_mech = rank(&rows[..nm], self.nvar);
            let r_all = rank(&rows, self.nvar);
            if r_all < r_mech + driven.len() {
                let names: Vec<&str> = driven.iter().map(|&(j, _)| self.joints[j].name.as_str()).collect();
                return Err(MotionError::Overconstrained(format!(
                    "{} driven joint(s) [{}] but only {} degree(s) of freedom; residual {residual:.3e}",
                    driven.len(),
                    names.join(", "),
                    self.nvar * 6 - r_mech.min(self.nvar * 6)
                )));
            }
            return Err(MotionError::Unreachable { time: 0.0, residual });
        }
        let mut values = self.values(&st, &refs);
        for (j, jf) in self.joints.iter().enumerate() {
            if !has_value(jf.kind) {
                values[j] = 0.0;
            }
            if let Some((lo, hi)) = jf.limits {
                let eps = 1e-9 * if is_angle(jf.kind) { 1.0 } else { self.scale };
                if has_value(jf.kind) && (values[j] < lo - eps || values[j] > hi + eps) {
                    return Err(MotionError::Unreachable { time: 0.0, residual: (values[j] - values[j].clamp(lo, hi)).abs() });
                }
            }
        }
        let bodies = (0..self.nb).map(|i| DAffine3::from_mat3_translation(DMat3::from_quat(st.rot[i]), st.pos[i])).collect();
        Ok(MotionFrame { time: 0.0, bodies, joint_values: values, residual })
    }
}

/// Numerical rank of the rows' Jacobian (columns normalised, full pivoting).
pub(crate) fn rank(rows: &[Row], nvar: usize) -> usize {
    let n = nvar * 6;
    if n == 0 || rows.is_empty() {
        return 0;
    }
    let mut m: Vec<Vec<f64>> = rows
        .iter()
        .map(|r| {
            let mut v = vec![0.0; n];
            for (s, gr) in r.ents() {
                v[s * 6..s * 6 + 6].copy_from_slice(gr);
            }
            v
        })
        .collect();
    for c in 0..n {
        let norm = m.iter().map(|r| r[c] * r[c]).sum::<f64>().sqrt();
        if norm > 0.0 {
            m.iter_mut().for_each(|r| r[c] /= norm);
        }
    }
    let rows_n = m.len();
    let mut rank = 0;
    let mut col_used = vec![false; n];
    let mut row_used = vec![false; rows_n];
    loop {
        let mut best = (0.0, 0, 0);
        for (i, r) in m.iter().enumerate() {
            if row_used[i] {
                continue;
            }
            for c in 0..n {
                if !col_used[c] && r[c].abs() > best.0 {
                    best = (r[c].abs(), i, c);
                }
            }
        }
        if best.0 < 1e-9 {
            break;
        }
        let (_, pi, pc) = best;
        row_used[pi] = true;
        col_used[pc] = true;
        rank += 1;
        let prow = m[pi].clone();
        for (i, r) in m.iter_mut().enumerate() {
            if row_used[i] || r[pc] == 0.0 {
                continue;
            }
            let f = r[pc] / prow[pc];
            for c in 0..n {
                r[c] -= f * prow[c];
            }
        }
    }
    rank
}
