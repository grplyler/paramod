//! Pure sketch-canvas logic: view transform, positions, hit testing, snapping, generated names and
//! the doc edits each tool makes. No gpui here, so all of it is unit-tested without a window.
use pm_core::{SkConstraint, SkConstraintKind as K, SkEntity, SkEntityKind as E, SkPoint, SketchDoc};

pub type V2 = [f64; 2];

pub fn sub(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}
pub fn add(a: V2, b: V2) -> V2 {
    [a[0] + b[0], a[1] + b[1]]
}
pub fn len(a: V2) -> f64 {
    a[0].hypot(a[1])
}
pub fn dist(a: V2, b: V2) -> f64 {
    len(sub(a, b))
}

// ---- view ------------------------------------------------------------------------------------

/// Screen <-> sketch mapping. Screen is pixels from the canvas top-left (y down); sketch is plane
/// units (y up). `center` is the sketch point shown at the canvas centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View2 {
    pub center: V2,
    /// Pixels per sketch unit.
    pub scale: f64,
    pub size: V2,
}

impl Default for View2 {
    fn default() -> Self {
        Self { center: [0.0, 0.0], scale: 4.0, size: [800.0, 600.0] }
    }
}

impl View2 {
    pub fn to_screen(&self, w: V2) -> V2 {
        [
            self.size[0] * 0.5 + (w[0] - self.center[0]) * self.scale,
            self.size[1] * 0.5 - (w[1] - self.center[1]) * self.scale,
        ]
    }
    pub fn to_world(&self, s: V2) -> V2 {
        [
            self.center[0] + (s[0] - self.size[0] * 0.5) / self.scale,
            self.center[1] - (s[1] - self.size[1] * 0.5) / self.scale,
        ]
    }
    /// Move the view by a screen delta (content follows the cursor).
    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.center[0] -= dx / self.scale;
        self.center[1] += dy / self.scale;
    }
    /// Zoom by `factor` keeping the sketch point under `screen` fixed.
    pub fn zoom_about(&mut self, screen: V2, factor: f64) {
        let before = self.to_world(screen);
        self.scale = (self.scale * factor).clamp(1e-3, 1e5);
        let after = self.to_world(screen);
        self.center = add(self.center, sub(before, after));
    }
    /// Fit a sketch-space box (min, max) with a margin; an empty box shows +-50 around the origin.
    pub fn fit(&mut self, bbox: Option<(V2, V2)>) {
        let (lo, hi) = bbox.unwrap_or(([-50.0, -50.0], [50.0, 50.0]));
        let w = (hi[0] - lo[0]).max(1.0);
        let h = (hi[1] - lo[1]).max(1.0);
        self.center = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
        self.scale = ((self.size[0] * 0.8) / w).min((self.size[1] * 0.8) / h).clamp(1e-3, 1e5);
    }
    /// Grid spacing in sketch units: a 1/2/5 step giving at least `min_px` pixels between lines.
    pub fn grid_step(&self, min_px: f64) -> f64 {
        let raw = min_px / self.scale;
        let mag = 10f64.powf(raw.log10().floor());
        for m in [1.0, 2.0, 5.0, 10.0] {
            if m * mag >= raw {
                return m * mag;
            }
        }
        10.0 * mag
    }
}

// ---- positions --------------------------------------------------------------------------------

/// Current positions: solved when the solve matches the doc, else the guesses.
pub fn positions(doc: &SketchDoc) -> Vec<V2> {
    if doc.solved.points.len() == doc.points.len() {
        doc.solved.points.clone()
    } else {
        doc.points.iter().map(|p| [p.x, p.y]).collect()
    }
}

pub fn radii(doc: &SketchDoc) -> Vec<f64> {
    if doc.solved.radii.len() == doc.entities.len() {
        doc.solved.radii.clone()
    } else {
        doc.entities.iter().map(|e| if let E::Circle { r, .. } = e.kind { r } else { 0.0 }).collect()
    }
}

pub fn point_index(doc: &SketchDoc, name: &str) -> Option<usize> {
    doc.points.iter().position(|p| p.name == name)
}

pub fn entity_index(doc: &SketchDoc, name: &str) -> Option<usize> {
    doc.entities.iter().position(|e| e.name == name)
}

pub fn entity_points(e: &SkEntity) -> Vec<&str> {
    match &e.kind {
        E::Line { a, b } => vec![a, b],
        E::Arc { center, start, end } => vec![center, start, end],
        E::Circle { center, .. } => vec![center],
    }
}

