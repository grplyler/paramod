//! 2D sketch constraint solver. CONTRACT (T0): signature fixed, body owned by the solver thread.
//!
//! Unknowns are every point's x and y plus one radius per `Circle` entity. Arcs add an implicit
//! residual (start and end are equidistant from the centre). Each `Constraint` contributes
//! residual rows with analytic Jacobian entries. Solved with Levenberg-Marquardt, which takes
//! minimum-norm steps and so stays close to the initial guesses when under-constrained.
use pm_core::{Constraint, Entity, Sketch, Solution};

#[derive(Debug, thiserror::Error)]
pub enum SolveError {
    #[error("sketch refers to a missing point or entity: {0}")]
    BadIndex(String),
    #[error("constraints conflict (residual {residual:.3e})")]
    Conflict { residual: f64 },
}

const MAX_ITERS: usize = 300;
const TOL: f64 = 1e-10;
const CONFLICT_TOL: f64 = 1e-7;

/// Solve from the sketch's initial guesses. Under-constrained sketches still solve (least change
/// from the guesses) and report `dof > 0`.
pub fn solve(sketch: &Sketch) -> Result<Solution, SolveError> {
    let sys = System::new(sketch)?;
    let n = sys.nvars;
    let mut x = sys.x0.clone();
    let (mut r, mut j) = sys.eval(&x);
    let m = r.len();
    let mut cost = dot(&r, &r);
    let mut mu = 1e-3;
    let mut converged = max_abs(&r) < TOL;

    let mut iter = 0;
    while !converged && iter < MAX_ITERS && n > 0 {
        iter += 1;
        // Normal equations: (JtJ + mu I) dx = -Jt r
        let mut a = vec![0.0; n * n];
        let mut g = vec![0.0; n];
        for row in 0..m {
            let jr = &j[row * n..(row + 1) * n];
            for (c1, &v1) in jr.iter().enumerate() {
                if v1 == 0.0 {
                    continue;
                }
                g[c1] -= v1 * r[row];
                for (c2, &v2) in jr.iter().enumerate() {
                    if v2 != 0.0 {
                        a[c1 * n + c2] += v1 * v2;
                    }
                }
            }
        }
        let mut accepted = false;
        for _ in 0..30 {
            let mut aa = a.clone();
            for i in 0..n {
                aa[i * n + i] += mu;
            }
            let Some(dx) = gauss_solve(aa, g.clone(), n) else {
                mu *= 10.0;
                continue;
            };
            let xn: Vec<f64> = x.iter().zip(&dx).map(|(a, b)| a + b).collect();
            let (rn, jn) = sys.eval(&xn);
            let cn = dot(&rn, &rn);
            if cn.is_finite() && cn < cost {
                x = xn;
                r = rn;
                j = jn;
                let step = dx.iter().map(|v| v * v).sum::<f64>().sqrt();
                cost = cn;
                mu = (mu / 4.0).max(1e-14);
                accepted = true;
                if max_abs(&r) < TOL || step < 1e-15 {
                    converged = true;
                }
                break;
            }
            mu *= 4.0;
            if mu > 1e14 {
                break;
            }
        }
        if !accepted {
            break;
        }
    }

    let res_max = max_abs(&r);
    let residual = cost.sqrt();
    if !res_max.is_finite() || res_max > CONFLICT_TOL {
        return Err(SolveError::Conflict { residual });
    }
    let rank = rank_of(&j, m, n);
    Ok(sys.solution(&x, n.saturating_sub(rank), residual))
}

struct System<'a> {
    sk: &'a Sketch,
    np: usize,
    /// variable index of each entity's radius (circles only)
    rvar: Vec<Option<usize>>,
    nvars: usize,
    x0: Vec<f64>,
}

#[derive(Default)]
struct Rows {
    n: usize,
    r: Vec<f64>,
    j: Vec<f64>,
}

impl Rows {
    fn push(&mut self, val: f64, d: &[(usize, f64)]) {
        self.r.push(val);
        let base = self.j.len();
        self.j.resize(base + self.n, 0.0);
        for &(v, g) in d {
            self.j[base + v] += g;
        }
    }
}

type Grad = Vec<(usize, f64)>;

fn bad<T>(msg: String) -> Result<T, SolveError> {
    Err(SolveError::BadIndex(msg))
}

