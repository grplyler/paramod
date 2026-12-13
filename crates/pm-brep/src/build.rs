//! Shape IR -> truck solids.
use anyhow::{Result, anyhow, bail};
mod plates;
use glam::{DAffine2, DAffine3, DVec2, DVec3};
use pm_core::{Path2, Profile, Seg2, Shape};
use std::f64::consts::{PI, TAU};
use std::panic::{AssertUnwindSafe, catch_unwind};
use truck_modeling::{
    Curve, Matrix4, Point3, Rad, Shell, ShellCondition, Solid, Surface, Vector3, Wire, builder,
};
use truck_modeling::{Transformed, Transform};

/// One closed solid plus a conservative axis-aligned box (used to skip booleans between
/// disjoint bodies, which truck-shapeops handles poorly).
#[derive(Clone)]
pub(crate) struct Body {
    pub solid: Solid,
    pub lo: DVec3,
    pub hi: DVec3,
}

impl Body {
    fn overlaps(&self, o: &Body) -> bool {
        let e = 1e-9;
        self.lo.x <= o.hi.x + e
            && o.lo.x <= self.hi.x + e
            && self.lo.y <= o.hi.y + e
            && o.lo.y <= self.hi.y + e
            && self.lo.z <= o.hi.z + e
            && o.lo.z <= self.hi.z + e
    }
}

pub(crate) fn build_bodies(shape: &Shape) -> Result<Vec<Body>> {
    if shape.needs_sdf() {
        bail!("shape uses an SDF-only feature (fillet, shell, offset, blend, thread, twist or taper)");
    }
    let mut ops = 0usize;
    let bodies = shape_bodies(shape, &mut ops)?;
    for b in &bodies {
        for sh in b.solid.boundaries() {
            if sh.shell_condition() != ShellCondition::Closed {
                bail!("B-rep result is not a closed shell");
            }
        }
    }
    Ok(bodies)
}

const MAX_BOOLEANS: usize = 256;

