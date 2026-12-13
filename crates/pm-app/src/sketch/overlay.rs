//! Where constraint glyphs and dimension graphics go on screen. Pure: given a doc and the view it
//! returns screen-space polylines and text boxes, placed clear of the geometry and of each other,
//! and answers "what is under this pixel". The painter only draws what this returns.
use super::expr::dim_label;
use super::model::*;
use pm_core::{SkConstraintKind as K, SkEntityKind as E, SketchDoc};

pub const TEXT_H: f64 = 16.0;
pub const GLYPH: f64 = 16.0;
const ARROW: f64 = 7.0;

pub fn text_w(s: &str) -> f64 {
    s.chars().count() as f64 * 6.1 + 10.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn around(c: V2, w: f64, h: f64) -> Rect {
        Rect { x0: c[0] - w / 2.0, y0: c[1] - h / 2.0, x1: c[0] + w / 2.0, y1: c[1] + h / 2.0 }
    }
    pub fn grow(self, d: f64) -> Rect {
        Rect { x0: self.x0 - d, y0: self.y0 - d, x1: self.x1 + d, y1: self.y1 + d }
    }
    pub fn center(&self) -> V2 {
        [(self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0]
    }
    pub fn contains(&self, p: V2) -> bool {
        p[0] >= self.x0 && p[0] <= self.x1 && p[1] >= self.y0 && p[1] <= self.y1
    }
    pub fn overlaps(&self, o: &Rect) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }
    /// Does the segment a-b touch the rectangle (Liang-Barsky)?
    pub fn hits_segment(&self, a: V2, b: V2) -> bool {
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        let d = sub(b, a);
        for (p, q) in [(-d[0], a[0] - self.x0), (d[0], self.x1 - a[0]), (-d[1], a[1] - self.y0), (d[1], self.y1 - a[1])] {
            if p.abs() < 1e-12 {
                if q < 0.0 {
                    return false;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    t0 = t0.max(r);
                } else {
                    t1 = t1.min(r);
                }
                if t0 > t1 {
                    return false;
                }
            }
        }
        true
    }
    pub fn hits_poly(&self, poly: &[V2]) -> bool {
        match poly {
            [] => false,
            [p] => self.contains(*p),
            _ => poly.windows(2).any(|w| self.hits_segment(w[0], w[1])),
        }
    }
}

/// One thing drawn for constraint `ci`: polylines (witness lines, dimension line, arrows, arcs) and
/// a text box (a glyph's letter or a dimension's value).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub ci: usize,
    pub lines: Vec<Vec<V2>>,
    pub text: String,
    pub rect: Rect,
    /// A dimension (value text) as opposed to a constraint glyph.
    pub dim: bool,
}

/// The geometry in screen space, as polylines (circles and arcs sampled).
pub fn geometry(doc: &SketchDoc, view: &View2) -> Vec<Vec<V2>> {
    let pos = positions(doc);
    let rad = radii(doc);
    let at = |n: &str| point_index(doc, n).map(|i| view.to_screen(pos[i]));
    let mut out = vec![];
    for (i, e) in doc.entities.iter().enumerate() {
        match &e.kind {
            E::Line { a, b } => {
                if let (Some(a), Some(b)) = (at(a), at(b)) {
                    out.push(vec![a, b]);
                }
            }
            E::Circle { center, .. } => {
                if let Some(c) = at(center) {
                    out.push(circle_screen(c, rad[i] * view.scale, 0.0, std::f64::consts::TAU, 48));
                }
            }
            E::Arc { center, start, end } => {
                if let (Some(c), Some(s), Some(e)) = (at(center), at(start), at(end)) {
                    let (wc, ws, we) = (view.to_world(c), view.to_world(s), view.to_world(e));
                    let (_, r, a0, sw) = arc_geom(wc, ws, we);
                    out.push(circle_screen(c, r * view.scale, a0, sw, 32));
                }
            }
        }
    }
    for p in &pos {
        let s = view.to_screen(*p);
        out.push(vec![s, s]);
    }
    out
}

