//! Compiled SDF tree: the `Shape` IR lowered once (inverse transforms, profile segments) so the
//! mesher can evaluate it millions of times cheaply.
use pm_core::glam::{DAffine2, DAffine3, DMat2, DVec2, DVec3};
use pm_core::{Profile, Seg2, Shape};
use std::f64::consts::TAU;

/// Distance reported for an empty solid.
pub(crate) const FAR: f64 = 1e30;

#[derive(Debug)]
pub(crate) enum Seg {
    Line(DVec2, DVec2),
    /// Circle `c`,`r`; starts at angle `a0`, sweeps `sweep` (signed, ccw positive); endpoints p0, p1.
    Arc { c: DVec2, r: f64, a0: f64, sweep: f64, p0: DVec2, p1: DVec2 },
}

impl Seg {
    fn dist(&self, p: DVec2) -> f64 {
        match *self {
            Seg::Line(a, b) => {
                let ab = b - a;
                let l2 = ab.length_squared();
                let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
                (p - (a + ab * t)).length()
            }
            Seg::Arc { c, r, a0, sweep, p0, p1 } => {
                let q = p - c;
                let t = ((q.y.atan2(q.x) - a0) * sweep.signum()).rem_euclid(TAU);
                if t <= sweep.abs() { (q.length() - r).abs() } else { (p - p0).length().min((p - p1).length()) }
            }
        }
    }
}

/// Compiled 2D profile.
#[derive(Debug)]
pub(crate) enum P2 {
    Empty,
    Rect { half: DVec2, radius: f64 },
    Circle { r: f64 },
    /// Exact distance from `segs`, sign from even-odd crossings of `ring` (arcs finely sampled).
    Poly { segs: Vec<Seg>, ring: Vec<DVec2> },
    Union(Vec<P2>),
    Diff(Box<P2>, Vec<P2>),
    Inter(Vec<P2>),
    Offset(Box<P2>, f64),
    Xf { inv: DAffine2, s: f64, child: Box<P2> },
}

fn arc_seg(from: DVec2, to: DVec2, c: DVec2, ccw: bool) -> Seg {
    let r = 0.5 * ((from - c).length() + (to - c).length());
    let a0 = (from - c).y.atan2((from - c).x);
    let a1 = (to - c).y.atan2((to - c).x);
    let full = (from - to).length() <= 1e-12 * (1.0 + r);
    let sweep = if full {
        if ccw { TAU } else { -TAU }
    } else if ccw {
        let s = (a1 - a0).rem_euclid(TAU);
        if s == 0.0 { TAU } else { s }
    } else {
        let s = (a0 - a1).rem_euclid(TAU);
        -(if s == 0.0 { TAU } else { s })
    };
    Seg::Arc { c, r, a0, sweep, p0: from, p1: to }
}