impl<'a> System<'a> {
    fn new(sk: &'a Sketch) -> Result<Self, SolveError> {
        let np = sk.points.len();
        let ne = sk.entities.len();
        let pt = |i: usize, what: &str| -> Result<(), SolveError> {
            if i < np { Ok(()) } else { bad(format!("{what}: point {i} (sketch has {np})")) }
        };
        let mut rvar = vec![None; ne];
        let mut nvars = 2 * np;
        for (k, e) in sk.entities.iter().enumerate() {
            match *e {
                Entity::Line { a, b } => {
                    pt(a, "line")?;
                    pt(b, "line")?;
                }
                Entity::Arc { center, start, end } => {
                    pt(center, "arc")?;
                    pt(start, "arc")?;
                    pt(end, "arc")?;
                }
                Entity::Circle { center, r } => {
                    pt(center, "circle")?;
                    if !r.is_finite() {
                        return bad(format!("circle {k}: non-finite radius"));
                    }
                    rvar[k] = Some(nvars);
                    nvars += 1;
                }
            }
        }
        let line = |i: usize, what: &str| -> Result<(), SolveError> {
            match sk.entities.get(i) {
                Some(Entity::Line { .. }) => Ok(()),
                Some(_) => bad(format!("{what}: entity {i} is not a line")),
                None => bad(format!("{what}: entity {i} (sketch has {ne})")),
            }
        };
        let round = |i: usize, what: &str| -> Result<(), SolveError> {
            match sk.entities.get(i) {
                Some(Entity::Arc { .. } | Entity::Circle { .. }) => Ok(()),
                Some(_) => bad(format!("{what}: entity {i} is not an arc or circle")),
                None => bad(format!("{what}: entity {i} (sketch has {ne})")),
            }
        };
        let any = |i: usize, what: &str| -> Result<(), SolveError> {
            if i < ne { Ok(()) } else { bad(format!("{what}: entity {i} (sketch has {ne})")) }
        };
        for (k, c) in sk.constraints.iter().enumerate() {
            let w = format!("constraint {k}");
            let w = w.as_str();
            let finite = |vals: &[f64]| -> Result<(), SolveError> {
                if vals.iter().all(|v| v.is_finite()) { Ok(()) } else { bad(format!("{w}: non-finite value")) }
            };
            match *c {
                Constraint::Fix { p, at } => {
                    pt(p, w)?;
                    finite(&[at.x, at.y])?;
                }
                Constraint::Coincident { p1, p2 } => {
                    pt(p1, w)?;
                    pt(p2, w)?;
                }
                Constraint::Horizontal { l } | Constraint::Vertical { l } => line(l, w)?,
                Constraint::Distance { p1, p2, d }
                | Constraint::DistanceX { p1, p2, d }
                | Constraint::DistanceY { p1, p2, d } => {
                    pt(p1, w)?;
                    pt(p2, w)?;
                    finite(&[d])?;
                }
                Constraint::PointLineDistance { p, l, d } => {
                    pt(p, w)?;
                    line(l, w)?;
                    finite(&[d])?;
                }
                Constraint::PointOn { p, e } => {
                    pt(p, w)?;
                    any(e, w)?;
                }
                Constraint::Midpoint { p, l } => {
                    pt(p, w)?;
                    line(l, w)?;
                }
                Constraint::Parallel { l1, l2 }
                | Constraint::Perpendicular { l1, l2 }
                | Constraint::EqualLength { l1, l2 } => {
                    line(l1, w)?;
                    line(l2, w)?;
                }
                Constraint::Angle { l1, l2, a } => {
                    line(l1, w)?;
                    line(l2, w)?;
                    finite(&[a])?;
                }
                Constraint::Length { l, d } => {
                    line(l, w)?;
                    finite(&[d])?;
                }
                Constraint::Radius { e, r } => {
                    round(e, w)?;
                    finite(&[r])?;
                }
                Constraint::Tangent { l, e } => {
                    line(l, w)?;
                    round(e, w)?;
                }
            }
        }
        for (i, p) in sk.points.iter().enumerate() {
            if !p.x.is_finite() || !p.y.is_finite() {
                return bad(format!("point {i} has a non-finite guess"));
            }
        }
        let mut x0 = vec![0.0; nvars];
        for (i, p) in sk.points.iter().enumerate() {
            x0[2 * i] = p.x;
            x0[2 * i + 1] = p.y;
        }
        for (k, e) in sk.entities.iter().enumerate() {
            if let (Entity::Circle { r, .. }, Some(v)) = (e, rvar[k]) {
                x0[v] = *r;
            }
        }
        Ok(System { sk, np, rvar, nvars, x0 })
    }