fn shape_bodies(shape: &Shape, ops: &mut usize) -> Result<Vec<Body>> {
    Ok(match shape {
        Shape::Thread { .. } => bail!("helical thread requires SDF"),
        Shape::Hole(t) => {
            let e = t.overrun();
            let mut wall = t.tool_wall();
            wall.insert(0, DVec2::new(0.0, -e));
            wall.push(DVec2::new(0.0, t.height + e));
            revolve(&Profile::Polygon(wall), TAU, ops)?
        }
        Shape::Box { half } => {
            check_pos(&[half.x, half.y, half.z], "box size")?;
            let v = builder::vertex(p3(-*half));
            let e = builder::tsweep(&v, Vector3::unit_x() * (2.0 * half.x));
            let f = builder::tsweep(&e, Vector3::unit_y() * (2.0 * half.y));
            let s = builder::tsweep(&f, Vector3::unit_z() * (2.0 * half.z));
            vec![Body { solid: s, lo: -*half, hi: *half }]
        }
        Shape::Sphere { r } => {
            check_pos(&[*r], "sphere radius")?;
            let v = builder::vertex(Point3::new(0.0, 0.0, *r));
            let w: Wire = builder::rsweep(&v, Point3::new(0.0, 0.0, 0.0), Vector3::unit_y(), Rad(PI));
            let shell = builder::cone(&w, Vector3::unit_z(), Rad(TAU));
            let h = DVec3::splat(*r);
            vec![Body { solid: Solid::new(vec![shell]), lo: -h, hi: h }]
        }
        Shape::Cone { r1, r2, h } => {
            check_pos(&[*h], "cone height")?;
            if *r1 < 0.0 || *r2 < 0.0 || (*r1 <= 0.0 && *r2 <= 0.0) {
                bail!("cone radii must be >= 0 and not both zero");
            }
            let rm = r1.max(*r2);
            let (lo, hi) = (DVec3::new(-rm, -rm, 0.0), DVec3::new(rm, rm, *h));
            let solid = if (r1 - r2).abs() < 1e-12 {
                let v = builder::vertex(Point3::new(*r1, 0.0, 0.0));
                let w: Wire = builder::rsweep(&v, Point3::new(0.0, 0.0, 0.0), Vector3::unit_z(), Rad(TAU));
                let f = builder::try_attach_plane(&[w]).map_err(|e| anyhow!("cylinder: {e:?}"))?;
                builder::tsweep(&f, Vector3::unit_z() * *h)
            } else {
                let mut pts = vec![Point3::new(0.0, 0.0, 0.0)];
                if *r1 > 0.0 {
                    pts.push(Point3::new(*r1, 0.0, 0.0));
                }
                if *r2 > 0.0 {
                    pts.push(Point3::new(*r2, 0.0, *h));
                }
                pts.push(Point3::new(0.0, 0.0, *h));
                let vs: Vec<_> = pts.iter().map(|p| builder::vertex(*p)).collect();
                let w: Wire = vs.windows(2).map(|p| builder::line(&p[0], &p[1])).collect();
                // Bottom-to-top meridian sweeps inside-out.
                let mut s = Solid::new(vec![builder::cone(&w, Vector3::unit_z(), Rad(TAU))]);
                s.not();
                s
            };
            vec![Body { solid, lo, hi }]
        }
        Shape::Torus { major, minor } => {
            check_pos(&[*major, *minor], "torus radii")?;
            if minor >= major {
                bail!("torus minor radius must be smaller than the major radius");
            }
            let v = builder::vertex(Point3::new(*major, 0.0, *minor));
            let w: Wire = builder::rsweep(&v, Point3::new(*major, 0.0, 0.0), Vector3::unit_y(), Rad(TAU));
            let shell = builder::rsweep(&w, Point3::new(0.0, 0.0, 0.0), Vector3::unit_z(), Rad(TAU));
            let e = major + minor;
            vec![Body {
                solid: Solid::new(vec![shell]),
                lo: DVec3::new(-e, -e, -minor),
                hi: DVec3::new(e, e, *minor),
            }]
        }
        Shape::Extrude { profile, h, twist, scale } => {
            if *twist != 0.0 || *scale != 1.0 {
                bail!("twisted or tapered extrude needs the SDF backend");
            }
            check_pos(&[*h], "extrude height")?;
            extrude(profile, 0.0, *h, ops)?
        }
        Shape::Revolve { profile, angle } => {
            if *angle <= 0.0 {
                bail!("revolve angle must be positive");
            }
            revolve(profile, angle.min(TAU), ops)?
        }
        Shape::Union(cs) => {
            if let Some(plate) = plates::box_union(cs, ops)? {
                return Ok(plate);
            }
            let mut acc = Vec::new();
            for (i, c) in cs.iter().enumerate() {
                let b = shape_bodies(c, ops)?;
                acc = union(acc, b, ops)
                    .map_err(|e| e.context(crate::FailedOperand { key: format!("union:{c:?}"), operation: "union", index: i + 1 }))?;
            }
            acc
        }
        Shape::Diff(a, cs) => {
            if let Some(body) = plates::drill(a, cs, ops)? {
                return Ok(vec![body]);
            }
            let mut acc = shape_bodies(a, ops)?;
            for (i, c) in cs.iter().enumerate() {
                let b = shape_bodies(c, ops)?;
                acc = diff(acc, b, ops)
                    .map_err(|e| e.context(crate::FailedOperand { key: format!("difference:{c:?}"), operation: "difference", index: i + 2 }))?;
            }
            acc
        }
        Shape::Inter(cs) => {
            let mut it = cs.iter();
            let Some(first) = it.next() else { return Ok(Vec::new()) };
            let mut acc = shape_bodies(first, ops)?;
            for (i, c) in it.enumerate() {
                let b = shape_bodies(c, ops)?;
                acc = inter(acc, b, ops).map_err(|e| {
                    e.context(crate::FailedOperand { key: format!("intersection:{c:?}"), operation: "intersection", index: i + 2 })
                })?;
            }
            acc
        }
        Shape::Transform(m, c) => shape_bodies(c, ops)?.into_iter().map(|b| transform(&b, m)).collect::<Result<_>>()?,
        Shape::Fillet { .. } | Shape::Shell { .. } | Shape::Offset { .. } | Shape::Blend { .. } => {
            bail!("SDF-only feature")
        }
    })
}