impl P2 {
    pub(crate) fn compile(p: &Profile, fillet: f64) -> P2 {
        match p {
            Profile::Rect { half, radius } => {
                let half = half.abs();
                let m = half.min_element();
                if m <= 0.0 {
                    return P2::Empty;
                }
                P2::Rect { half, radius: radius.max(fillet).clamp(0.0, m) }
            }
            Profile::Circle { r } => {
                if *r > 0.0 { P2::Circle { r: *r } } else { P2::Empty }
            }
            Profile::Polygon(pts) => {
                if pts.len() < 3 {
                    return P2::Empty;
                }
                let n = pts.len();
                let segs = (0..n).map(|i| Seg::Line(pts[i], pts[(i + 1) % n])).collect();
                P2::Poly { segs, ring: pts.clone() }
            }
            Profile::Path(path) => {
                let mut segs = Vec::new();
                let mut ring = vec![path.start];
                let mut cur = path.start;
                for s in &path.segs {
                    match *s {
                        Seg2::Line { to } => {
                            if to != cur {
                                segs.push(Seg::Line(cur, to));
                                ring.push(to);
                            }
                            cur = to;
                        }
                        Seg2::Arc { to, center, ccw } => {
                            let seg = arc_seg(cur, to, center, ccw);
                            if let Seg::Arc { c, r, a0, sweep, .. } = seg {
                                let n = ((sweep.abs() / (TAU / 360.0)).ceil() as usize).clamp(2, 4096);
                                for k in 1..n {
                                    let a = a0 + sweep * k as f64 / n as f64;
                                    ring.push(c + r * DVec2::new(a.cos(), a.sin()));
                                }
                                ring.push(to);
                            }
                            segs.push(seg);
                            cur = to;
                        }
                    }
                }
                if cur != path.start {
                    segs.push(Seg::Line(cur, path.start));
                }
                if ring.last() == Some(&path.start) && ring.len() > 1 {
                    ring.pop();
                }
                if segs.is_empty() || ring.len() < 2 {
                    return P2::Empty;
                }
                P2::Poly { segs, ring }
            }
            Profile::Union(c) => P2::Union(c.iter().map(|p| P2::compile(p, fillet)).collect()),
            Profile::Diff(a, c) => {
                P2::Diff(Box::new(P2::compile(a, fillet)), c.iter().map(|p| P2::compile(p, fillet)).collect())
            }
            Profile::Inter(c) => P2::Inter(c.iter().map(|p| P2::compile(p, fillet)).collect()),
            Profile::Offset(c, d) => P2::Offset(Box::new(P2::compile(c, fillet)), *d),
            Profile::Transform(t, c) => {
                let m = t.matrix2;
                if m.determinant().abs() < 1e-18 || !m.is_finite() {
                    return P2::Empty;
                }
                P2::Xf { inv: t.inverse(), s: sigma_min2(m), child: Box::new(P2::compile(c, fillet)) }
            }
        }
    }

    pub(crate) fn eval(&self, p: DVec2) -> f64 {
        match self {
            P2::Empty => FAR,
            P2::Rect { half, radius } => {
                let q = p.abs() - *half + DVec2::splat(*radius);
                q.max(DVec2::ZERO).length() + q.x.max(q.y).min(0.0) - radius
            }
            P2::Circle { r } => p.length() - r,
            P2::Poly { segs, ring } => {
                let d = segs.iter().fold(f64::INFINITY, |m, s| m.min(s.dist(p)));
                let mut inside = false;
                let n = ring.len();
                let mut j = n - 1;
                for i in 0..n {
                    let (a, b) = (ring[j], ring[i]);
                    if (a.y > p.y) != (b.y > p.y) {
                        let x = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
                        if p.x < x {
                            inside = !inside;
                        }
                    }
                    j = i;
                }
                if inside { -d } else { d }
            }
            P2::Union(c) => c.iter().fold(FAR, |m, s| m.min(s.eval(p))),
            P2::Diff(a, c) => c.iter().fold(a.eval(p), |m, s| m.max(-s.eval(p))),
            P2::Inter(c) => {
                if c.is_empty() {
                    FAR
                } else {
                    c.iter().fold(-FAR, |m, s| m.max(s.eval(p)))
                }
            }
            P2::Offset(c, d) => c.eval(p) - d,
            P2::Xf { inv, s, child } => child.eval(inv.transform_point2(p)) * s,
        }
    }

    /// Largest distance of the profile from the origin (for twist bounds / Lipschitz).
    fn rmax(&self) -> f64 {
        match self {
            P2::Empty => 0.0,
            P2::Rect { half, .. } => half.length(),
            P2::Circle { r } => *r,
            P2::Poly { ring, segs } => {
                let mut m = ring.iter().fold(0.0f64, |m, q| m.max(q.length()));
                for s in segs {
                    if let Seg::Arc { c, r, .. } = s {
                        m = m.max(c.length() + r);
                    }
                }
                m
            }
            P2::Union(c) | P2::Inter(c) => c.iter().fold(0.0, |m, s| m.max(s.rmax())),
            P2::Diff(a, _) => a.rmax(),
            P2::Offset(c, d) => c.rmax() + d.max(0.0),
            P2::Xf { inv, child, .. } => {
                let f = inv.inverse();
                let r = child.rmax();
                f.translation.length() + r * sigma_max2(f.matrix2)
            }
        }
    }
}

