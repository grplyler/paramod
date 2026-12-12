//! `sketch { ... }`: build a `pm_core::Sketch`, solve it, read the closed outline back as a profile.
use crate::ast::*;
use crate::eval::Ev;
use crate::value::*;
use glam::{DAffine2, DVec2};
use pm_core::{Constraint, Diagnostic, Entity, Path2, Profile, Seg2, Sketch, SketchPlane, Solution, Span};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Line,
    Arc,
    Circle,
}

impl Ev {
    pub fn eval_sketch(&mut self, sk: &SketchAst) -> R<V> {
        let mut s = Sketch::default();
        let mut points: HashMap<String, usize> = HashMap::new();
        let mut ents: HashMap<String, (usize, Kind)> = HashMap::new();
        let mut construction: Vec<bool> = Vec::new();
        let offset = match &sk.offset {
            Some(e) => self.eval_num(e, "the sketch offset")?,
            None => 0.0,
        };

        for it in &sk.items {
            if let SketchItem::Point { name, at } = it {
                let v = self.eval(at)?;
                let n = as_nums(&v, at.span, "a point")?;
                let [x, y] = n.as_slice() else {
                    return err(at.span, "a point is [x, y]");
                };
                if points.insert(name.0.clone(), s.points.len()).is_some() {
                    return err(name.1, format!("point `{}` is declared twice", name.0));
                }
                s.points.push(DVec2::new(*x, *y));
            }
        }
        let pt = |points: &HashMap<String, usize>, ents: &HashMap<String, (usize, Kind)>, n: &NameRef| -> R<usize> {
            match points.get(&n.0) {
                Some(i) => Ok(*i),
                None if ents.contains_key(&n.0) => err(n.1, format!("`{}` is a line/arc/circle, expected a point", n.0)),
                None => err(n.1, format!("unknown point `{}`", n.0)),
            }
        };
        for it in &sk.items {
            let (name, ent, cons) = match it {
                SketchItem::Line { name, a, b, construction } => {
                    let (a, b) = (pt(&points, &ents, a)?, pt(&points, &ents, b)?);
                    (name, (Entity::Line { a, b }, Kind::Line), *construction)
                }
                SketchItem::Arc { name, center, start, end, construction } => {
                    let (c, st, en) = (pt(&points, &ents, center)?, pt(&points, &ents, start)?, pt(&points, &ents, end)?);
                    (name, (Entity::Arc { center: c, start: st, end: en }, Kind::Arc), *construction)
                }
                SketchItem::Circle { name, center, r, construction } => {
                    let c = pt(&points, &ents, center)?;
                    let rv = self.eval_num(r, "a radius")?;
                    if rv <= 0.0 {
                        return err(r.span, "circle radius must be greater than 0");
                    }
                    (name, (Entity::Circle { center: c, r: rv }, Kind::Circle), *construction)
                }
                _ => continue,
            };
            if ents.insert(name.0.clone(), (s.entities.len(), ent.1)).is_some() {
                return err(name.1, format!("`{}` is declared twice", name.0));
            }
            s.entities.push(ent.0);
            construction.push(cons);
        }

        for it in &sk.items {
            let SketchItem::Con { kind: (k, ks), refs, value } = it else { continue };
            let ks = *ks;
            let want = |n: usize, has_val: Option<bool>| -> R<()> {
                if refs.len() != n {
                    return err(ks, format!("`{k}` takes {n} name(s), got {}", refs.len()));
                }
                match (has_val, value.is_some()) {
                    (Some(true), false) => err(ks, format!("`{k}` needs `= value`")),
                    (Some(false), true) => err(ks, format!("`{k}` takes no `= value`")),
                    _ => Ok(()),
                }
            };
            let ent = |i: usize, kinds: &[Kind], what: &str| -> R<usize> {
                let n = &refs[i];
                match ents.get(&n.0) {
                    Some((idx, kind)) if kinds.contains(kind) => Ok(*idx),
                    Some(_) => err(n.1, format!("`{}` is not {what}", n.0)),
                    None => err(n.1, format!("unknown line/arc/circle `{}`", n.0)),
                }
            };
            let pnt = |i: usize| pt(&points, &ents, &refs[i]);
            let val = |me: &mut Ev, what: &str| -> R<f64> {
                match value {
                    Some(e) => me.eval_num(e, what),
                    None => err(ks, format!("`{k}` needs `= value`")),
                }
            };
            let c = match k.as_str() {
                "fix" => {
                    if refs.len() != 1 {
                        return err(ks, "`fix` takes one point");
                    }
                    let p = pnt(0)?;
                    let at = match value {
                        Some(e) => {
                            let v = self.eval(e)?;
                            let n = as_nums(&v, e.span, "a position")?;
                            let [x, y] = n.as_slice() else { return err(e.span, "a position is [x, y]") };
                            DVec2::new(*x, *y)
                        }
                        None => s.points[p],
                    };
                    Constraint::Fix { p, at }
                }
                "coincident" => {
                    want(2, Some(false))?;
                    Constraint::Coincident { p1: pnt(0)?, p2: pnt(1)? }
                }
                "horizontal" => {
                    want(1, Some(false))?;
                    Constraint::Horizontal { l: ent(0, &[Kind::Line], "a line")? }
                }
                "vertical" => {
                    want(1, Some(false))?;
                    Constraint::Vertical { l: ent(0, &[Kind::Line], "a line")? }
                }
                "distance" | "dx" | "dy" => {
                    want(2, Some(true))?;
                    let (p1, p2) = (pnt(0)?, pnt(1)?);
                    let d = val(self, "the distance")?;
                    match k.as_str() {
                        "distance" => Constraint::Distance { p1, p2, d },
                        "dx" => Constraint::DistanceX { p1, p2, d },
                        _ => Constraint::DistanceY { p1, p2, d },
                    }
                }
                "length" => {
                    want(1, Some(true))?;
                    let l = ent(0, &[Kind::Line], "a line")?;
                    Constraint::Length { l, d: val(self, "the length")? }
                }
                "parallel" | "perpendicular" | "equal" => {
                    want(2, Some(false))?;
                    let (l1, l2) = (ent(0, &[Kind::Line], "a line")?, ent(1, &[Kind::Line], "a line")?);
                    match k.as_str() {
                        "parallel" => Constraint::Parallel { l1, l2 },
                        "perpendicular" => Constraint::Perpendicular { l1, l2 },
                        _ => Constraint::EqualLength { l1, l2 },
                    }
                }
                "angle" => {
                    want(2, Some(true))?;
                    let (l1, l2) = (ent(0, &[Kind::Line], "a line")?, ent(1, &[Kind::Line], "a line")?);
                    Constraint::Angle { l1, l2, a: val(self, "the angle")?.to_radians() }
                }
                "radius" => {
                    want(1, Some(true))?;
                    let e = ent(0, &[Kind::Arc, Kind::Circle], "an arc or circle")?;
                    Constraint::Radius { e, r: val(self, "the radius")? }
                }
                "tangent" => {
                    want(2, Some(false))?;
                    Constraint::Tangent {
                        l: ent(0, &[Kind::Line], "a line")?,
                        e: ent(1, &[Kind::Arc, Kind::Circle], "an arc or circle")?,
                    }
                }
                "on" => {
                    want(2, Some(false))?;
                    Constraint::PointOn { p: pnt(0)?, e: ent(1, &[Kind::Line, Kind::Arc, Kind::Circle], "a line, arc or circle")? }
                }
                "midpoint" => {
                    want(2, Some(false))?;
                    Constraint::Midpoint { p: pnt(0)?, l: ent(1, &[Kind::Line], "a line")? }
                }
                other => {
                    return err(
                        ks,
                        format!(
                            "unknown sketch statement `{other}` (point, line, arc, circle, fix, coincident, horizontal, vertical, distance, dx, dy, length, parallel, perpendicular, angle, equal, radius, tangent, on, midpoint)"
                        ),
                    );
                }
            };
            s.constraints.push(c);
        }

        let sol = match pm_solve::solve(&s) {
            Ok(x) => x,
            Err(pm_solve::SolveError::Conflict { residual }) => {
                return err(sk.span, format!("sketch constraints conflict (residual {residual:.2e}); remove or relax one"));
            }
            Err(e) => return err(sk.span, e.to_string()),
        };
        if sol.dof > 0 {
            self.diags.push(Diagnostic::warning(
                format!("sketch is under-constrained: {} degree(s) of freedom left", sol.dof),
                sk.span,
            ));
        }
        if !sol.converged && sol.residual > 1e-6 {
            self.diags.push(Diagnostic::warning(
                format!("sketch solver did not fully converge (residual {:.2e})", sol.residual),
                sk.span,
            ));
        }
        let prof = outline(&s, &sol, &construction, sk.span)?;
        Ok(if sk.plane == SketchPlane::Xy && offset == 0.0 { V::Prof(prof) } else { V::Placed(prof, sk.plane, offset) })
    }
}