fn check_pos(v: &[f64], what: &str) -> Result<()> {
    if v.iter().all(|x| x.is_finite() && *x > 0.0) { Ok(()) } else { bail!("{what} must be positive") }
}

fn p3(v: DVec3) -> Point3 {
    Point3::new(v.x, v.y, v.z)
}

fn mat4(m: &DAffine3) -> Matrix4 {
    let c = glam::DMat4::from(*m).to_cols_array();
    Matrix4::new(
        c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7], c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15],
    )
}

/// Largest scale factor of the linear part of `m` (its spectral norm), by power iteration.
fn linear_scale(m: &DAffine3) -> f64 {
    let a = m.matrix3;
    let ata = a.transpose() * a;
    let mut v = DVec3::new(1.0, 0.7, 0.4).normalize();
    let mut l = 0.0;
    for _ in 0..40 {
        let w = ata * v;
        l = w.length();
        if l < 1e-300 {
            break;
        }
        v = w / l;
    }
    l.sqrt()
}

/// `builder::transformed` for a solid, with its own transform of intersection curves. Truck's
/// scales the curve tolerance by the 4x4 operator norm (a quartic eigenvalue solve) of the matrix
/// *including its translation*, and that solver does not terminate for some translations (the
/// caster example's fork moved to y = 365 never returns), so a placed instance hung until the
/// B-rep cap. Only the tolerance needs a scale, and the linear part's scale is the right one.
fn transform_solid(solid: &Solid, m: &DAffine3) -> Solid {
    let mat = mat4(m);
    let scale = linear_scale(m);
    solid.mapped(
        &move |pt: &Point3| mat.transform_point(*pt),
        &move |c: &Curve| match c {
            Curve::IntersectionCurve(ic) => {
                let mut ic = ic.clone();
                let e = ic.editor();
                e.surface0.transform_by(mat);
                e.surface1.transform_by(mat);
                e.leader.transform_by(mat);
                *e.tol *= scale;
                Curve::IntersectionCurve(ic)
            }
            c => c.transformed(mat),
        },
        &move |s: &Surface| s.transformed(mat),
    )
}