fn sym2_eigs(m: DMat2) -> (f64, f64) {
    let (a, b, d) = (m.x_axis.x, m.y_axis.x, m.y_axis.y);
    let tr = a + d;
    let disc = (((a - d) * 0.5).powi(2) + b * b).sqrt();
    (tr * 0.5 - disc, tr * 0.5 + disc)
}

fn sigma_min2(m: DMat2) -> f64 {
    sym2_eigs(m.transpose() * m).0.max(0.0).sqrt()
}

fn sigma_max2(m: DMat2) -> f64 {
    sym2_eigs(m.transpose() * m).1.max(0.0).sqrt()
}

/// Compiled 3D node.
#[derive(Debug)]
pub(crate) enum Node {
    Thread { radius: f64, pitch: f64, depth: f64, h: f64, lip: f64 },
    Empty,
    Box { half: DVec3, rr: f64 },
    Sphere { r: f64 },
    Cone { r1: f64, r2: f64, h: f64, rr: f64 },
    Torus { major: f64, minor: f64 },
    Extrude { p: P2, h: f64, twist: f64, scale: f64, lip: f64, rr: f64 },
    Revolve { p: P2, angle: Option<f64> },
    Union(Vec<Node>),
    Diff(Box<Node>, Vec<Node>),
    Inter(Vec<Node>),
    SUnion(Vec<Node>, f64),
    SDiff(Box<Node>, Vec<Node>, f64),
    SInter(Vec<Node>, f64),
    Xf { inv: DAffine3, s: f64, child: Box<Node> },
    Shell { t: f64, child: Box<Node> },
    Offset { d: f64, child: Box<Node> },
}

#[inline]
fn smin(a: f64, b: f64, k: f64) -> f64 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

#[inline]
fn smax(a: f64, b: f64, k: f64) -> f64 {
    -smin(-a, -b, k)
}

fn sd_box(p: DVec3, half: DVec3) -> f64 {
    let q = p.abs() - half;
    q.max(DVec3::ZERO).length() + q.x.max(q.y).max(q.z).min(0.0)
}

/// Capped cone centred on the origin along Z with half height `hh`, bottom radius `ra`, top `rb`.
fn sd_capped_cone(p: DVec3, hh: f64, ra: f64, rb: f64) -> f64 {
    let q = DVec2::new(p.truncate().length(), p.z);
    let k1 = DVec2::new(rb, hh);
    let k2 = DVec2::new(rb - ra, 2.0 * hh);
    let ca = DVec2::new(q.x - q.x.min(if q.y < 0.0 { ra } else { rb }), q.y.abs() - hh);
    let cb = q - k1 + k2 * ((k1 - q).dot(k2) / k2.length_squared()).clamp(0.0, 1.0);
    let s = if cb.x < 0.0 && ca.y < 0.0 { -1.0 } else { 1.0 };
    s * ca.length_squared().min(cb.length_squared()).sqrt()
}

fn sigma_min3(m: pm_core::glam::DMat3) -> f64 {
    crate::linalg::sym3_eigen(m.transpose() * m).0[0].max(0.0).sqrt()
}

impl Node {
    pub(crate) fn compile(s: &Shape) -> Node {
        Node::build(s, 0.0)
    }