struct Edge {
    p0: usize,
    p1: usize,
    center: Option<usize>,
}

fn arc_samples(c: DVec2, from: DVec2, to: DVec2, ccw: bool, n: usize) -> Vec<DVec2> {
    let r = (from - c).length();
    let a0 = (from - c).y.atan2((from - c).x);
    let mut a1 = (to - c).y.atan2((to - c).x);
    if ccw {
        while a1 <= a0 {
            a1 += std::f64::consts::TAU;
        }
    } else {
        while a1 >= a0 {
            a1 -= std::f64::consts::TAU;
        }
    }
    (1..n).map(|k| {
        let a = a0 + (a1 - a0) * k as f64 / n as f64;
        c + DVec2::new(a.cos(), a.sin()) * r
    }).collect()
}

fn shoelace(p: &[DVec2]) -> f64 {
    let mut a = 0.0;
    for i in 0..p.len() {
        let (u, v) = (p[i], p[(i + 1) % p.len()]);
        a += u.x * v.y - v.x * u.y;
    }
    a.abs() / 2.0
}

/// Chain lines and arcs into closed loops (in declaration order); circles are loops of their own.
/// The largest loop is the outline and the others are holes.
fn outline(s: &Sketch, sol: &Solution, construction: &[bool], span: Span) -> R<Profile> {
    let (mut loops, open) = loops(s, sol, construction);
    if let Some(m) = open {
        return err(span, m);
    }
    if loops.is_empty() {
        return err(span, "sketch has no closed outline (add lines or arcs that form a loop, or a circle)");
    }
    loops.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut it = loops.into_iter().map(|l| l.0);
    let outer = it.next().unwrap();
    let holes: Vec<Profile> = it.collect();
    Ok(if holes.is_empty() { outer } else { Profile::Diff(Box::new(outer), holes) })
}

