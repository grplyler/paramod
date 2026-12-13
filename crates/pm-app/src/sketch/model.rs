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
    /// A constraint or dimension, by its index in `SketchDoc::constraints`.
    Constraint(usize),
}

impl Sel {
    /// The point or entity name ("" for a constraint).
    pub fn name(&self) -> &str {
        match self {
            Sel::Point(n) | Sel::Entity(n) => n,
            Sel::Constraint(_) => "",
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
    let gone_cons: Vec<usize> = sel.iter().filter_map(|s| if let Sel::Constraint(i) = s { Some(*i) } else { None }).collect();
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
    let mut ci = 0;
    doc.constraints.retain(|c| {
        let i = ci;
        ci += 1;
        !gone_cons.contains(&i) && !c.refs.iter().any(|r| gone_pts.contains(r) || gone_ents.contains(r))
    });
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
        Sel::Constraint(_) => vec![],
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

// ---- constraint tools ---------------------------------------------------------------------------

/// The constraint buttons. Each applies to the current selection and is greyed out when
/// `constraints_for` finds nothing to add.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CTool {
    Coincident,
    Horizontal,
    Vertical,
    Parallel,
    Perpendicular,
    Tangent,
    Equal,
    Midpoint,
    Fix,
}

impl CTool {
    pub const ALL: [CTool; 9] = [
        CTool::Coincident,
        CTool::Horizontal,
        CTool::Vertical,
        CTool::Parallel,
        CTool::Perpendicular,
        CTool::Tangent,
        CTool::Equal,
        CTool::Midpoint,
        CTool::Fix,
    ];
    pub fn label(self) -> &'static str {
        match self {
            CTool::Coincident => "Coincident",
            CTool::Horizontal => "Horizontal",
            CTool::Vertical => "Vertical",
            CTool::Parallel => "Parallel",
            CTool::Perpendicular => "Perpendicular",
            CTool::Tangent => "Tangent",
            CTool::Equal => "Equal",
            CTool::Midpoint => "Midpoint",
            CTool::Fix => "Fix",
        }
    }
    /// What the tool needs selected, for the hint when it does not fit.
    pub fn needs(self) -> &'static str {
        match self {
            CTool::Coincident => "two points, or a point and a line, arc or circle",
            CTool::Horizontal | CTool::Vertical => "one or more lines",
            CTool::Parallel | CTool::Perpendicular => "two lines",
            CTool::Tangent => "a line and an arc or circle",
            CTool::Equal => "two or more lines",
            CTool::Midpoint => "a point and a line",
            CTool::Fix => "one or more points",
        }
    }
}

/// A selection sorted by what it is.
#[derive(Default, Debug)]
pub struct Picked {
    pub points: Vec<String>,
    pub lines: Vec<String>,
    /// Arcs and circles.
    pub rounds: Vec<String>,
}

pub fn picked(doc: &SketchDoc, sel: &[Sel]) -> Picked {
    let mut p = Picked::default();
    for s in sel {
        match s {
            Sel::Point(n) if point_index(doc, n).is_some() => p.points.push(n.clone()),
            Sel::Entity(n) => match entity_index(doc, n).map(|i| &doc.entities[i].kind) {
                Some(E::Line { .. }) => p.lines.push(n.clone()),
                Some(E::Arc { .. }) | Some(E::Circle { .. }) => p.rounds.push(n.clone()),
                None => {}
            },
            _ => {}
        }
    }
    p
}

fn same_refs(a: &[String], b: &[&str], unordered: bool) -> bool {
    if a.len() != b.len() {
        return false;
    }
    if unordered {
        let mut x: Vec<&str> = a.iter().map(String::as_str).collect();
        let mut y = b.to_vec();
        x.sort();
        y.sort();
        x == y
    } else {
        a.iter().map(String::as_str).eq(b.iter().copied())
    }
}