    fn line_pts(&self, l: usize) -> (usize, usize) {
        match self.sk.entities[l] {
            Entity::Line { a, b } => (a, b),
            _ => (0, 0),
        }
    }

    /// (value, gradient) of the distance between two points.
    fn pt_dist(&self, x: &[f64], p: usize, q: usize) -> (f64, Grad) {
        let ux = x[2 * q] - x[2 * p];
        let uy = x[2 * q + 1] - x[2 * p + 1];
        let l = ux.hypot(uy);
        if l < 1e-14 {
            return (l, vec![]);
        }
        let (cx, cy) = (ux / l, uy / l);
        (l, vec![(2 * q, cx), (2 * q + 1, cy), (2 * p, -cx), (2 * p + 1, -cy)])
    }

    /// Radius of a circle or arc entity.
    fn radius(&self, x: &[f64], e: usize) -> (f64, Grad) {
        match self.sk.entities[e] {
            Entity::Circle { .. } => {
                let v = self.rvar[e].unwrap_or(0);
                (x[v], vec![(v, 1.0)])
            }
            Entity::Arc { center, start, .. } => self.pt_dist(x, center, start),
            Entity::Line { .. } => (0.0, vec![]),
        }
    }

    /// An end point of line `l` that structurally lies on curve `e` (shared with the arc's end
    /// points, coincident with them, or constrained `PointOn`).
    fn contact(&self, l: usize, e: usize) -> Option<usize> {
        let (a, b) = self.line_pts(l);
        let mut on = Vec::new();
        if let Entity::Arc { start, end, .. } = self.sk.entities[e] {
            on.extend([start, end]);
        }
        let mut pairs = Vec::new();
        for c in &self.sk.constraints {
            match *c {
                Constraint::PointOn { p, e: ee } if ee == e => on.push(p),
                Constraint::Coincident { p1, p2 } => pairs.push((p1, p2)),
                _ => {}
            }
        }
        let tied = |q: usize, on: &[usize]| {
            on.contains(&q) || pairs.iter().any(|&(x, y)| (x == q && on.contains(&y)) || (y == q && on.contains(&x)))
        };
        [a, b].into_iter().find(|&q| tied(q, &on))
    }

    fn center(&self, e: usize) -> usize {
        match self.sk.entities[e] {
            Entity::Circle { center, .. } | Entity::Arc { center, .. } => center,
            Entity::Line { a, .. } => a,
        }
    }

    /// Direction vector of a line with its gradient helper: entries for a gradient `(gx, gy)`
    /// with respect to the direction (b - a).
    fn dir(&self, x: &[f64], l: usize) -> ((f64, f64), usize, usize) {
        let (a, b) = self.line_pts(l);
        ((x[2 * b] - x[2 * a], x[2 * b + 1] - x[2 * a + 1]), a, b)
    }

    fn push_dir(out: &mut Grad, a: usize, b: usize, g: (f64, f64), s: f64) {
        out.push((2 * b, s * g.0));
        out.push((2 * b + 1, s * g.1));
        out.push((2 * a, -s * g.0));
        out.push((2 * a + 1, -s * g.1));
    }

    /// Signed distance from `p` to the infinite line `l` (value, gradient).
    fn dist_line(&self, x: &[f64], p: usize, l: usize) -> (f64, Grad) {
        let ((ux, uy), a, b) = self.dir(x, l);
        let len = ux.hypot(uy).max(1e-14);
        let (wx, wy) = (x[2 * p] - x[2 * a], x[2 * p + 1] - x[2 * a + 1]);
        let c = ux * wy - uy * wx;
        let f = c / len;
        let mut g = Grad::new();
        // d/du = (wy, -wx)/len - f u / len^2 ; d/dw = (-uy, ux)/len
        let gu = (wy / len - f * ux / (len * len), -wx / len - f * uy / (len * len));
        Self::push_dir(&mut g, a, b, gu, 1.0);
        let gw = (-uy / len, ux / len);
        g.push((2 * p, gw.0));
        g.push((2 * p + 1, gw.1));
        g.push((2 * a, -gw.0));
        g.push((2 * a + 1, -gw.1));
        (f, g)
    }