    /// `f` is the active fillet radius (0 outside any `Fillet`).
    fn build(s: &Shape, f: f64) -> Node {
        let kids = |c: &[Shape]| c.iter().map(|s| Node::build(s, f)).collect::<Vec<_>>();
        match s {
            Shape::Hole(t) => {
                // Mirror the meridian across the axis, keeping the centre strictly
                // inside the cutter and avoiding seams at the top of the countersink.
                let mut wall = t.tool_wall();
                let reflected: Vec<_> = wall.iter().rev().map(|q| DVec2::new(-q.x, q.y)).collect();
                wall.extend(reflected);
                Node::Revolve { p: P2::compile(&Profile::Polygon(wall), f), angle: None }
            }
            Shape::Thread { radius, pitch, depth, h } => {
                let slope = 2.0 * depth / pitch.abs();
                let angular = 2.0 * depth / (TAU * (radius - depth));
                let lip = (1.0 + slope * slope + angular * angular).sqrt();
                Node::Thread { radius: *radius, pitch: *pitch, depth: *depth, h: *h, lip }
            }
            Shape::Box { half } => {
                let half = half.abs();
                if half.min_element() <= 0.0 {
                    return Node::Empty;
                }
                Node::Box { half, rr: f.clamp(0.0, half.min_element()) }
            }
            Shape::Sphere { r } => {
                if *r > 0.0 { Node::Sphere { r: *r } } else { Node::Empty }
            }
            Shape::Cone { r1, r2, h } => {
                let (r1, r2) = (r1.max(0.0), r2.max(0.0));
                if *h <= 0.0 || (r1 <= 0.0 && r2 <= 0.0) {
                    return Node::Empty;
                }
                Node::Cone { r1, r2, h: *h, rr: f.clamp(0.0, (0.5 * h).min(r1.max(r2)) * 0.999) }
            }
            Shape::Torus { major, minor } => {
                if *minor <= 0.0 { Node::Empty } else { Node::Torus { major: *major, minor: *minor } }
            }
            Shape::Extrude { profile, h, twist, scale } => {
                let p = P2::compile(profile, f);
                if *h <= 0.0 || matches!(p, P2::Empty) {
                    return Node::Empty;
                }
                let scale = if scale.is_finite() && *scale >= 0.0 { *scale } else { 1.0 };
                let r = p.rmax();
                let kt = r * twist / h;
                let ks = r * (scale - 1.0) / h;
                let lip = (1.0 + kt * kt + ks * ks).sqrt() / scale.min(1.0).max(1e-3).sqrt();
                Node::Extrude { p, h: *h, twist: *twist, scale, lip, rr: f.clamp(0.0, 0.499 * h) }
            }
            Shape::Revolve { profile, angle } => {
                let p = P2::compile(profile, f);
                if matches!(p, P2::Empty) || *angle == 0.0 {
                    return Node::Empty;
                }
                let a = angle.abs();
                Node::Revolve { p, angle: if a >= TAU - 1e-9 { None } else { Some(*angle) } }
            }
            Shape::Union(c) => {
                if f > 0.0 { Node::SUnion(kids(c), f) } else { Node::Union(kids(c)) }
            }
            Shape::Diff(a, c) => {
                let a = Box::new(Node::build(a, f));
                if f > 0.0 { Node::SDiff(a, kids(c), f) } else { Node::Diff(a, kids(c)) }
            }
            Shape::Inter(c) => {
                if f > 0.0 { Node::SInter(kids(c), f) } else { Node::Inter(kids(c)) }
            }
            Shape::Transform(t, c) => {
                let m = t.matrix3;
                if !m.is_finite() || m.determinant().abs() < 1e-18 {
                    return Node::Empty;
                }
                let s = sigma_min3(m);
                let smax = crate::linalg::sym3_eigen(m.transpose() * m).0[2].max(0.0).sqrt();
                // Fillet radius in the child's frame.
                let fl = if f > 0.0 { f / smax.max(1e-12) } else { 0.0 };
                Node::Xf { inv: t.inverse(), s, child: Box::new(Node::build(c, fl)) }
            }
            Shape::Fillet { r, child } => Node::build(child, r.max(0.0)),
            Shape::Shell { t, child } => {
                Node::Shell { t: t.abs(), child: Box::new(Node::build(child, f)) }
            }
            Shape::Offset { d, child } => Node::Offset { d: *d, child: Box::new(Node::build(child, f)) },
            Shape::Blend { k, children } => {
                if *k > 0.0 { Node::SUnion(kids(children), *k) } else { Node::Union(kids(children)) }
            }
        }
    }