/// Is there already a constraint of this kind on these names?
pub fn has_constraint(doc: &SketchDoc, kind: K, refs: &[&str]) -> bool {
    let unordered = matches!(kind, K::Coincident | K::Parallel | K::Perpendicular | K::Equal | K::Distance);
    doc.constraints.iter().any(|c| c.kind == kind && same_refs(&c.refs, refs, unordered))
}

fn r3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

/// The constraints `tool` would add for `sel` (empty: it does not fit, or everything it would add
/// is already there).
pub fn constraints_for(doc: &SketchDoc, tool: CTool, sel: &[Sel]) -> Vec<SkConstraint> {
    let p = picked(doc, sel);
    let mut out: Vec<SkConstraint> = vec![];
    let push = |out: &mut Vec<SkConstraint>, k: K, refs: &[&str]| {
        if !has_constraint(doc, k, refs) && !out.iter().any(|c| c.kind == k && same_refs(&c.refs, refs, true)) {
            out.push(constraint(k, refs));
        }
    };
    match tool {
        CTool::Coincident => {
            if p.lines.is_empty() && p.rounds.is_empty() && p.points.len() >= 2 {
                for q in &p.points[1..] {
                    if *q != p.points[0] {
                        push(&mut out, K::Coincident, &[&p.points[0], q]);
                    }
                }
            } else if p.points.len() == 1 && p.lines.len() + p.rounds.len() == 1 {
                let e = p.lines.first().or(p.rounds.first()).map(String::as_str).unwrap_or("");
                // a point already at the end of that entity is coincident with it by construction
                let own = entity_index(doc, e).map(|i| entity_points(&doc.entities[i]).contains(&p.points[0].as_str()));
                if own != Some(true) {
                    push(&mut out, K::On, &[&p.points[0], e]);
                }
            }
        }
        CTool::Horizontal | CTool::Vertical => {
            if p.points.is_empty() && p.rounds.is_empty() {
                let k = if tool == CTool::Horizontal { K::Horizontal } else { K::Vertical };
                let other = if tool == CTool::Horizontal { K::Vertical } else { K::Horizontal };
                for l in &p.lines {
                    // horizontal and vertical on one line would collapse it
                    if !has_constraint(doc, other, &[l]) {
                        push(&mut out, k, &[l]);
                    }
                }
            }
        }
        CTool::Parallel | CTool::Perpendicular => {
            if p.points.is_empty() && p.rounds.is_empty() && p.lines.len() == 2 {
                let k = if tool == CTool::Parallel { K::Parallel } else { K::Perpendicular };
                let other = if tool == CTool::Parallel { K::Perpendicular } else { K::Parallel };
                let refs = [p.lines[0].as_str(), p.lines[1].as_str()];
                if !has_constraint(doc, other, &refs) {
                    push(&mut out, k, &refs);
                }
            }
        }
        CTool::Tangent => {
            if p.points.is_empty() && p.lines.len() == 1 && p.rounds.len() == 1 {
                push(&mut out, K::Tangent, &[&p.lines[0], &p.rounds[0]]);
            }
        }
        CTool::Equal => {
            if p.points.is_empty() && p.rounds.is_empty() && p.lines.len() >= 2 {
                for l in &p.lines[1..] {
                    push(&mut out, K::Equal, &[&p.lines[0], l]);
                }
            }
        }
        CTool::Midpoint => {
            if p.points.len() == 1 && p.lines.len() == 1 && p.rounds.is_empty() {
                push(&mut out, K::Midpoint, &[&p.points[0], &p.lines[0]]);
            }
        }
        CTool::Fix => {
            // Points, plus the points of any selected geometry.
            let mut pts = p.points.clone();
            for n in p.lines.iter().chain(&p.rounds) {
                if let Some(i) = entity_index(doc, n) {
                    let e = &doc.entities[i];
                    let ends: Vec<&str> = match &e.kind {
                        E::Arc { center, .. } => vec![center.as_str()],
                        _ => entity_points(e),
                    };
                    for q in ends {
                        if !pts.iter().any(|x| x == q) {
                            pts.push(q.to_string());
                        }
                    }
                }
            }
            let pos = positions(doc);
            for n in pts {
                if has_constraint(doc, K::Fix, &[&n]) {
                    continue;
                }
                if let Some(i) = point_index(doc, &n) {
                    let mut c = constraint(K::Fix, &[&n]);
                    c.expr = Some(format!("[{}, {}]", r3(pos[i][0]), r3(pos[i][1])));
                    out.push(c);
                }
            }
        }
    }
    out
}