/// Points of an arc in screen space; `a0`/`sw` are in sketch (y up) angles.
fn circle_screen(c: V2, r: f64, a0: f64, sw: f64, n: usize) -> Vec<V2> {
    (0..=n)
        .map(|i| {
            let a = a0 + sw * i as f64 / n as f64;
            [c[0] + r * a.cos(), c[1] - r * a.sin()]
        })
        .collect()
}

fn unit(v: V2) -> V2 {
    let l = len(v);
    if l < 1e-12 { [1.0, 0.0] } else { [v[0] / l, v[1] / l] }
}
fn scale(v: V2, k: f64) -> V2 {
    [v[0] * k, v[1] * k]
}
fn dot(a: V2, b: V2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn lerp(a: V2, b: V2, t: f64) -> V2 {
    add(a, scale(sub(b, a), t))
}

/// Closed triangle with its tip at `tip`, pointing along `dir` (unit).
fn arrow(tip: V2, dir: V2) -> Vec<V2> {
    let base = sub(tip, scale(dir, ARROW));
    let n = [-dir[1], dir[0]];
    let (l, r) = (add(base, scale(n, ARROW * 0.33)), sub(base, scale(n, ARROW * 0.33)));
    vec![tip, l, r, tip]
}

struct Placer<'a> {
    geom: &'a [Vec<V2>],
    placed: Vec<Rect>,
}

impl Placer<'_> {
    fn clear(&self, rect: &Rect, lines: &[&[V2]]) -> bool {
        let r = rect.grow(2.0);
        !self.geom.iter().any(|g| r.hits_poly(g))
            && !self.placed.iter().any(|p| p.overlaps(&r))
            && !lines.iter().any(|l| self.geom.iter().any(|g| polys_cross(l, g)))
    }
}

fn polys_cross(a: &[V2], b: &[V2]) -> bool {
    a.windows(2).any(|s| b.windows(2).any(|t| segs_cross(s[0], s[1], t[0], t[1])))
}

fn segs_cross(a: V2, b: V2, c: V2, d: V2) -> bool {
    let o = |p: V2, q: V2, r: V2| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    ((d1 > 0.0) != (d2 > 0.0)) && ((d3 > 0.0) != (d4 > 0.0)) && d1 * d2 != 0.0 && d3 * d4 != 0.0
}

fn centroid(geom: &[Vec<V2>]) -> V2 {
    let pts: Vec<V2> = geom.iter().flatten().copied().collect();
    if pts.is_empty() {
        return [0.0, 0.0];
    }
    let n = pts.len() as f64;
    [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n]
}

/// A dimension line parallel to `axis` joining the feet of witness lines from `a` and `b`, pushed
/// away from the sketch's centre until its text clears the geometry. Returns lines and text box.
fn linear(a: V2, b: V2, axis: V2, text: &str, pl: &Placer, centre: V2) -> (Vec<Vec<V2>>, Rect) {
    let axis = unit(axis);
    let n = [-axis[1], axis[0]];
    let mid = lerp(a, b, 0.5);
    let s0 = if dot(sub(mid, centre), n) >= 0.0 { 1.0 } else { -1.0 };
    let w = text_w(text);
    let mut first = None;
    for side in [s0, -s0] {
        for k in 0..8 {
            let o = 24.0 + 18.0 * k as f64;
            let (na, nb) = (dot(a, n), dot(b, n));
            let level = if side > 0.0 { na.max(nb) } else { na.min(nb) } + side * o;
            let (ad, bd) = (add(a, scale(n, level - na)), add(b, scale(n, level - nb)));
            let e = unit(sub(bd, ad));
            let long = len(sub(bd, ad)) >= w + 2.0 * ARROW + 4.0;
            let centre_t = if long { lerp(ad, bd, 0.5) } else { add(bd, scale(e, w / 2.0 + ARROW + 4.0)) };
            let rect = Rect::around(centre_t, w, TEXT_H);
            let wit = |p: V2, d: V2| {
                let dir = if dot(sub(d, p), n) >= 0.0 { 1.0 } else { -1.0 };
                vec![add(p, scale(n, 3.0 * dir)), add(d, scale(n, 5.0 * side))]
            };
            let mut lines = vec![wit(a, ad), wit(b, bd), vec![ad, bd], arrow(ad, scale(e, -1.0)), arrow(bd, e)];
            if !long {
                lines[2] = vec![ad, add(bd, scale(e, w + 2.0 * ARROW + 8.0))];
            }
            let dimline = lines[2].clone();
            if pl.clear(&rect, &[&dimline]) {
                return (lines, rect);
            }
            first.get_or_insert((lines, rect));
        }
    }
    first.unwrap_or((vec![], Rect::around(mid, w, TEXT_H)))
}