fn transform(b: &Body, m: &DAffine3) -> Result<Body> {
    let det = m.matrix3.determinant();
    if !det.is_finite() || det.abs() < 1e-12 {
        bail!("degenerate transform");
    }
    let mut solid = transform_solid(&b.solid, m);
    if det < 0.0 {
        solid.not();
    }
    let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    for i in 0..8 {
        let c = DVec3::new(
            if i & 1 == 0 { b.lo.x } else { b.hi.x },
            if i & 2 == 0 { b.lo.y } else { b.hi.y },
            if i & 4 == 0 { b.lo.z } else { b.hi.z },
        );
        let p = m.transform_point3(c);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    Ok(Body { solid, lo, hi })
}

/// A body moved by `m` (the same step `Shape::Transform` takes inside a build).
pub(crate) fn place_body(b: &Body, m: &DAffine3) -> Result<Body> {
    transform(b, m)
}

fn tol_for(a: &Body, b: &Body) -> f64 {
    let d = (a.hi - a.lo).max(b.hi - b.lo).length();
    (d * 2e-3).clamp(1e-3, 0.5)
}

fn bump(ops: &mut usize) -> Result<()> {
    *ops += 1;
    if *ops > MAX_BOOLEANS { bail!("too many B-rep booleans") } else { Ok(()) }
}

fn closed(s: &Solid) -> bool {
    s.boundaries().iter().all(|sh| sh.shell_condition() == ShellCondition::Closed)
}

/// truck-shapeops is sensitive to operand order and tolerance (coplanar faces especially): try a
/// few combinations before giving up.
fn retry(f: impl Fn(f64) -> Option<Solid>, g: impl Fn(f64) -> Option<Solid>, tol: f64) -> Option<Solid> {
    for t in [tol, tol * 0.25, tol * 4.0] {
        for (k, h) in [&f as &dyn Fn(f64) -> Option<Solid>, &g].into_iter().enumerate() {
            let r = catch_unwind(AssertUnwindSafe(|| h(t))).ok().flatten().filter(closed);
            if std::env::var_os("PM_BREP_DEBUG").is_some() {
                eprintln!("boolean try tol={t} order={k}: {}", r.is_some());
            }
            if r.is_some() {
                return r;
            }
        }
    }
    None
}

fn union(mut acc: Vec<Body>, add: Vec<Body>, ops: &mut usize) -> Result<Vec<Body>> {
    for b in add {
        let (hit, rest): (Vec<Body>, Vec<Body>) = acc.into_iter().partition(|a| a.overlaps(&b));
        acc = rest;
        let mut cur = b;
        for a in hit {
            bump(ops)?;
            let tol = tol_for(&a, &cur);
            let s = retry(|t| truck_shapeops::or(&a.solid, &cur.solid, t), |t| truck_shapeops::or(&cur.solid, &a.solid, t), tol)
                .ok_or_else(|| anyhow!("B-rep union failed"))?;
            cur = Body { solid: s, lo: a.lo.min(cur.lo), hi: a.hi.max(cur.hi) };
        }
        acc.push(cur);
    }
    Ok(acc)
}

fn diff(acc: Vec<Body>, sub: Vec<Body>, ops: &mut usize) -> Result<Vec<Body>> {
    let mut out = acc;
    for b in sub {
        let mut neg = b.solid.clone();
        neg.not();
        let mut next = Vec::new();
        for a in out {
            if !a.overlaps(&b) {
                next.push(a);
                continue;
            }
            bump(ops)?;
            let tol = tol_for(&a, &b);
            let s = retry(|t| truck_shapeops::and(&a.solid, &neg, t), |t| truck_shapeops::and(&neg, &a.solid, t), tol)
                .ok_or_else(|| anyhow!("B-rep difference failed"))?;
            if !s.boundaries().is_empty() {
                next.push(Body { solid: s, lo: a.lo, hi: a.hi });
            }
        }
        out = next;
    }
    Ok(out)
}

fn inter(acc: Vec<Body>, with: Vec<Body>, ops: &mut usize) -> Result<Vec<Body>> {
    let mut out = Vec::new();
    for a in &acc {
        for b in &with {
            if !a.overlaps(b) {
                continue;
            }
            bump(ops)?;
            let tol = tol_for(a, b);
            let s = retry(|t| truck_shapeops::and(&a.solid, &b.solid, t), |t| truck_shapeops::and(&b.solid, &a.solid, t), tol)
                .ok_or_else(|| anyhow!("B-rep intersection failed"))?;
            if !s.boundaries().is_empty() {
                out.push(Body { solid: s, lo: a.lo.max(b.lo), hi: a.hi.min(b.hi) });
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- profiles

/// Closed loop: segment i runs pts[i] -> pts[i+1 mod n]; `None` = line, `Some((center, ccw))` = arc.
#[derive(Clone, Debug)]
pub(crate) struct Lp {
    pub pts: Vec<DVec2>,
    pub segs: Vec<Option<(DVec2, bool)>>,
}

/// One face: CCW outer loop and CW holes.
#[derive(Clone, Debug)]
pub(crate) struct Region {
    pub outer: Lp,
    pub holes: Vec<Lp>,
}

const EPS: f64 = 1e-9;

struct LpBuilder {
    lp: Lp,
    first: DVec2,
}

impl LpBuilder {
    fn new(p: DVec2) -> Self {
        Self { lp: Lp { pts: vec![p], segs: Vec::new() }, first: p }
    }
    fn push(&mut self, to: DVec2, arc: Option<(DVec2, bool)>) {
        let last = *self.lp.pts.last().unwrap();
        if (to - last).length() < 1e-9 {
            if let Some((c, ccw)) = arc.filter(|(c, _)| (last - *c).length() > 1e-9) {
                // A full circle cannot be one edge: split at the far point.
                self.lp.segs.push(Some((c, ccw)));
                self.lp.pts.push(2.0 * c - last);
                self.lp.segs.push(Some((c, ccw)));
                self.lp.pts.push(to);
            }
            return;
        }
        self.lp.segs.push(arc);
        self.lp.pts.push(to);
    }
    fn finish(mut self) -> Result<Lp> {
        let last = *self.lp.pts.last().unwrap();
        if (last - self.first).length() < 1e-9 {
            self.lp.pts.pop();
        } else {
            self.lp.segs.push(None);
        }
        if self.lp.pts.len() < 2 || (self.lp.pts.len() == 2 && self.lp.segs.iter().all(Option::is_none)) {
            bail!("degenerate profile");
        }
        Ok(self.lp)
    }
}

fn arc_mid(from: DVec2, to: DVec2, c: DVec2, ccw: bool) -> DVec2 {
    let r = 0.5 * ((from - c).length() + (to - c).length());
    let a0 = (from - c).to_angle();
    let a1 = (to - c).to_angle();
    let sweep = if ccw { (a1 - a0).rem_euclid(TAU) } else { -(a0 - a1).rem_euclid(TAU) };
    let sweep = if sweep.abs() < 1e-12 { if ccw { TAU } else { -TAU } } else { sweep };
    let m = a0 + 0.5 * sweep;
    c + r * DVec2::new(m.cos(), m.sin())
}

impl Lp {
    /// Points along the loop, arcs sampled.
    pub fn sample(&self) -> Vec<DVec2> {
        let n = self.pts.len();
        let mut out = Vec::new();
        for i in 0..n {
            let (a, b) = (self.pts[i], self.pts[(i + 1) % n]);
            out.push(a);
            if let Some((c, ccw)) = self.segs[i] {
                let r = (a - c).length();
                let a0 = (a - c).to_angle();
                let a1 = (b - c).to_angle();
                let sweep = if ccw { (a1 - a0).rem_euclid(TAU) } else { -(a0 - a1).rem_euclid(TAU) };
                for k in 1..16 {
                    let t = a0 + sweep * k as f64 / 16.0;
                    out.push(c + r * DVec2::new(t.cos(), t.sin()));
                }
            }
        }
        out
    }
    fn area(&self) -> f64 {
        let s = self.sample();
        let n = s.len();
        (0..n).map(|i| s[i].perp_dot(s[(i + 1) % n])).sum::<f64>() * 0.5
    }
    fn reversed(&self) -> Lp {
        let n = self.pts.len();
        let mut pts = vec![self.pts[0]];
        pts.extend(self.pts[1..].iter().rev());
        let segs = (0..n).map(|j| self.segs[n - 1 - j].map(|(c, ccw)| (c, !ccw))).collect();
        Lp { pts, segs }
    }
    fn oriented(self, ccw: bool) -> Lp {
        if (self.area() > 0.0) == ccw { self } else { self.reversed() }
    }
    fn bbox(&self) -> (DVec2, DVec2) {
        let (mut lo, mut hi) = (DVec2::splat(f64::INFINITY), DVec2::splat(f64::NEG_INFINITY));
        for p in self.sample() {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        (lo, hi)
    }
    fn map(&self, m: &DAffine2) -> Result<Lp> {
        let has_arc = self.segs.iter().any(Option::is_some);
        let det = m.matrix2.determinant();
        if has_arc {
            let (a, b) = (m.matrix2.x_axis, m.matrix2.y_axis);
            if (a.length() - b.length()).abs() > 1e-9 * a.length().max(1.0) || a.dot(b).abs() > 1e-9 * a.length_squared().max(1.0)
            {
                bail!("non-uniform scale of an arc profile");
            }
        }
        let flip = det < 0.0;
        Ok(Lp {
            pts: self.pts.iter().map(|p| m.transform_point2(*p)).collect(),
            segs: self.segs.iter().map(|s| s.map(|(c, ccw)| (m.transform_point2(c), ccw ^ flip))).collect(),
        })
    }
}

fn point_in(poly: &[DVec2], p: DVec2) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn bb_disjoint(a: (DVec2, DVec2), b: (DVec2, DVec2)) -> bool {
    a.1.x < b.0.x || b.1.x < a.0.x || a.1.y < b.0.y || b.1.y < a.0.y
}

pub(crate) fn path_loop(p: &Path2) -> Result<Lp> {
    let mut b = LpBuilder::new(p.start);
    for s in &p.segs {
        match *s {
            Seg2::Line { to } => b.push(to, None),
            Seg2::Arc { to, center, ccw } => b.push(to, Some((center, ccw))),
        }
    }
    b.finish()
}

/// Regions of a profile when it is expressible as disjoint faces with holes; `Ok(None)` when it
/// needs real 2D booleans (callers then do them in 3D).
pub(crate) fn regions(p: &Profile) -> Result<Option<Vec<Region>>> {
    let simple = |lp: Lp| Ok(Some(vec![Region { outer: lp.oriented(true), holes: Vec::new() }]));
    match p {
        Profile::Rect { half, radius } => {
            if !(half.x > 0.0 && half.y > 0.0) {
                bail!("rect size must be positive");
            }
            let r = radius.clamp(0.0, half.x.min(half.y));
            let (hx, hy) = (half.x, half.y);
            if r <= EPS {
                let mut b = LpBuilder::new(DVec2::new(-hx, -hy));
                b.push(DVec2::new(hx, -hy), None);
                b.push(DVec2::new(hx, hy), None);
                b.push(DVec2::new(-hx, hy), None);
                return simple(b.finish()?);
            }
            let mut b = LpBuilder::new(DVec2::new(-hx + r, -hy));
            b.push(DVec2::new(hx - r, -hy), None);
            b.push(DVec2::new(hx, -hy + r), Some((DVec2::new(hx - r, -hy + r), true)));
            b.push(DVec2::new(hx, hy - r), None);
            b.push(DVec2::new(hx - r, hy), Some((DVec2::new(hx - r, hy - r), true)));
            b.push(DVec2::new(-hx + r, hy), None);
            b.push(DVec2::new(-hx, hy - r), Some((DVec2::new(-hx + r, hy - r), true)));
            b.push(DVec2::new(-hx, -hy + r), None);
            b.push(DVec2::new(-hx + r, -hy), Some((DVec2::new(-hx + r, -hy + r), true)));
            simple(b.finish()?)
        }
        Profile::Circle { r } => {
            if *r <= 0.0 {
                bail!("circle radius must be positive");
            }
            let mut b = LpBuilder::new(DVec2::new(*r, 0.0));
            b.push(DVec2::new(-*r, 0.0), Some((DVec2::ZERO, true)));
            b.push(DVec2::new(*r, 0.0), Some((DVec2::ZERO, true)));
            simple(b.finish()?)
        }
        Profile::Polygon(pts) => {
            if pts.len() < 3 {
                bail!("polygon needs at least 3 points");
            }
            let mut b = LpBuilder::new(pts[0]);
            for p in &pts[1..] {
                b.push(*p, None);
            }
            simple(b.finish()?)
        }
        Profile::Path(p) => simple(path_loop(p)?),
        Profile::Union(ps) => {
            let mut all: Vec<Region> = Vec::new();
            for c in ps {
                let Some(rs) = regions(c)? else { return Ok(None) };
                for r in rs {
                    let bb = r.outer.bbox();
                    if all.iter().any(|o| !bb_disjoint(o.outer.bbox(), bb)) {
                        return Ok(None);
                    }
                    all.push(r);
                }
            }
            Ok(Some(all))
        }
        Profile::Diff(a, hs) => {
            let Some(mut base) = regions(a)? else { return Ok(None) };
            if base.len() != 1 || !base[0].holes.is_empty() {
                return Ok(None);
            }
            let outer_s = base[0].outer.sample();
            let mut holes: Vec<Lp> = Vec::new();
            for h in hs {
                let Some(rs) = regions(h)? else { return Ok(None) };
                for r in rs {
                    if !r.holes.is_empty() {
                        return Ok(None);
                    }
                    let s = r.outer.sample();
                    if !s.iter().all(|p| point_in(&outer_s, *p)) || !outer_s.iter().all(|p| !point_in(&s, *p)) {
                        return Ok(None);
                    }
                    let bb = r.outer.bbox();
                    if holes.iter().any(|o| !bb_disjoint(o.bbox(), bb)) {
                        return Ok(None);
                    }
                    holes.push(r.outer.oriented(false));
                }
            }
            base[0].holes = holes;
            Ok(Some(base))
        }
        Profile::Inter(_) => Ok(None),
        Profile::Offset(..) => bail!("profile offset needs the SDF backend"),
        Profile::Transform(m, c) => {
            let Some(rs) = regions(c)? else { return Ok(None) };
            rs.into_iter()
                .map(|r| {
                    Ok(Region {
                        outer: r.outer.map(m)?.oriented(true),
                        holes: r.holes.iter().map(|h| Ok(h.map(m)?.oriented(false))).collect::<Result<_>>()?,
                    })
                })
                .collect::<Result<Vec<_>>>()
                .map(Some)
        }
    }
}

fn wire(lp: &Lp, map: &dyn Fn(DVec2) -> Point3) -> Wire {
    let n = lp.pts.len();
    let vs: Vec<_> = lp.pts.iter().map(|p| builder::vertex(map(*p))).collect();
    (0..n)
        .map(|i| {
            let (a, b) = (&vs[i], &vs[(i + 1) % n]);
            match lp.segs[i] {
                None => builder::line(a, b),
                Some((c, ccw)) => builder::circle_arc(a, b, map(arc_mid(lp.pts[i], lp.pts[(i + 1) % n], c, ccw))),
            }
        })
        .collect()
}

fn region_bbox(r: &Region) -> (DVec2, DVec2) {
    r.outer.bbox()
}

fn xy(p: DVec2) -> Point3 {
    Point3::new(p.x, p.y, 0.0)
}

fn extrude(p: &Profile, z0: f64, h: f64, ops: &mut usize) -> Result<Vec<Body>> {
    if let Some(rs) = regions(p)? {
        let mut out = Vec::new();
        for r in &rs {
            let mut ws = vec![wire(&r.outer, &xy)];
            ws.extend(r.holes.iter().map(|hl| wire(hl, &xy)));
            let f = builder::try_attach_plane(&ws).map_err(|e| anyhow!("profile face: {e:?}"))?;
            let mut s = builder::tsweep(&f, Vector3::unit_z() * h);
            if z0 != 0.0 {
                s = builder::translated(&s, Vector3::new(0.0, 0.0, z0));
            }
            let (lo, hi) = region_bbox(r);
            out.push(Body { solid: s, lo: lo.extend(z0), hi: hi.extend(z0 + h) });
        }
        return Ok(out);
    }
    // Needs 2D booleans: do them in 3D, cutting tools made taller to avoid coplanar caps.
    let e = h * 0.05 + 1e-3;
    match p {
        Profile::Union(ps) => {
            let mut acc = Vec::new();
            for c in ps {
                let b = extrude(c, z0, h, ops)?;
                acc = union(acc, b, ops)?;
            }
            Ok(acc)
        }
        Profile::Diff(a, hs) => {
            let mut acc = extrude(a, z0, h, ops)?;
            for c in hs {
                let b = extrude(c, z0 - e, h + 2.0 * e, ops)?;
                acc = diff(acc, b, ops)?;
            }
            Ok(acc)
        }
        Profile::Inter(ps) => {
            let mut it = ps.iter();
            let Some(first) = it.next() else { return Ok(Vec::new()) };
            let mut acc = extrude(first, z0, h, ops)?;
            for c in it {
                let b = extrude(c, z0 - e, h + 2.0 * e, ops)?;
                acc = inter(acc, b, ops)?;
            }
            Ok(acc)
        }
        Profile::Transform(m, c) => {
            let m3 = DAffine3::from_cols(
                m.matrix2.x_axis.extend(0.0),
                m.matrix2.y_axis.extend(0.0),
                DVec3::Z,
                m.translation.extend(0.0),
            );
            extrude(c, z0, h, ops)?.into_iter().map(|b| transform(&b, &m3)).collect()
        }
        _ => bail!("unsupported profile for B-rep extrude"),
    }
}

fn revolve(p: &Profile, angle: f64, ops: &mut usize) -> Result<Vec<Body>> {
    let full = angle >= TAU - 1e-9;
    let ang = if full { TAU } else { angle };
    let xz = |q: DVec2| Point3::new(q.x, 0.0, q.y);
    if let Some(rs) = regions(p)? {
        let mut out = Vec::new();
        for r in &rs {
            let (lo, hi) = region_bbox(r);
            if lo.x < -1e-9 {
                bail!("revolve profile crosses the axis (x < 0)");
            }
            let rad = hi.x;
            let bb = (DVec3::new(-rad, -rad, lo.y), DVec3::new(rad, rad, hi.y));
            let solid = if lo.x > 1e-9 {
                let mut ws = vec![wire(&r.outer, &xz)];
                ws.extend(r.holes.iter().map(|hl| wire(hl, &xz)));
                let f = builder::try_attach_plane(&ws).map_err(|e| anyhow!("profile face: {e:?}"))?;
                // A CCW (r, z) face swept about +Z comes out inside-out.
                let mut s = builder::rsweep(&f, Point3::new(0.0, 0.0, 0.0), Vector3::unit_z(), Rad(ang));
                s.not();
                s
            } else {
                if !full || !r.holes.is_empty() {
                    bail!("partial revolve of a profile touching the axis is not supported by B-rep");
                }
                let mut s = Solid::new(vec![axis_cone(&r.outer, &xz)?]);
                s.not();
                s
            };
            out.push(Body { solid, lo: bb.0, hi: bb.1 });
        }
        return Ok(out);
    }
    match p {
        Profile::Union(ps) => {
            let mut acc = Vec::new();
            for c in ps {
                let b = revolve(c, angle, ops)?;
                acc = union(acc, b, ops)?;
            }
            Ok(acc)
        }
        Profile::Diff(a, hs) => {
            let mut acc = revolve(a, angle, ops)?;
            for c in hs {
                let b = revolve(c, angle, ops)?;
                acc = diff(acc, b, ops)?;
            }
            Ok(acc)
        }
        Profile::Inter(ps) => {
            let mut it = ps.iter();
            let Some(first) = it.next() else { return Ok(Vec::new()) };
            let mut acc = revolve(first, angle, ops)?;
            for c in it {
                let b = revolve(c, angle, ops)?;
                acc = inter(acc, b, ops)?;
            }
            Ok(acc)
        }
        _ => bail!("unsupported profile for B-rep revolve"),
    }
}

/// Full revolve of a CCW loop that has exactly one segment on the axis (x = 0): open the loop
/// there and sweep the rest with `builder::cone`, which closes the poles.
fn axis_cone(lp: &Lp, map: &dyn Fn(DVec2) -> Point3) -> Result<Shell> {
    let n = lp.pts.len();
    let on = |p: DVec2| p.x.abs() < 1e-9;
    let axis_segs: Vec<usize> =
        (0..n).filter(|&i| lp.segs[i].is_none() && on(lp.pts[i]) && on(lp.pts[(i + 1) % n])).collect();
    let touching = lp.pts.iter().filter(|p| on(**p)).count();
    if axis_segs.len() != 1 || touching != 2 {
        bail!("revolve profile must touch the axis along exactly one straight segment");
    }
    let k = axis_segs[0];
    // Open chain from pts[k+1] around to pts[k].
    let idx: Vec<usize> = (0..n).map(|j| (k + 1 + j) % n).collect();
    let vs: Vec<_> = idx.iter().map(|&i| builder::vertex(map(lp.pts[i]))).collect();
    let w: Wire = (0..n - 1)
        .map(|j| {
            let i = idx[j];
            let (a, b) = (&vs[j], &vs[j + 1]);
            match lp.segs[i] {
                None => builder::line(a, b),
                Some((c, ccw)) => builder::circle_arc(a, b, map(arc_mid(lp.pts[i], lp.pts[(i + 1) % n], c, ccw))),
            }
        })
        .collect();
    Ok(builder::cone(&w, Vector3::unit_z(), Rad(TAU)))
}