/// Bounding box of all geometry (circles by their full extent).
pub fn bbox(doc: &SketchDoc) -> Option<(V2, V2)> {
    let pos = positions(doc);
    let rad = radii(doc);
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut grow = |p: V2, r: f64| {
        lo = [lo[0].min(p[0] - r), lo[1].min(p[1] - r)];
        hi = [hi[0].max(p[0] + r), hi[1].max(p[1] + r)];
    };
    for p in &pos {
        grow(*p, 0.0);
    }
    for (i, e) in doc.entities.iter().enumerate() {
        match &e.kind {
            E::Circle { center, .. } => {
                if let Some(c) = point_index(doc, center) {
                    grow(pos[c], rad[i]);
                }
            }
            E::Arc { center, start, .. } => {
                if let (Some(c), Some(s)) = (point_index(doc, center), point_index(doc, start)) {
                    grow(pos[c], dist(pos[c], pos[s]));
                }
            }
            _ => {}
        }
    }
    (lo[0].is_finite()).then_some((lo, hi))
}

// ---- hit testing ------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sel {
    Point(String),
    Entity(String),
}

impl Sel {
    pub fn name(&self) -> &str {
        match self {
            Sel::Point(n) | Sel::Entity(n) => n,
        }
    }
}

pub fn seg_dist(p: V2, a: V2, b: V2) -> f64 {
    let ab = sub(b, a);
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 <= 1e-18 { 0.0 } else { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0) };
    dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

/// Angle of `v` in [0, 2pi).
pub fn angle(v: V2) -> f64 {
    v[1].atan2(v[0]).rem_euclid(std::f64::consts::TAU)
}

/// CCW sweep from angle `a0` to `a1`, in (0, 2pi].
pub fn sweep(a0: f64, a1: f64) -> f64 {
    let s = (a1 - a0).rem_euclid(std::f64::consts::TAU);
    if s <= 1e-12 { std::f64::consts::TAU } else { s }
}

/// Arc geometry: centre, radius, start angle, CCW sweep.
pub fn arc_geom(c: V2, s: V2, e: V2) -> (V2, f64, f64, f64) {
    let a0 = angle(sub(s, c));
    (c, dist(s, c), a0, sweep(a0, angle(sub(e, c))))
}

pub fn entity_dist(doc: &SketchDoc, pos: &[V2], rad: &[f64], i: usize, p: V2) -> f64 {
    let at = |n: &str| point_index(doc, n).map(|k| pos[k]);
    match &doc.entities[i].kind {
        E::Line { a, b } => match (at(a), at(b)) {
            (Some(a), Some(b)) => seg_dist(p, a, b),
            _ => f64::INFINITY,
        },
        E::Circle { center, .. } => at(center).map_or(f64::INFINITY, |c| (dist(p, c) - rad[i]).abs()),
        E::Arc { center, start, end } => match (at(center), at(start), at(end)) {
            (Some(c), Some(s), Some(e)) => {
                let (c, r, a0, sw) = arc_geom(c, s, e);
                let a = (angle(sub(p, c)) - a0).rem_euclid(std::f64::consts::TAU);
                if a <= sw { (dist(p, c) - r).abs() } else { dist(p, s).min(dist(p, e)) }
            }
            _ => f64::INFINITY,
        },
    }
}

/// What is under `p` (sketch units) within `tol`: the nearest point first, else the nearest entity.
pub fn hit(doc: &SketchDoc, p: V2, tol: f64) -> Option<Sel> {
    let pos = positions(doc);
    let rad = radii(doc);
    let best_pt = pos
        .iter()
        .enumerate()
        .map(|(i, q)| (i, dist(*q, p)))
        .filter(|(_, d)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((i, _)) = best_pt {
        return Some(Sel::Point(doc.points[i].name.clone()));
    }
    (0..doc.entities.len())
        .map(|i| (i, entity_dist(doc, &pos, &rad, i, p)))
        .filter(|(_, d)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| Sel::Entity(doc.entities[i].name.clone()))
}

/// Everything wholly inside the box (any two corners).
pub fn box_select(doc: &SketchDoc, a: V2, b: V2) -> Vec<Sel> {
    let lo = [a[0].min(b[0]), a[1].min(b[1])];
    let hi = [a[0].max(b[0]), a[1].max(b[1])];
    let inside = |p: V2, r: f64| p[0] - r >= lo[0] && p[0] + r <= hi[0] && p[1] - r >= lo[1] && p[1] + r <= hi[1];
    let pos = positions(doc);
    let rad = radii(doc);
    let mut out = vec![];
    for (i, p) in doc.points.iter().enumerate() {
        if inside(pos[i], 0.0) {
            out.push(Sel::Point(p.name.clone()));
        }
    }
    for (i, e) in doc.entities.iter().enumerate() {
        let pts: Vec<V2> = entity_points(e).iter().filter_map(|n| point_index(doc, n)).map(|k| pos[k]).collect();
        let r = match &e.kind {
            E::Circle { .. } => rad[i],
            E::Arc { .. } if pts.len() == 3 => dist(pts[0], pts[1]),
            _ => 0.0,
        };
        let ok = match &e.kind {
            E::Line { .. } => pts.len() == 2 && pts.iter().all(|p| inside(*p, 0.0)),
            _ => !pts.is_empty() && inside(pts[0], r),
        };
        if ok {
            out.push(Sel::Entity(e.name.clone()));
        }
    }
    out
}

// ---- snapping ---------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum SnapKind {
    None,
    /// On an existing point: the tool reuses it.
    Point(String),
    /// On the origin: the new point is fixed at [0, 0].
    Origin,
    /// Level with the previous point: the new line gets `horizontal`.
    Horizontal,
    /// Above/below the previous point: the new line gets `vertical`.
    Vertical,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    pub pos: V2,
    pub kind: SnapKind,
}