/// A leader from a circle or arc's centre through its rim, text beyond it.
fn radial(c: V2, r: f64, first_dir: V2, text: &str, pl: &Placer) -> (Vec<Vec<V2>>, Rect) {
    let w = text_w(text);
    let mut dirs = vec![first_dir];
    for deg in [-45.0f64, -135.0, 45.0, 135.0, 0.0, 180.0, -90.0, 90.0] {
        let a = deg.to_radians();
        dirs.push([a.cos(), a.sin()]);
    }
    let mut first = None;
    for d in dirs {
        let rim = add(c, scale(d, r));
        let end = add(rim, scale(d, 12.0));
        let centre = add(end, [d[0] * w / 2.0, d[1] * TEXT_H / 2.0]);
        let rect = Rect::around(centre, w, TEXT_H);
        let lines = vec![vec![c, end], arrow(rim, d)];
        if pl.clear(&rect, &[]) {
            return (lines, rect);
        }
        first.get_or_insert((lines, rect));
    }
    first.unwrap_or((vec![], Rect::around(c, w, TEXT_H)))
}

fn glyph_text(k: K) -> &'static str {
    match k {
        K::Horizontal => "H",
        K::Vertical => "V",
        K::Parallel => "\u{2225}",
        K::Perpendicular => "\u{27c2}",
        K::Equal => "=",
        K::Tangent => "T",
        K::Midpoint => "M",
        K::Coincident => "C",
        K::Fix => "F",
        K::On => "o",
        _ => "?",
    }
}