    /// Cross/dot of two line directions. Returns (cross, dot, d(cross)/du, d(cross)/dv,
    /// d(dot)/du, d(dot)/dv, u, v, endpoints).
    fn cross_dot(&self, x: &[f64], l1: usize, l2: usize) -> CD {
        let (u, a1, b1) = self.dir(x, l1);
        let (v, a2, b2) = self.dir(x, l2);
        CD {
            u,
            v,
            c: u.0 * v.1 - u.1 * v.0,
            d: u.0 * v.0 + u.1 * v.1,
            ends: (a1, b1, a2, b2),
        }
    }

    fn eval(&self, x: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let mut rows = Rows { n: self.nvars, ..Default::default() };
        // Implicit arc residual.
        for e in &self.sk.entities {
            if let Entity::Arc { center, start, end } = *e {
                let (d1, g1) = self.pt_dist(x, center, start);
                let (d2, g2) = self.pt_dist(x, center, end);
                let mut g = g1;
                g.extend(g2.into_iter().map(|(v, d)| (v, -d)));
                rows.push(d1 - d2, &g);
            }
        }
        for c in &self.sk.constraints {
            match *c {
                Constraint::Fix { p, at } => {
                    rows.push(x[2 * p] - at.x, &[(2 * p, 1.0)]);
                    rows.push(x[2 * p + 1] - at.y, &[(2 * p + 1, 1.0)]);
                }
                Constraint::Coincident { p1, p2 } => {
                    rows.push(x[2 * p2] - x[2 * p1], &[(2 * p2, 1.0), (2 * p1, -1.0)]);
                    rows.push(x[2 * p2 + 1] - x[2 * p1 + 1], &[(2 * p2 + 1, 1.0), (2 * p1 + 1, -1.0)]);
                }
                Constraint::Horizontal { l } => {
                    let (a, b) = self.line_pts(l);
                    rows.push(x[2 * b + 1] - x[2 * a + 1], &[(2 * b + 1, 1.0), (2 * a + 1, -1.0)]);
                }
                Constraint::Vertical { l } => {
                    let (a, b) = self.line_pts(l);
                    rows.push(x[2 * b] - x[2 * a], &[(2 * b, 1.0), (2 * a, -1.0)]);
                }
                Constraint::Distance { p1, p2, d } => {
                    let (v, g) = self.pt_dist(x, p1, p2);
                    rows.push(v - d, &g);
                }
                Constraint::DistanceX { p1, p2, d } => {
                    rows.push(x[2 * p2] - x[2 * p1] - d, &[(2 * p2, 1.0), (2 * p1, -1.0)]);
                }
                Constraint::DistanceY { p1, p2, d } => {
                    rows.push(x[2 * p2 + 1] - x[2 * p1 + 1] - d, &[(2 * p2 + 1, 1.0), (2 * p1 + 1, -1.0)]);
                }
                Constraint::PointLineDistance { p, l, d } => {
                    let (f, g) = self.dist_line(x, p, l);
                    let s = if f < 0.0 { -1.0 } else { 1.0 };
                    let g: Grad = g.into_iter().map(|(v, d)| (v, s * d)).collect();
                    rows.push(s * f - d, &g);
                }
                Constraint::PointOn { p, e } => match self.sk.entities[e] {
                    Entity::Line { .. } => {
                        let (f, g) = self.dist_line(x, p, e);
                        rows.push(f, &g);
                    }
                    _ => {
                        let (d, mut g) = self.pt_dist(x, self.center(e), p);
                        let (r, gr) = self.radius(x, e);
                        g.extend(gr.into_iter().map(|(v, d)| (v, -d)));
                        rows.push(d - r, &g);
                    }
                },
                Constraint::Midpoint { p, l } => {
                    let (a, b) = self.line_pts(l);
                    rows.push(x[2 * p] - 0.5 * (x[2 * a] + x[2 * b]), &[(2 * p, 1.0), (2 * a, -0.5), (2 * b, -0.5)]);
                    rows.push(
                        x[2 * p + 1] - 0.5 * (x[2 * a + 1] + x[2 * b + 1]),
                        &[(2 * p + 1, 1.0), (2 * a + 1, -0.5), (2 * b + 1, -0.5)],
                    );
                }
                Constraint::Parallel { l1, l2 } => {
                    let cd = self.cross_dot(x, l1, l2);
                    let (f, g) = cd.normalized(cd.c, (cd.v.1, -cd.v.0), (-cd.u.1, cd.u.0));
                    rows.push(f, &g);
                }
                Constraint::Perpendicular { l1, l2 } => {
                    let cd = self.cross_dot(x, l1, l2);
                    let (f, g) = cd.normalized(cd.d, cd.v, cd.u);
                    rows.push(f, &g);
                }
                Constraint::Angle { l1, l2, a } => {
                    let cd = self.cross_dot(x, l1, l2);
                    let th = cd.c.atan2(cd.d);
                    let den = (cd.c * cd.c + cd.d * cd.d).max(1e-28);
                    // dθ = (dot dc - c ddot) / (c² + dot²)
                    let gu = ((cd.d * cd.v.1 - cd.c * cd.v.0) / den, (-cd.d * cd.v.0 - cd.c * cd.v.1) / den);
                    let gv = ((-cd.d * cd.u.1 - cd.c * cd.u.0) / den, (cd.d * cd.u.0 - cd.c * cd.u.1) / den);
                    let mut g = Grad::new();
                    let (a1, b1, a2, b2) = cd.ends;
                    Self::push_dir(&mut g, a1, b1, gu, 1.0);
                    Self::push_dir(&mut g, a2, b2, gv, 1.0);
                    let mut dv = th - a;
                    let tau = std::f64::consts::TAU;
                    dv -= tau * (dv / tau).round();
                    rows.push(dv, &g);
                }
                Constraint::EqualLength { l1, l2 } => {
                    let (a1, b1) = self.line_pts(l1);
                    let (a2, b2) = self.line_pts(l2);
                    let (d1, g1) = self.pt_dist(x, a1, b1);
                    let (d2, g2) = self.pt_dist(x, a2, b2);
                    let mut g = g1;
                    g.extend(g2.into_iter().map(|(v, d)| (v, -d)));
                    rows.push(d1 - d2, &g);
                }
                Constraint::Length { l, d } => {
                    let (a, b) = self.line_pts(l);
                    let (v, g) = self.pt_dist(x, a, b);
                    rows.push(v - d, &g);
                }
                Constraint::Radius { e, r } => {
                    let (v, g) = self.radius(x, e);
                    rows.push(v - r, &g);
                }
                Constraint::Tangent { l, e } if self.contact(l, e).is_some() => {
                    // The line ends on the curve: tangent means perpendicular to the radius there
                    // (regular, unlike the distance form which is singular at a contact point).
                    let q = self.contact(l, e).unwrap_or(0);
                    let c = self.center(e);
                    let ((ux, uy), a, b) = self.dir(x, l);
                    let (wx, wy) = (x[2 * q] - x[2 * c], x[2 * q + 1] - x[2 * c + 1]);
                    let (l1, l2) = (ux.hypot(uy).max(1e-14), wx.hypot(wy).max(1e-14));
                    let f = (ux * wx + uy * wy) / (l1 * l2);
                    let gu = (wx / (l1 * l2) - f * ux / (l1 * l1), wy / (l1 * l2) - f * uy / (l1 * l1));
                    let gw = (ux / (l1 * l2) - f * wx / (l2 * l2), uy / (l1 * l2) - f * wy / (l2 * l2));
                    let mut g = Grad::new();
                    Self::push_dir(&mut g, a, b, gu, 1.0);
                    Self::push_dir(&mut g, c, q, gw, 1.0);
                    rows.push(f, &g);
                }
                Constraint::Tangent { l, e } => {
                    let (f, g) = self.dist_line(x, self.center(e), l);
                    let s = if f < 0.0 { -1.0 } else { 1.0 };
                    let mut g: Grad = g.into_iter().map(|(v, d)| (v, s * d)).collect();
                    let (r, gr) = self.radius(x, e);
                    g.extend(gr.into_iter().map(|(v, d)| (v, -d)));
                    rows.push(s * f - r, &g);
                }
            }
        }
        (rows.r, rows.j)
    }

