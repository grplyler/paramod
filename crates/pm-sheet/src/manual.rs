//! Interactive drawing edits. Store references in projected model coordinates,
//! never pixels. One metadata line also works for implicit default drawings.
use super::{Align, Canvas, DraftStyle, SOLID, SheetMeta, ViewGeom, fmt};
use glam::DVec2 as V;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const PREFIX: &str = "// @paramod-sheet-v1 ";
pub type Book = BTreeMap<String, BTreeMap<usize, Edits>>;
pub type Edits = BTreeMap<usize, Edit>;
pub type Edge = [V; 2];

pub fn read(source: &str) -> anyhow::Result<Book> {
    let Some(data) = source.lines().find_map(|s| s.strip_prefix(PREFIX)) else {
        return Ok(Book::new());
    };
    Ok(serde_json::from_str(data)?)
}
pub fn write(source: &str, book: &Book) -> anyhow::Result<String> {
    let mut out = String::new();
    for line in source.split_inclusive('\n') {
        if !line.starts_with(PREFIX) {
            out.push_str(line)
        }
    }
    if !book.is_empty() {
        if !out.ends_with('\n') {
            out.push('\n')
        }
        out.push_str(PREFIX);
        out.push_str(&serde_json::to_string(book)?);
        out.push('\n');
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    pub center: Option<V>,
    pub ratio: Option<f64>,
    pub hide_auto: bool,
    pub dimensions: Vec<Dimension>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Measure {
    Line(Edge),
    Points(Edge),
    Gap(Edge, Edge),
    Angle(Edge, Edge),
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Dimension {
    pub measure: Measure,
    pub at: V,
}

#[derive(Clone)]
pub struct Drawing {
    pub size: V,
    pub views: Vec<View>,
}
#[derive(Clone)]
pub struct View {
    pub index: usize,
    pub label: String,
    pub center: V,
    pub size: V,
    pub ratio: f64,
    pub factor: f64,
    pub hide_auto: bool,
    pub edges: Vec<Edge>,
    pub dimensions: Vec<Dimension>,
    mid: V,
}
impl View {
    pub(super) fn new(index: usize, g: &ViewGeom, center: V, ratio: f64, umm: f64, edits: &Edits) -> Self {
        let e = edits.get(&index).cloned().unwrap_or_default();
        let ratio = e
            .ratio
            .filter(|r| r.is_finite() && *r > 0. && *r <= 10000.)
            .unwrap_or(ratio);
        let factor = ratio * umm;
        let mut edges = g.visible.clone();
        if g.spec.hidden_lines {
            edges.extend_from_slice(&g.hidden);
        }
        for l in &g.cut_loops {
            for i in 0..l.len() {
                edges.push([l[i], l[(i + 1) % l.len()]])
            }
        }
        Self {
            index,
            label: g
                .spec
                .label
                .clone()
                .unwrap_or_else(|| format!("{:?}", g.spec.kind)),
            center: e.center.unwrap_or(center),
            size: (g.max - g.min) * factor,
            ratio,
            factor,
            hide_auto: e.hide_auto,
            edges,
            dimensions: e.dimensions,
            mid: (g.min + g.max) * 0.5,
        }
    }
    pub fn paper(&self, p: V) -> V {
        self.center + (p - self.mid) * self.factor
    }
    pub fn model(&self, p: V) -> V {
        self.mid + (p - self.center) / self.factor
    }
    pub fn pick(&self, p: V, points: bool, tolerance: f64) -> Option<(Edge, f64)> {
        let m = self.model(p);
        let mut best = None;
        let mut limit = tolerance;
        for &[a, b] in &self.edges {
            let ab = b - a;
            if ab.length_squared() < 1e-20 {
                continue;
            }
            let t = ((m - a).dot(ab) / ab.length_squared()).clamp(0., 1.);
            let near = if points {
                a.lerp(b, t.round())
            } else {
                a.lerp(b, t)
            };
            let d = m.distance(near) * self.factor;
            if d < limit {
                limit = d;
                best = Some((if points { [near, near] } else { [a, b] }, d));
            }
        }
        best
    }
    pub fn attached(&self, d: &Dimension) -> bool {
        let same = |a: V, b: V| a.distance_squared(b) < 1e-14;
        let edge = |[a, b]: Edge| {
            self.edges
                .iter()
                .any(|&[u, v]| (same(a, u) && same(b, v)) || (same(a, v) && same(b, u)))
        };
        match d.measure {
            Measure::Line(a) => edge(a),
            Measure::Points(ps) => ps
                .iter()
                .all(|&p| self.edges.iter().flatten().any(|&q| same(p, q))),
            Measure::Gap(a, b) | Measure::Angle(a, b) => edge(a) && edge(b),
        }
    }
    pub(super) fn annotate(
        &self,
        c: &mut Canvas,
        meta: &SheetMeta,
        style: DraftStyle,
        lint: &mut Vec<String>,
    ) {
        for d in &self.dimensions {
            let Ok(mark) = d.geometry() else { continue };
            if !self.attached(d) {
                lint.push(format!("{}: manual dimension lost its references", self.label));
                continue;
            }
            for [a, b] in mark.lines {
                c.line(self.paper(a).into(), self.paper(b).into(), 0.22, SOLID, 0., true);
            }
            for (p, dir) in mark.arrows {
                if style == DraftStyle::Architectural {
                    c.tick(self.paper(p).into())
                } else {
                    c.arrow(self.paper(p).into(), dir.into())
                }
            }
            let text = if mark.angle {
                format!("{}°", (mark.value * 100.).round() / 100.)
            } else {
                fmt::length(mark.value, meta.unit, style, meta.approx)
            };
            // Offset the horizontal text box clear of even a vertical dimension.
            let height = super::dim::TEXT;
            let half_width = super::text_w(&text, height, false) * 0.5;
            let normal = mark.normal;
            let clearance = normal.x.abs() * half_width + normal.y.abs() * height * 0.5 + 1.;
            let p = self.paper(mark.text) + normal * clearance;
            c.text(p.x, p.y - height * 0.35, &text, height, false, Align::C);
        }
    }
}

pub struct Mark {
    pub lines: Vec<Edge>,
    pub arrows: [(V, V); 2],
    pub text: V,
    normal: V,
    pub value: f64,
    pub angle: bool,
}

impl Dimension {
    /// Shared by the pointer preview and the vector renderer. Moving the
    /// cursor into an adjacent sector selects the supplementary angle.
    pub fn geometry(&self) -> Result<Mark, &'static str> {
        let at = self.at;
        let [a, b] = match self.measure {
            Measure::Line(e) | Measure::Points(e) => e,
            Measure::Gap([a, b], [c, d]) => {
                let u = (b - a).normalize_or_zero();
                let v = (d - c).normalize_or_zero();
                if u.perp_dot(v).abs() > 1e-6 {
                    return Err("Choose parallel edges, or use Angle");
                }
                let p = a.lerp(b, 0.5);
                [p, c + u * (p - c).dot(u)]
            }
            Measure::Angle([a, b], [c, d]) => {
                let u = (b - a).normalize_or_zero();
                let v = (d - c).normalize_or_zero();
                let cross = u.perp_dot(v);
                if cross.abs() < 1e-6 {
                    return Err("Choose nonparallel edges");
                }
                let center = a + u * ((c - a).perp_dot(v) / cross);
                let r = center.distance(at);
                if r < 1e-9 {
                    return Err("Place the arc away from its vertex");
                }
                let delta = |v: V| (v.to_angle() - (at - center).to_angle()).rem_euclid(std::f64::consts::PI);
                let lo = delta(u).max(delta(v)) - std::f64::consts::PI;
                let hi = delta(u).min(delta(v));
                let point = |t: f64| center + V::from_angle(t).rotate(at - center);
                let mut lines = vec![];
                let mut last = point(lo);
                for i in 1..=48 {
                    let next = point(lo + (hi - lo) * i as f64 / 48.);
                    lines.push([last, next]);
                    last = next;
                }
                let (p, q) = (point(lo), point(hi));
                let extend = |p: V, a: V, b: V| [if p.distance(a) < p.distance(b) { a } else { b }, p];
                if delta(u) > delta(v) {
                    lines.extend([extend(p, a, b), extend(q, c, d)])
                } else {
                    lines.extend([extend(p, c, d), extend(q, a, b)])
                }
                return Ok(Mark {
                    lines,
                    arrows: [(p, -(p - center).perp() / r), (q, (q - center).perp() / r)],
                    text: point((lo + hi) * 0.5),
                    normal: (point((lo + hi) * 0.5) - center) / r,
                    value: (hi - lo).to_degrees(),
                    angle: true,
                });
            }
        };
        let length = a.distance(b);
        if length < 1e-9 {
            return Err("Choose distinct references");
        }
        let u = (b - a) / length;
        let offset = u.perp() * (at - a).dot(u.perp());
        let (p, q) = (a + offset, b + offset);
        let normal = if offset.dot(u.perp()) < 0. {
            -u.perp()
        } else {
            u.perp()
        };
        let [from, to] = if let Measure::Gap(first, second) = self.measure {
            let nearest = |[a, b]: Edge, x: V| if a.distance(x) < b.distance(x) { a } else { b };
            [nearest(first, p), nearest(second, q)]
        } else {
            [a, b]
        };
        Ok(Mark {
            lines: vec![[from, p], [to, q], [p, q]],
            arrows: [(p, -u), (q, u)],
            text: p.lerp(q, 0.5),
            normal,
            value: length,
            angle: false,
        })
    }
}