/// Everything drawn for the doc's constraints, in `view`: dimensions first, then glyphs.
pub fn layout(doc: &SketchDoc, view: &View2) -> Vec<Item> {
    let geom = geometry(doc, view);
    let centre = centroid(&geom);
    let mut pl = Placer { geom: &geom, placed: vec![] };
    let mut out: Vec<Item> = vec![];
    let pos = positions(doc);
    let rad = radii(doc);
    let sp = |n: &str| point_index(doc, n).map(|i| view.to_screen(pos[i]));
    let ends = |n: &str| -> Option<(V2, V2)> {
        match &doc.entities[entity_index(doc, n)?].kind {
            E::Line { a, b } => Some((sp(a)?, sp(b)?)),
            _ => None,
        }
    };

    // Dimensions.
    for (ci, c) in doc.constraints.iter().enumerate() {
        if !c.kind.is_dimension() {
            continue;
        }
        let value = c.value.or_else(|| measure(doc, c.kind, &c.refs));
        let label = dim_label(c.expr.as_deref(), value, c.kind == K::Angle);
        let r = |i: usize| c.refs.get(i).map(String::as_str).unwrap_or("");
        let made: Option<(Vec<Vec<V2>>, Rect, String)> = match c.kind {
            K::Length => ends(r(0)).map(|(a, b)| {
                let (l, rc) = linear(a, b, sub(b, a), &label, &pl, centre);
                (l, rc, label.clone())
            }),
            K::Distance => sp(r(0)).zip(sp(r(1))).map(|(a, b)| {
                let (l, rc) = linear(a, b, sub(b, a), &label, &pl, centre);
                (l, rc, label.clone())
            }),
            K::Dx => sp(r(0)).zip(sp(r(1))).map(|(a, b)| {
                let (l, rc) = linear(a, b, [1.0, 0.0], &label, &pl, centre);
                (l, rc, label.clone())
            }),
            K::Dy => sp(r(0)).zip(sp(r(1))).map(|(a, b)| {
                let (l, rc) = linear(a, b, [0.0, 1.0], &label, &pl, centre);
                (l, rc, label.clone())
            }),
            K::Radius => entity_index(doc, r(0)).and_then(|i| {
                let text = format!("R {label}");
                match &doc.entities[i].kind {
                    E::Circle { center, .. } => {
                        let (l, rc) = radial(sp(center)?, rad[i] * view.scale, [0.7071, -0.7071], &text, &pl);
                        Some((l, rc, text))
                    }
                    E::Arc { center, start, end } => {
                        let (cw, sw_, ew) = (pos[point_index(doc, center)?], pos[point_index(doc, start)?], pos[point_index(doc, end)?]);
                        let (_, rr, a0, sweep_) = arc_geom(cw, sw_, ew);
                        let m = a0 + sweep_ / 2.0;
                        let (l, rc) = radial(view.to_screen(cw), rr * view.scale, [m.cos(), -m.sin()], &text, &pl);
                        Some((l, rc, text))
                    }
                    _ => None,
                }
            }),
            K::Angle => angle_dim(doc, view, &pos, c, &label, &pl),
            _ => None,
        };
        if let Some((lines, rect, text)) = made {
            pl.placed.push(rect);
            out.push(Item { ci, lines, text, rect, dim: true });
        }
    }

    // Glyphs.
    for (ci, c) in doc.constraints.iter().enumerate() {
        if c.kind.is_dimension() {
            continue;
        }
        // (anchor on screen, outward direction) for each mark this constraint makes
        let mut marks: Vec<(V2, V2)> = vec![];
        let line_mark = |n: &str| -> Option<(V2, V2)> {
            let (a, b) = ends(n)?;
            let d = unit(sub(b, a));
            let mut nrm = [-d[1], d[0]];
            if nrm[1] > 1e-3 || (nrm[1].abs() <= 1e-3 && nrm[0] < 0.0) {
                nrm = scale(nrm, -1.0);
            }
            Some((lerp(a, b, 0.5), nrm))
        };
        let up = unit([1.0, -1.0]);
        match c.kind {
            K::Horizontal | K::Vertical | K::Parallel | K::Perpendicular | K::Equal => {
                for n in &c.refs {
                    marks.extend(line_mark(n));
                }
            }
            K::Tangent => {
                if let (Some(l), Some(i)) = (c.refs.first(), c.refs.get(1).and_then(|n| entity_index(doc, n))) {
                    let centre_pt = match &doc.entities[i].kind {
                        E::Circle { center, .. } | E::Arc { center, .. } => sp(center),
                        _ => None,
                    };
                    if let (Some((a, b)), Some(cp)) = (ends(l), centre_pt) {
                        let d = unit(sub(b, a));
                        let t = dot(sub(cp, a), d);
                        let foot = add(a, scale(d, t));
                        marks.push((foot, unit(sub(foot, cp))));
                    }
                }
            }
            K::Midpoint | K::Coincident => {
                if let Some(p) = c.refs.first().and_then(|n| sp(n)) {
                    marks.push((p, up));
                }
            }
            K::Fix => {
                if let Some(p) = c.refs.first().and_then(|n| sp(n)) {
                    marks.push((p, unit([-1.0, 1.0])));
                }
            }
            K::On => {
                if let Some(p) = c.refs.first().and_then(|n| sp(n)) {
                    marks.push((p, unit([1.0, 1.0])));
                }
            }
            _ => {}
        }
        for (anchor, dir) in marks {
            let tang = [-dir[1], dir[0]];
            let base = add(anchor, scale(dir, 13.0));
            let mut chosen = None;
            for k in 0..9 {
                let shift = ((k + 1) / 2) as f64 * 18.0 * if k % 2 == 1 { 1.0 } else { -1.0 };
                let rect = Rect::around(add(base, scale(tang, shift)), GLYPH, GLYPH);
                let ok = !pl.placed.iter().any(|p| p.overlaps(&rect.grow(1.0)));
                if ok {
                    chosen = Some(rect);
                    break;
                }
                chosen.get_or_insert(rect);
            }
            let rect = chosen.unwrap_or(Rect::around(base, GLYPH, GLYPH));
            pl.placed.push(rect);
            out.push(Item { ci, lines: vec![], text: glyph_text(c.kind).into(), rect, dim: false });
        }
    }
    out
}