/// Which constraint buttons fit `sel` (same order as `CTool::ALL`).
pub fn applicable(doc: &SketchDoc, sel: &[Sel]) -> [bool; 9] {
    let mut r = [false; 9];
    for (i, t) in CTool::ALL.into_iter().enumerate() {
        r[i] = !constraints_for(doc, t, sel).is_empty();
    }
    r
}

/// A solve that worked before `before` and fails now is a conflict the edit caused.
fn broke(before: &pm_core::SketchSolved, after: &pm_core::SketchSolved) -> Option<String> {
    if after.converged || !before.converged {
        return None;
    }
    Some(if after.message.is_empty() { "the solver could not satisfy the constraints".to_string() } else { after.message.clone() })
}

/// Run `edit` on a copy, solve it, and keep it only when the sketch still solves. On success the
/// solved positions become the guesses (so the written source shows where things are).
pub fn try_edit(doc: &mut SketchDoc, edit: impl FnOnce(&mut SketchDoc) -> Result<(), String>) -> Result<(), String> {
    let mut d = doc.clone();
    if d.solved.points.len() != d.points.len() {
        resolve(&mut d);
    }
    let before = d.solved.clone();
    edit(&mut d)?;
    resolve(&mut d);
    if let Some(m) = broke(&before, &d.solved) {
        return Err(m);
    }
    bake(&mut d);
    resolve(&mut d);
    *doc = d;
    Ok(())
}

/// Add constraints (from `constraints_for`), refusing the edit if the sketch stops solving.
pub fn apply_constraints(doc: &mut SketchDoc, new: Vec<SkConstraint>) -> Result<(), String> {
    if new.is_empty() {
        return Err("nothing to add".into());
    }
    try_edit(doc, |d| {
        d.constraints.extend(new);
        Ok(())
    })
}

// ---- dimensions -------------------------------------------------------------------------------

/// A dimension about to be created: what it measures and its current value.
#[derive(Clone, Debug, PartialEq)]
pub struct DimPlan {
    pub kind: K,
    pub refs: Vec<String>,
    /// The measured value in sketch units (degrees for angles).
    pub value: f64,
}

/// Signed angle in degrees from line `l1`'s direction to `l2`'s, in (-180, 180].
pub fn line_angle(doc: &SketchDoc, pos: &[V2], l1: &str, l2: &str) -> Option<f64> {
    let dir = |n: &str| -> Option<V2> {
        match &doc.entities[entity_index(doc, n)?].kind {
            E::Line { a, b } => Some(sub(pos[point_index(doc, b)?], pos[point_index(doc, a)?])),
            _ => None,
        }
    };
    let (u, v) = (dir(l1)?, dir(l2)?);
    if len(u) < 1e-12 || len(v) < 1e-12 {
        return None;
    }
    Some((u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]).to_degrees())
}

/// The current value of a dimension kind on `refs`, measured from the solved positions.
pub fn measure(doc: &SketchDoc, kind: K, refs: &[String]) -> Option<f64> {
    let pos = positions(doc);
    let rad = radii(doc);
    let pt = |n: &str| point_index(doc, n).map(|i| pos[i]);
    match kind {
        K::Distance => Some(dist(pt(refs.first()?)?, pt(refs.get(1)?)?)),
        K::Dx => Some((pt(refs.get(1)?)?[0] - pt(refs.first()?)?[0]).abs()),
        K::Dy => Some((pt(refs.get(1)?)?[1] - pt(refs.first()?)?[1]).abs()),
        K::Length => match &doc.entities[entity_index(doc, refs.first()?)?].kind {
            E::Line { a, b } => Some(dist(pt(a)?, pt(b)?)),
            _ => None,
        },
        K::Radius => {
            let i = entity_index(doc, refs.first()?)?;
            match &doc.entities[i].kind {
                E::Circle { .. } => Some(rad[i]),
                E::Arc { center, start, .. } => Some(dist(pt(center)?, pt(start)?)),
                _ => None,
            }
        }
        K::Angle => line_angle(doc, &pos, refs.first()?, refs.get(1)?),
        _ => None,
    }
}