    pub(crate) fn eval(&self, p: DVec3) -> f64 {
        match self {
            Node::Empty => FAR,
            Node::Box { half, rr } => sd_box(p, *half - DVec3::splat(*rr)) - rr,
            Node::Sphere { r } => p.length() - r,
            Node::Cone { r1, r2, h, rr } => {
                let hh = 0.5 * h - rr;
                let q = DVec3::new(p.x, p.y, p.z - 0.5 * h);
                if *rr > 0.0 {
                    sd_capped_cone(q, hh, (r1 - rr).max(0.0), (r2 - rr).max(0.0)) - rr
                } else {
                    sd_capped_cone(q, hh, *r1, *r2)
                }
            }
            Node::Thread { radius, pitch, depth, h, lip } => {
                let phase = p.z / pitch - p.y.atan2(p.x) / TAU;
                let groove = (phase - phase.round()).abs() * 2.0 * depth;
                let rho = p.truncate().length();
                // Clamp to the cylindrical core near the axis, where azimuth is singular.
                let wall = ((rho - radius + groove) / lip).min(rho - (radius - depth));
                wall.max((-p.z).max(p.z - h))
            }
            Node::Torus { major, minor } => {
                DVec2::new(p.truncate().length() - major, p.z).length() - minor
            }
            Node::Extrude { p: prof, h, twist, scale, lip, rr } => {
                let z = p.z.clamp(0.0, *h);
                let mut q = p.truncate();
                let mut sc = 1.0;
                if *twist != 0.0 {
                    let a = -twist * z / h;
                    let (s, c) = a.sin_cos();
                    q = DVec2::new(c * q.x - s * q.y, s * q.x + c * q.y);
                }
                if *scale != 1.0 {
                    sc = (1.0 + (scale - 1.0) * z / h).max(1e-6);
                    q /= sc;
                }
                let d2 = prof.eval(q) * sc;
                let wx = d2 + rr;
                let wy = (p.z - 0.5 * h).abs() - (0.5 * h - rr);
                let d = wx.max(wy).min(0.0) + DVec2::new(wx.max(0.0), wy.max(0.0)).length() - rr;
                if *lip != 1.0 { d / lip } else { d }
            }
            Node::Revolve { p: prof, angle } => {
                let d = prof.eval(DVec2::new(p.truncate().length(), p.z));
                match angle {
                    None => d,
                    Some(sa) => {
                        let (a, py) = if *sa < 0.0 { (-sa, -p.y) } else { (*sa, p.y) };
                        let d1 = -py;
                        let d2 = p.x * -a.sin() + py * a.cos();
                        let w = if a <= std::f64::consts::PI { d1.max(d2) } else { d1.min(d2) };
                        d.max(w)
                    }
                }
            }
            Node::Union(c) => c.iter().fold(FAR, |m, s| m.min(s.eval(p))),
            Node::Diff(a, c) => c.iter().fold(a.eval(p), |m, s| m.max(-s.eval(p))),
            Node::Inter(c) => {
                if c.is_empty() {
                    FAR
                } else {
                    c.iter().fold(-FAR, |m, s| m.max(s.eval(p)))
                }
            }
            Node::SUnion(c, k) => {
                let mut it = c.iter();
                match it.next() {
                    None => FAR,
                    Some(f) => it.fold(f.eval(p), |m, s| smin(m, s.eval(p), *k)),
                }
            }
            Node::SDiff(a, c, k) => c.iter().fold(a.eval(p), |m, s| smax(m, -s.eval(p), *k)),
            Node::SInter(c, k) => {
                let mut it = c.iter();
                match it.next() {
                    None => FAR,
                    Some(f) => it.fold(f.eval(p), |m, s| smax(m, s.eval(p), *k)),
                }
            }
            Node::Xf { inv, s, child } => {
                let d = child.eval(inv.transform_point3(p));
                if d >= FAR { d } else { d * s }
            }
            Node::Shell { t, child } => {
                let d = child.eval(p);
                d.max(-d - t)
            }
            Node::Offset { d, child } => child.eval(p) - d,
        }
    }
}