/// The arc between two lines' directions, its value beside it.
fn angle_dim(
    doc: &SketchDoc,
    view: &View2,
    pos: &[V2],
    c: &pm_core::SkConstraint,
    label: &str,
    pl: &Placer,
) -> Option<(Vec<Vec<V2>>, Rect, String)> {
    let seg = |n: &str| -> Option<(V2, V2)> {
        match &doc.entities[entity_index(doc, n)?].kind {
            E::Line { a, b } => Some((pos[point_index(doc, a)?], pos[point_index(doc, b)?])),
            _ => None,
        }
    };
    let (l1, l2) = (seg(c.refs.first()?)?, seg(c.refs.get(1)?)?);
    let (u, v) = (unit(sub(l1.1, l1.0)), unit(sub(l2.1, l2.0)));
    let th = (u[0] * v[1] - u[1] * v[0]).atan2(dot(u, v));
    // meeting point of the two infinite lines, else between the segments
    let det = u[0] * v[1] - u[1] * v[0];
    let x = if det.abs() > 1e-9 {
        let w = sub(l2.0, l1.0);
        let t = (w[0] * v[1] - w[1] * v[0]) / det;
        add(l1.0, scale(u, t))
    } else {
        lerp(lerp(l1.0, l1.1, 0.5), lerp(l2.0, l2.1, 0.5), 0.5)
    };
    let phi = u[1].atan2(u[0]);
    let text_w_ = text_w(label);
    let mut first = None;
    for k in 0..5 {
        let rho = (34.0 + 18.0 * k as f64) / view.scale;
        let n = 24;
        let arc: Vec<V2> = (0..=n)
            .map(|i| {
                let a = phi + th * i as f64 / n as f64;
                view.to_screen([x[0] + rho * a.cos(), x[1] + rho * a.sin()])
            })
            .collect();
        let m = phi + th / 2.0;
        let sm = [m.cos(), -m.sin()];
        let tip = arc[n / 2];
        let centre = add(tip, [sm[0] * (text_w_ / 2.0 + 6.0), sm[1] * (TEXT_H / 2.0 + 6.0)]);
        let rect = Rect::around(centre, text_w_, TEXT_H);
        // arrowheads along the arc's tangent at both ends
        let sgn = th.signum();
        let tan = |a: f64| unit([-a.sin() * sgn, -a.cos() * sgn]);
        let mut lines = vec![arc.clone()];
        lines.push(arrow(arc[0], scale(tan(phi), -1.0)));
        lines.push(arrow(arc[n], tan(phi + th)));
        if pl.clear(&rect, &[]) {
            return Some((lines, rect, label.to_string()));
        }
        first.get_or_insert((lines, rect, label.to_string()));
    }
    first
}

/// The constraint under screen point `p`: a glyph or value box, or within a few pixels of a
/// dimension's lines. Later items win (they are drawn on top).
pub fn hit_item(items: &[Item], p: V2) -> Option<usize> {
    items
        .iter()
        .rev()
        .find(|it| {
            it.rect.grow(2.0).contains(p)
                || (it.dim && it.lines.iter().any(|l| l.windows(2).any(|w| seg_dist(p, w[0], w[1]) <= 4.0)))
        })
        .map(|it| it.ci)
}