/// What a finished set of picks dimensions: two points (distance), a line (length), an arc or
/// circle (radius), two lines (angle, ordered so it measures 0..180). None when they do not fit.
pub fn dimension_for(doc: &SketchDoc, picks: &[Sel]) -> Option<DimPlan> {
    let p = picked(doc, picks);
    let (kind, refs): (K, Vec<String>) = match (p.points.len(), p.lines.len(), p.rounds.len()) {
        (2, 0, 0) if p.points[0] != p.points[1] => (K::Distance, p.points.clone()),
        (0, 1, 0) => (K::Length, p.lines.clone()),
        (0, 0, 1) => (K::Radius, p.rounds.clone()),
        (0, 2, 0) if p.lines[0] != p.lines[1] => {
            let pos = positions(doc);
            let a = line_angle(doc, &pos, &p.lines[0], &p.lines[1])?;
            if a < 0.0 { (K::Angle, vec![p.lines[1].clone(), p.lines[0].clone()]) } else { (K::Angle, p.lines.clone()) }
        }
        _ => return None,
    };
    let value = measure(doc, kind, &refs)?;
    Some(DimPlan { kind, refs, value })
}

/// Round a measured value for the field's starting text.
pub fn value_text(v: f64) -> String {
    let t = format!("{:.3}", v);
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" || t.is_empty() { "0".into() } else { t.to_string() }
}

/// Dimensions of length, distance and radius must be positive.
pub fn check_dim_value(kind: K, v: f64) -> Result<(), String> {
    if !v.is_finite() {
        return Err("that is not a finite number".into());
    }
    if matches!(kind, K::Length | K::Distance | K::Radius) && v <= 0.0 {
        return Err("must be greater than zero".into());
    }
    Ok(())
}

/// Index of the dimension of this kind on these names, if any.
pub fn find_dimension(doc: &SketchDoc, kind: K, refs: &[String]) -> Option<usize> {
    let r: Vec<&str> = refs.iter().map(String::as_str).collect();
    doc.constraints.iter().position(|c| c.kind == kind && same_refs(&c.refs, &r, kind == K::Distance))
}

/// Add a dimension with expression `expr` (already checked, evaluating to `value`). A second
/// dimension on the same thing replaces the first. Refused if the sketch stops solving.
pub fn add_dimension(doc: &mut SketchDoc, plan: &DimPlan, expr: &str, value: f64) -> Result<(), String> {
    check_dim_value(plan.kind, value)?;
    let existing = find_dimension(doc, plan.kind, &plan.refs);
    match existing {
        Some(i) => set_dimension(doc, i, expr, value),
        None => try_edit(doc, |d| {
            d.constraints.push(SkConstraint {
                kind: plan.kind,
                refs: plan.refs.clone(),
                expr: Some(expr.trim().to_string()),
                value: Some(value),
            });
            Ok(())
        }),
    }
}

/// Change dimension `ci` to `expr` / `value`. Refused (doc untouched) if it is not a dimension,
/// the value is unusable, or the sketch stops solving.
pub fn set_dimension(doc: &mut SketchDoc, ci: usize, expr: &str, value: f64) -> Result<(), String> {
    let kind = match doc.constraints.get(ci) {
        Some(c) if c.kind.is_dimension() => c.kind,
        _ => return Err("not a dimension".into()),
    };
    check_dim_value(kind, value)?;
    try_edit(doc, |d| {
        let c = &mut d.constraints[ci];
        c.expr = Some(expr.trim().to_string());
        c.value = Some(value);
        Ok(())
    })
}