    fn solution(&self, x: &[f64], dof: usize, residual: f64) -> Solution {
        let points = (0..self.np).map(|i| glam::DVec2::new(x[2 * i], x[2 * i + 1])).collect();
        let radii = self
            .sk
            .entities
            .iter()
            .enumerate()
            .map(|(k, e)| match e {
                Entity::Line { .. } => 0.0,
                Entity::Circle { .. } => x[self.rvar[k].unwrap_or(0)].abs(),
                Entity::Arc { center, start, .. } => (x[2 * center] - x[2 * start]).hypot(x[2 * center + 1] - x[2 * start + 1]),
            })
            .collect();
        Solution { points, radii, dof, residual, converged: true }
    }
}

struct CD {
    u: (f64, f64),
    v: (f64, f64),
    c: f64,
    d: f64,
    ends: (usize, usize, usize, usize),
}

impl CD {
    /// `g / (|u||v|)` with `gu`, `gv` the gradients of `g` w.r.t. the two directions.
    fn normalized(&self, g: f64, gu: (f64, f64), gv: (f64, f64)) -> (f64, Grad) {
        let l1 = self.u.0.hypot(self.u.1).max(1e-14);
        let l2 = self.v.0.hypot(self.v.1).max(1e-14);
        let f = g / (l1 * l2);
        let du = ((gu.0 / (l1 * l2)) - f * self.u.0 / (l1 * l1), (gu.1 / (l1 * l2)) - f * self.u.1 / (l1 * l1));
        let dv = ((gv.0 / (l1 * l2)) - f * self.v.0 / (l2 * l2), (gv.1 / (l1 * l2)) - f * self.v.1 / (l2 * l2));
        let mut out = Grad::new();
        let (a1, b1, a2, b2) = self.ends;
        System::push_dir(&mut out, a1, b1, du, 1.0);
        System::push_dir(&mut out, a2, b2, dv, 1.0);
        let _ = self.c + self.d;
        (f, out)
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn max_abs(a: &[f64]) -> f64 {
    a.iter().fold(0.0, |m, v| if v.is_nan() { f64::INFINITY } else { m.max(v.abs()) })
}

/// Solve the dense n x n system with partial pivoting. None if singular.
fn gauss_solve(mut a: Vec<f64>, mut b: Vec<f64>, n: usize) -> Option<Vec<f64>> {
    for col in 0..n {
        let mut piv = col;
        for r in col + 1..n {
            if a[r * n + col].abs() > a[piv * n + col].abs() {
                piv = r;
            }
        }
        if a[piv * n + col].abs() < 1e-300 {
            return None;
        }
        if piv != col {
            for k in 0..n {
                a.swap(piv * n + k, col * n + k);
            }
            b.swap(piv, col);
        }
        let d = a[col * n + col];
        for r in col + 1..n {
            let f = a[r * n + col] / d;
            if f != 0.0 {
                for k in col..n {
                    a[r * n + k] -= f * a[col * n + k];
                }
                b[r] -= f * b[col];
            }
        }
    }
    for col in (0..n).rev() {
        let mut s = b[col];
        for k in col + 1..n {
            s -= a[col * n + k] * b[k];
        }
        b[col] = s / a[col * n + col];
    }
    if b.iter().all(|v| v.is_finite()) { Some(b) } else { None }
}

/// Numerical rank of the m x n Jacobian by elimination with full pivoting.
fn rank_of(j: &[f64], m: usize, n: usize) -> usize {
    let mut a = j.to_vec();
    let big = a.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if big == 0.0 {
        return 0;
    }
    let tol = big * 1e-8;
    let mut rank = 0;
    let mut rows: Vec<usize> = (0..m).collect();
    let mut cols: Vec<usize> = (0..n).collect();
    while rank < m.min(n) {
        let mut best = (0.0, rank, rank);
        for (ri, &r) in rows.iter().enumerate().skip(rank) {
            for (ci, &c) in cols.iter().enumerate().skip(rank) {
                let v = a[r * n + c].abs();
                if v > best.0 {
                    best = (v, ri, ci);
                }
            }
        }
        if best.0 <= tol {
            break;
        }
        rows.swap(rank, best.1);
        cols.swap(rank, best.2);
        let (pr, pc) = (rows[rank], cols[rank]);
        let p = a[pr * n + pc];
        for &r in &rows[rank + 1..] {
            let f = a[r * n + pc] / p;
            if f != 0.0 {
                for &c in &cols[rank..] {
                    a[r * n + c] -= f * a[pr * n + c];
                }
            }
        }
        rank += 1;
    }
    rank
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec2;

    fn p(x: f64, y: f64) -> DVec2 {
        DVec2::new(x, y)
    }

    /// Rectangle guesses, lines ab bc cd da (entities 0..4).
    fn rect() -> Sketch {
        Sketch {
            points: vec![p(0.3, -0.2), p(58.0, 1.5), p(61.0, 29.0), p(-1.0, 31.0)],
            entities: vec![
                Entity::Line { a: 0, b: 1 },
                Entity::Line { a: 1, b: 2 },
                Entity::Line { a: 2, b: 3 },
                Entity::Line { a: 3, b: 0 },
            ],
            constraints: vec![
                Constraint::Fix { p: 0, at: p(0.0, 0.0) },
                Constraint::Horizontal { l: 0 },
                Constraint::Vertical { l: 1 },
                Constraint::Horizontal { l: 2 },
                Constraint::Vertical { l: 3 },
                Constraint::Length { l: 0, d: 60.0 },
                Constraint::Length { l: 1, d: 30.0 },
            ],
        }
    }

    fn close(a: DVec2, b: DVec2) -> bool {
        (a - b).length() < 1e-7
    }

    #[test]
    fn rectangle_fully_constrained() {
        let s = solve(&rect()).unwrap();
        assert_eq!(s.dof, 0);
        assert!(s.converged && s.residual < 1e-8);
        assert!(close(s.points[1], p(60.0, 0.0)));
        assert!(close(s.points[2], p(60.0, 30.0)));
        assert!(close(s.points[3], p(0.0, 30.0)));
    }

    #[test]
    fn rectangle_under_constrained_reports_dof() {
        let mut sk = rect();
        sk.constraints.pop(); // drop the height
        let s = solve(&sk).unwrap();
        assert_eq!(s.dof, 1);
        assert!(close(s.points[1], p(60.0, 0.0)));
        // height stays near the guess
        assert!((s.points[2].y - 29.0).abs() < 2.5);
    }

    #[test]
    fn no_constraints_is_all_dof() {
        let sk = Sketch { points: vec![p(1.0, 2.0), p(3.0, 4.0)], ..Default::default() };
        let s = solve(&sk).unwrap();
        assert_eq!(s.dof, 4);
        assert_eq!(s.points, sk.points);
    }

    #[test]
    fn over_constrained_conflict() {
        let mut sk = rect();
        sk.constraints.push(Constraint::Length { l: 2, d: 50.0 });
        assert!(matches!(solve(&sk), Err(SolveError::Conflict { .. })));
    }

    #[test]
    fn redundant_but_consistent_is_ok() {
        let mut sk = rect();
        sk.constraints.push(Constraint::Length { l: 2, d: 60.0 });
        sk.constraints.push(Constraint::Parallel { l1: 0, l2: 2 });
        let s = solve(&sk).unwrap();
        assert_eq!(s.dof, 0);
        assert!(close(s.points[2], p(60.0, 30.0)));
    }

    #[test]
    fn triangle_with_angle() {
        // a=(0,0) fixed, ab horizontal 10 long, angle(ab, ac) = 60deg, |ac| = 10 -> equilateral
        let sk = Sketch {
            points: vec![p(0.0, 0.0), p(9.0, 0.5), p(4.0, 7.0)],
            entities: vec![
                Entity::Line { a: 0, b: 1 },
                Entity::Line { a: 0, b: 2 },
                Entity::Line { a: 1, b: 2 },
            ],
            constraints: vec![
                Constraint::Fix { p: 0, at: p(0.0, 0.0) },
                Constraint::Horizontal { l: 0 },
                Constraint::Length { l: 0, d: 10.0 },
                Constraint::Angle { l1: 0, l2: 1, a: 60f64.to_radians() },
                Constraint::Length { l: 1, d: 10.0 },
            ],
        };
        let s = solve(&sk).unwrap();
        assert_eq!(s.dof, 0);
        assert!(close(s.points[1], p(10.0, 0.0)));
        assert!(close(s.points[2], p(5.0, 75f64.sqrt())));
        assert!(((s.points[2] - s.points[1]).length() - 10.0).abs() < 1e-7);
    }

    #[test]
    fn tangent_line_arc() {
        // Quarter-arc centre c=(0,0) radius 5 from s=(5,0) to e=(0,5); line from e going left,
        // tangent at e (horizontal line touching the top of the circle), 10 long.
        let sk = Sketch {
            points: vec![p(0.0, 0.0), p(4.8, 0.2), p(0.3, 4.7), p(-9.0, 5.4)],
            entities: vec![Entity::Arc { center: 0, start: 1, end: 2 }, Entity::Line { a: 2, b: 3 }],
            constraints: vec![
                Constraint::Fix { p: 0, at: p(0.0, 0.0) },
                Constraint::Fix { p: 1, at: p(5.0, 0.0) },
                Constraint::PointOn { p: 2, e: 0 },
                Constraint::Tangent { l: 1, e: 0 },
                Constraint::Length { l: 1, d: 10.0 },
                Constraint::Horizontal { l: 1 },
            ],
        };
        let s = solve(&sk).unwrap();
        assert!((s.radii[0] - 5.0).abs() < 1e-7, "{:?}", s);
        assert!(close(s.points[2], p(0.0, 5.0)), "{:?}", s.points[2]);
        assert!(close(s.points[3], p(-10.0, 5.0)), "{:?}", s.points[3]);
        assert_eq!(s.dof, 0);
    }

    #[test]
    fn circle_radius_and_tangent_line() {
        let sk = Sketch {
            points: vec![p(1.0, 1.0), p(-5.0, 2.0), p(5.0, 3.0)],
            entities: vec![Entity::Circle { center: 0, r: 2.0 }, Entity::Line { a: 1, b: 2 }],
            constraints: vec![
                Constraint::Fix { p: 0, at: p(0.0, 0.0) },
                Constraint::Radius { e: 0, r: 4.0 },
                Constraint::Horizontal { l: 1 },
                Constraint::Tangent { l: 1, e: 0 },
                Constraint::DistanceX { p1: 1, p2: 2, d: 10.0 },
                Constraint::Fix { p: 1, at: p(-5.0, 4.0) },
            ],
        };
        let s = solve(&sk).unwrap();
        assert!((s.radii[0] - 4.0).abs() < 1e-7);
        assert!(close(s.points[2], p(5.0, 4.0)));
        assert_eq!(s.dof, 0);
    }

    #[test]
    fn perpendicular_midpoint_equal_and_point_line() {
        let sk = Sketch {
            points: vec![p(0.0, 0.0), p(10.0, 1.0), p(5.0, 6.0), p(5.0, 1.0)],
            entities: vec![Entity::Line { a: 0, b: 1 }, Entity::Line { a: 2, b: 3 }],
            constraints: vec![
                Constraint::Fix { p: 0, at: p(0.0, 0.0) },
                Constraint::Horizontal { l: 0 },
                Constraint::Length { l: 0, d: 10.0 },
                Constraint::Midpoint { p: 3, l: 0 },
                Constraint::Perpendicular { l1: 0, l2: 1 },
                Constraint::PointLineDistance { p: 2, l: 0, d: 4.0 },
            ],
        };
        let s = solve(&sk).unwrap();
        assert_eq!(s.dof, 0);
        assert!(close(s.points[3], p(5.0, 0.0)));
        assert!(close(s.points[2], p(5.0, 4.0)));
    }

    #[test]
    fn bad_indices() {
        let sk = Sketch {
            points: vec![p(0.0, 0.0)],
            constraints: vec![Constraint::Coincident { p1: 0, p2: 3 }],
            ..Default::default()
        };
        assert!(matches!(solve(&sk), Err(SolveError::BadIndex(_))));
        let sk = Sketch {
            points: vec![p(0.0, 0.0), p(1.0, 0.0)],
            entities: vec![Entity::Line { a: 0, b: 1 }],
            constraints: vec![Constraint::Radius { e: 0, r: 1.0 }],
        };
        assert!(matches!(solve(&sk), Err(SolveError::BadIndex(_))));
    }
}