/// Closed loops of non-construction geometry with their areas, plus the first reason an edge chain
/// did not close (if any).
pub(crate) fn loops(s: &Sketch, sol: &Solution, construction: &[bool]) -> (Vec<(Profile, f64)>, Option<String>) {
    let pos = |i: usize| sol.points.get(i).copied().unwrap_or(s.points[i]);
    // Points tied by `coincident` are one node.
    let mut parent: Vec<usize> = (0..s.points.len()).collect();
    fn find(p: &mut Vec<usize>, i: usize) -> usize {
        let mut r = i;
        while p[r] != r {
            r = p[r];
        }
        r
    }
    for c in &s.constraints {
        if let Constraint::Coincident { p1, p2 } = c {
            let (a, b) = (find(&mut parent, *p1), find(&mut parent, *p2));
            parent[a] = b;
        }
    }
    let mut same = |a: usize, b: usize| a == b || find(&mut parent, a) == find(&mut parent, b) || pos(a).distance(pos(b)) < 1e-6;

    let mut edges = Vec::new();
    let mut circles = Vec::new();
    for (i, e) in s.entities.iter().enumerate() {
        if construction.get(i).copied().unwrap_or(false) {
            continue;
        }
        match *e {
            Entity::Line { a, b } => edges.push(Edge { p0: a, p1: b, center: None }),
            Entity::Arc { center, start, end } => edges.push(Edge { p0: start, p1: end, center: Some(center) }),
            Entity::Circle { center, r } => {
                let solved = sol.radii.get(i).copied().unwrap_or(0.0);
                circles.push((center, if solved > 0.0 { solved } else { r }));
            }
        }
    }
    let mut used = vec![false; edges.len()];
    let mut loops: Vec<(Profile, f64)> = Vec::new();
    let mut open: Option<String> = None;
    'edges: for i in 0..edges.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let start_node = edges[i].p0;
        let start = pos(start_node);
        let mut cur = edges[i].p1;
        let mut segs: Vec<Seg2> = Vec::new();
        let mut poly = vec![start];
        let push = |e: &Edge, fwd: bool, segs: &mut Vec<Seg2>, poly: &mut Vec<DVec2>| {
            let (from, to) = if fwd { (e.p0, e.p1) } else { (e.p1, e.p0) };
            match e.center {
                None => segs.push(Seg2::Line { to: pos(to) }),
                Some(c) => {
                    poly.extend(arc_samples(pos(c), pos(from), pos(to), fwd, 8));
                    segs.push(Seg2::Arc { to: pos(to), center: pos(c), ccw: fwd });
                }
            }
            poly.push(pos(to));
        };
        push(&edges[i], true, &mut segs, &mut poly);
        let mut guard = 0;
        while !same(cur, start_node) {
            guard += 1;
            let mut found = None;
            for (j, e) in edges.iter().enumerate() {
                if used[j] {
                    continue;
                }
                if same(e.p0, cur) {
                    found = Some((j, true));
                    break;
                }
                if same(e.p1, cur) {
                    found = Some((j, false));
                    break;
                }
            }
            let Some((j, fwd)) = found else {
                open.get_or_insert_with(|| "sketch outline is not closed: a line or arc ends where nothing else starts".to_string());
                continue 'edges;
            };
            if guard > edges.len() + 1 {
                open.get_or_insert_with(|| "sketch outline is not closed".to_string());
                continue 'edges;
            }
            used[j] = true;
            push(&edges[j], fwd, &mut segs, &mut poly);
            cur = if fwd { edges[j].p1 } else { edges[j].p0 };
        }
        // Snap the last point onto the start so the path closes exactly.
        match segs.last_mut() {
            Some(Seg2::Line { to }) | Some(Seg2::Arc { to, .. }) => *to = start,
            None => {}
        }
        poly.pop();
        let area = shoelace(&poly);
        loops.push((Profile::Path(Path2 { start, segs }), area));
    }
    for (c, r) in circles {
        let p = Profile::Transform(DAffine2::from_translation(pos(c)), Box::new(Profile::Circle { r }));
        loops.push((p, std::f64::consts::PI * r * r));
    }
    (loops, open)
}