/// Snap `p` with tolerance `tol` (sketch units): existing points, then the origin, then
/// horizontal/vertical from `from`. `exclude` points (e.g. being dragged) are skipped.
pub fn snap(doc: &SketchDoc, p: V2, from: Option<V2>, tol: f64, exclude: &[&str]) -> Snap {
    let pos = positions(doc);
    let near = doc
        .points
        .iter()
        .enumerate()
        .filter(|(_, q)| !exclude.contains(&q.name.as_str()))
        .map(|(i, q)| (q, dist(pos[i], p), pos[i]))
        .filter(|(_, d, _)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((q, _, at)) = near {
        return Snap { pos: at, kind: SnapKind::Point(q.name.clone()) };
    }
    if len(p) <= tol {
        return Snap { pos: [0.0, 0.0], kind: SnapKind::Origin };
    }
    if let Some(f) = from {
        let (dx, dy) = ((p[0] - f[0]).abs(), (p[1] - f[1]).abs());
        if dy <= tol && dx > tol {
            return Snap { pos: [p[0], f[1]], kind: SnapKind::Horizontal };
        }
        if dx <= tol && dy > tol {
            return Snap { pos: [f[0], p[1]], kind: SnapKind::Vertical };
        }
    }
    Snap { pos: p, kind: SnapKind::None }
}

// ---- names and edits --------------------------------------------------------------------------

fn name_used(doc: &SketchDoc, n: &str) -> bool {
    doc.points.iter().any(|p| p.name == n) || doc.entities.iter().any(|e| e.name == n)
}

/// `prefix` + the number after the highest one in use with that prefix (never reuses a name).
pub fn new_name(doc: &SketchDoc, prefix: &str) -> String {
    let max = doc
        .points
        .iter()
        .map(|p| p.name.as_str())
        .chain(doc.entities.iter().map(|e| e.name.as_str()))
        .filter_map(|n| n.strip_prefix(prefix)?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    let mut k = max + 1;
    while name_used(doc, &format!("{prefix}{k}")) {
        k += 1;
    }
    format!("{prefix}{k}")
}

pub fn constraint(kind: K, refs: &[&str]) -> SkConstraint {
    SkConstraint { kind, refs: refs.iter().map(|s| s.to_string()).collect(), expr: None, value: None }
}

/// Add a point for a snap result, or reuse the snapped point. Returns its name.
pub fn place_point(doc: &mut SketchDoc, s: &Snap) -> String {
    if let SnapKind::Point(n) = &s.kind {
        if point_index(doc, n).is_some() {
            return n.clone();
        }
    }
    let name = new_name(doc, "p");
    doc.points.push(SkPoint { name: name.clone(), x: s.pos[0], y: s.pos[1] });
    if s.kind == SnapKind::Origin {
        let mut c = constraint(K::Fix, &[&name]);
        c.expr = Some("[0, 0]".into());
        doc.constraints.push(c);
    }
    name
}

pub fn add_entity(doc: &mut SketchDoc, prefix: &str, kind: pm_core::SkEntityKind) -> String {
    let name = new_name(doc, prefix);
    doc.entities.push(SkEntity { name: name.clone(), kind, construction: false });
    name
}

/// Line from point `a` to the snapped end. Adds horizontal/vertical from the snap kind. Returns
/// (end point name, line name), or None for a zero-length line.
pub fn add_line(doc: &mut SketchDoc, a: &str, end: &Snap) -> Option<(String, String)> {
    if let SnapKind::Point(n) = &end.kind {
        let dup = n == a
            || doc.entities.iter().any(|e| matches!(&e.kind, E::Line { a: x, b: y } if (x == a && y == n) || (x == n && y == a)));
        if dup {
            return None;
        }
    }
    let b = place_point(doc, end);
    if b == a {
        return None;
    }
    let l = add_entity(doc, "l", E::Line { a: a.into(), b: b.clone() });
    match end.kind {
        SnapKind::Horizontal => doc.constraints.push(constraint(K::Horizontal, &[&l])),
        SnapKind::Vertical => doc.constraints.push(constraint(K::Vertical, &[&l])),
        _ => {}
    }
    Some((b, l))
}

/// Axis-aligned rectangle from two snapped corners: 4 points, 4 lines, H/V constraints.
pub fn add_rect(doc: &mut SketchDoc, c1: &Snap, c2: &Snap) -> Option<Vec<String>> {
    let (a, c) = (c1.pos, c2.pos);
    if (a[0] - c[0]).abs() < 1e-9 || (a[1] - c[1]).abs() < 1e-9 {
        return None;
    }
    let pa = place_point(doc, c1);
    let pb = place_point(doc, &Snap { pos: [c[0], a[1]], kind: SnapKind::None });
    let pc = place_point(doc, c2);
    let pd = place_point(doc, &Snap { pos: [a[0], c[1]], kind: SnapKind::None });
    let mut lines = vec![];
    for (i, (p, q)) in [(&pa, &pb), (&pb, &pc), (&pc, &pd), (&pd, &pa)].into_iter().enumerate() {
        let l = add_entity(doc, "l", E::Line { a: p.clone(), b: q.clone() });
        let k = if i % 2 == 0 { K::Horizontal } else { K::Vertical };
        doc.constraints.push(constraint(k, &[&l]));
        lines.push(l);
    }
    Some(lines)
}

pub fn add_circle(doc: &mut SketchDoc, center: &Snap, r: f64) -> Option<String> {
    if r <= 1e-9 {
        return None;
    }
    let c = place_point(doc, center);
    Some(add_entity(doc, "c", E::Circle { center: c, r }))
}

/// Arc CCW about `center` from `start`; the end lies on the start radius in the direction of `end`.
pub fn add_arc(doc: &mut SketchDoc, center: &Snap, start: &Snap, end: V2) -> Option<String> {
    let r = dist(start.pos, center.pos);
    let d = sub(end, center.pos);
    if r <= 1e-9 || len(d) <= 1e-9 {
        return None;
    }
    let e = add(center.pos, [d[0] / len(d) * r, d[1] / len(d) * r]);
    if dist(e, start.pos) <= 1e-9 {
        return None;
    }
    let c = place_point(doc, center);
    let s = place_point(doc, start);
    let ep = place_point(doc, &Snap { pos: e, kind: SnapKind::None });
    Some(add_entity(doc, "a", E::Arc { center: c, start: s, end: ep }))
}

/// Flip `construction` on the selected entities. Returns whether anything changed.
pub fn toggle_construction(doc: &mut SketchDoc, sel: &[Sel]) -> bool {
    let mut any = false;
    for e in doc.entities.iter_mut() {
        if sel.contains(&Sel::Entity(e.name.clone())) {
            e.construction = !e.construction;
            any = true;
        }
    }
    any
}

/// Delete the selection: selected points (and entities using them), selected entities (and their
/// points no remaining entity uses), and every constraint that names something removed.
pub fn delete(doc: &mut SketchDoc, sel: &[Sel]) -> bool {
    let mut gone_pts: Vec<String> = sel.iter().filter_map(|s| if let Sel::Point(n) = s { Some(n.clone()) } else { None }).collect();
    let mut gone_ents: Vec<String> = sel.iter().filter_map(|s| if let Sel::Entity(n) = s { Some(n.clone()) } else { None }).collect();
    for e in &doc.entities {
        if entity_points(e).iter().any(|p| gone_pts.iter().any(|g| g == p)) && !gone_ents.contains(&e.name) {
            gone_ents.push(e.name.clone());
        }
    }
    let before = (doc.points.len(), doc.entities.len(), doc.constraints.len());
    let removed: Vec<SkEntity> = doc.entities.iter().filter(|e| gone_ents.contains(&e.name)).cloned().collect();
    doc.entities.retain(|e| !gone_ents.contains(&e.name));
    for e in &removed {
        for p in entity_points(e) {
            if !doc.entities.iter().any(|o| entity_points(o).contains(&p)) && !gone_pts.iter().any(|g| g == p) {
                gone_pts.push(p.to_string());
            }
        }
    }
    doc.points.retain(|p| !gone_pts.contains(&p.name));
    doc.constraints.retain(|c| !c.refs.iter().any(|r| gone_pts.contains(r) || gone_ents.contains(r)));
    if doc.solved.points.len() != doc.points.len() || doc.solved.radii.len() != doc.entities.len() {
        doc.solved = Default::default();
    }
    before != (doc.points.len(), doc.entities.len(), doc.constraints.len())
}

/// Copy the current solve into the guesses (point literals and circle radii), so the source
/// written from the doc shows where things are now.
pub fn bake(doc: &mut SketchDoc) {
    if doc.solved.points.len() == doc.points.len() {
        for (p, s) in doc.points.iter_mut().zip(&doc.solved.points) {
            p.x = s[0];
            p.y = s[1];
        }
    }
    if doc.solved.radii.len() == doc.entities.len() {
        for (e, r) in doc.entities.iter_mut().zip(&doc.solved.radii) {
            if let E::Circle { r: rr, .. } = &mut e.kind {
                if *r > 0.0 {
                    *rr = *r;
                }
            }
        }
    }
}

/// Solve and store the result in `doc.solved`.
pub fn resolve(doc: &mut SketchDoc) {
    doc.solved = pm_lang::solve_doc(doc);
}

/// One live drag step: `start` is the doc when the drag began, `moved` the points being dragged with
/// their positions at drag start, `delta` the sketch-space move. The dragged points are pinned at
/// their targets with temporary fixes, the doc is solved, and the result is baked into a copy of
/// `start` (without the temporary fixes). None when the solve fails (e.g. fully constrained).
pub fn drag_step(start: &SketchDoc, moved: &[(String, V2)], delta: V2) -> Option<SketchDoc> {
    let mut tmp = start.clone();
    for (n, at) in moved {
        let to = add(*at, delta);
        if let Some(i) = point_index(&tmp, n) {
            tmp.points[i].x = to[0];
            tmp.points[i].y = to[1];
        }
        let mut c = constraint(K::Fix, &[n]);
        c.expr = Some(format!("[{}, {}]", to[0], to[1]));
        tmp.constraints.push(c);
    }
    let s = pm_lang::solve_doc(&tmp);
    let ok = s.points.len() == tmp.points.len()
        && (s.converged || s.message.is_empty())
        && !s.message.contains("conflict")
        && moved.iter().all(|(n, at)| {
            let i = point_index(&tmp, n).unwrap_or(0);
            dist(s.points[i], add(*at, delta)) < 1e-3 * (1.0 + len(delta))
        });
    if !ok {
        return None;
    }
    let mut out = start.clone();
    out.solved = s;
    bake(&mut out);
    out.solved = pm_lang::solve_doc(&out);
    Some(out)
}

/// The points a selection drags: a point itself, or all points of an entity.
pub fn drag_points(doc: &SketchDoc, what: &Sel) -> Vec<String> {
    match what {
        Sel::Point(n) => vec![n.clone()],
        Sel::Entity(n) => match entity_index(doc, n) {
            Some(i) => {
                let e = &doc.entities[i];
                match &e.kind {
                    E::Arc { center, .. } => vec![center.clone(), entity_points(e)[1].to_string(), entity_points(e)[2].to_string()],
                    _ => entity_points(e).iter().map(|s| s.to_string()).collect(),
                }
            }
            None => vec![],
        },
    }
}

/// "Fully constrained" / "N degrees of freedom", plus the solver message.
pub fn status_text(doc: &SketchDoc) -> String {
    let s = &doc.solved;
    let mut t = if s.dof == 0 && s.converged {
        "Fully constrained".to_string()
    } else if s.dof == 1 {
        "1 degree of freedom".to_string()
    } else {
        format!("{} degrees of freedom", s.dof)
    };
    if !s.message.is_empty() {
        t.push_str(" · ");
        t.push_str(&s.message);
    }
    t
}

/// Solve state for colouring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolveState {
    Under,
    Full,
    Failed,
}

pub fn solve_state(doc: &SketchDoc) -> SolveState {
    let s = &doc.solved;
    if !s.converged && !s.message.is_empty() && !doc.points.is_empty() {
        SolveState::Failed
    } else if s.dof == 0 && s.converged {
        SolveState::Full
    } else {
        SolveState::Under
    }
}
