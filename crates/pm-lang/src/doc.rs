//! Editable sketches and param edits: `sketches`, `write_sketch`, `solve_doc`, `add_param`,
//! `rename_param`, `remove_param`. The source text stays the truth; these functions read and print it.
use crate::ast::*;
use crate::eval::Ev;
use crate::lexer::{lex, Token, T};
use crate::value::*;
use crate::{builtins, parser};
use glam::DVec2;
use pm_core::{
    Constraint, Entity, ParamKind, Scene, SkConstraint, SkConstraintKind as K, SkEntity, SkEntityKind, SkPoint, Sketch,
    SketchDoc, SketchPlane, SketchSolved, Span, Value,
};
use std::collections::HashMap;
use std::rc::Rc;

const KEYWORDS: [&str; 12] = ["if", "then", "else", "for", "in", "and", "or", "not", "let", "true", "false", "pi"];

fn kind_word(k: K) -> &'static str {
    match k {
        K::Fix => "fix",
        K::Coincident => "coincident",
        K::Horizontal => "horizontal",
        K::Vertical => "vertical",
        K::Distance => "distance",
        K::Dx => "dx",
        K::Dy => "dy",
        K::Length => "length",
        K::Parallel => "parallel",
        K::Perpendicular => "perpendicular",
        K::Angle => "angle",
        K::Equal => "equal",
        K::Radius => "radius",
        K::Tangent => "tangent",
        K::On => "on",
        K::Midpoint => "midpoint",
    }
}

fn word_kind(w: &str) -> Option<K> {
    [
        K::Fix, K::Coincident, K::Horizontal, K::Vertical, K::Distance, K::Dx, K::Dy, K::Length, K::Parallel,
        K::Perpendicular, K::Angle, K::Equal, K::Radius, K::Tangent, K::On, K::Midpoint,
    ]
    .into_iter()
    .find(|k| kind_word(*k) == w)
}

fn round3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn fmt3(v: f64) -> String {
    format!("{}", round3(v))
}

fn plane_word(p: SketchPlane) -> &'static str {
    match p {
        SketchPlane::Xy => "xy",
        SketchPlane::Xz => "xz",
        SketchPlane::Yz => "yz",
    }
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(ch) if ch.is_alphabetic() || ch == '_')
        && c.all(|ch| ch.is_alphanumeric() || ch == '_')
        && !KEYWORDS.contains(&s)
}

fn slice(src: &str, s: Span) -> String {
    src.get(s.start..s.end).unwrap_or("").trim().to_string()
}

// ---- reading ----

pub fn sketches(source: &str) -> Vec<SketchDoc> {
    let src = source.to_string();
    std::panic::catch_unwind(move || sketches_inner(&src)).unwrap_or_default()
}

fn sketches_inner(source: &str) -> Vec<SketchDoc> {
    let mut diags = Vec::new();
    let items = parser::parse(source, &mut diags);
    let mut ev = Ev::new();
    if let Some(u) = items.iter().find_map(|i| if let Item::Unit(u, _) = i { Some(*u) } else { None }) {
        ev.unit = u;
    }
    let mut scene = Scene::default();
    let mut out = Vec::new();
    for it in &items {
        match it {
            Item::Param(p) => {
                ev.param(p, &mut scene);
            }
            Item::Fn(f) => {
                ev.fns.insert(f.name.0.clone(), Rc::new(f.clone()));
            }
            Item::Let { name, expr } => {
                if let EK::Sketch(sk) = &expr.k {
                    out.push(build_doc(&mut ev, source, &name.0, sk));
                }
                let v = ev.eval(expr).unwrap_or(V::Poison);
                ev.globals.insert(name.0.clone(), v);
            }
            _ => {}
        }
    }
    out
}

fn build_doc(ev: &mut Ev, source: &str, name: &str, sk: &SketchAst) -> SketchDoc {
    let mut doc = SketchDoc {
        name: name.to_string(),
        plane: sk.plane,
        offset: sk.offset.as_ref().map(|e| slice(source, e.span)).unwrap_or_else(|| "0".into()),
        span: sk.span,
        ..SketchDoc::default()
    };
    let mut problems: Vec<String> = Vec::new();
    for it in &sk.items {
        match it {
            SketchItem::Point { name, at } => {
                let xy = ev
                    .eval(at)
                    .ok()
                    .and_then(|v| as_nums(&v, at.span, "a point").ok())
                    .filter(|n| n.len() == 2)
                    .unwrap_or_else(|| {
                        problems.push(format!("point `{}` has no numeric position", name.0));
                        vec![0.0, 0.0]
                    });
                doc.points.push(SkPoint { name: name.0.clone(), x: round3(xy[0]), y: round3(xy[1]) });
            }
            SketchItem::Line { name, a, b, construction } => doc.entities.push(SkEntity {
                name: name.0.clone(),
                kind: SkEntityKind::Line { a: a.0.clone(), b: b.0.clone() },
                construction: *construction,
            }),
            SketchItem::Arc { name, center, start, end, construction } => doc.entities.push(SkEntity {
                name: name.0.clone(),
                kind: SkEntityKind::Arc { center: center.0.clone(), start: start.0.clone(), end: end.0.clone() },
                construction: *construction,
            }),
            SketchItem::Circle { name, center, r, construction } => {
                let rv = ev.eval_num(r, "a radius").unwrap_or_else(|_| {
                    problems.push(format!("circle `{}` has no numeric radius", name.0));
                    1.0
                });
                doc.entities.push(SkEntity {
                    name: name.0.clone(),
                    kind: SkEntityKind::Circle { center: center.0.clone(), r: if round3(rv) > 0.0 { round3(rv) } else { rv } },
                    construction: *construction,
                });
            }
            SketchItem::Con { kind, refs, value } => {
                let Some(k) = word_kind(&kind.0) else {
                    problems.push(format!("unknown sketch statement `{}`", kind.0));
                    continue;
                };
                let expr = value.as_ref().map(|e| slice(source, e.span));
                let val = match value {
                    Some(e) if k.is_dimension() => match ev.eval_num(e, "a value") {
                        Ok(v) => Some(v),
                        Err(_) => {
                            problems.push(format!("the value of `{}` could not be evaluated", kind.0));
                            None
                        }
                    },
                    _ => None,
                };
                doc.constraints.push(SkConstraint { kind: k, refs: refs.iter().map(|r| r.0.clone()).collect(), expr, value: val });
            }
        }
    }
    doc.solved = solve_doc(&doc);
    if doc.solved.message.is_empty() && !problems.is_empty() {
        doc.solved.message = problems.join("; ");
    }
    doc
}

// ---- solving ----

#[derive(Clone, Copy, PartialEq)]
enum EntKind {
    Line,
    Arc,
    Circle,
}

fn literal_pair(s: &str) -> Option<DVec2> {
    let inner = s.trim().strip_prefix('[')?.strip_suffix(']')?;
    let (a, b) = inner.split_once(',')?;
    Some(DVec2::new(a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// The solver problem for a doc, plus which entities are construction.
fn problem(doc: &SketchDoc) -> Result<(Sketch, Vec<bool>), String> {
    let mut s = Sketch::default();
    let mut points: HashMap<&str, usize> = HashMap::new();
    for p in &doc.points {
        if points.insert(&p.name, s.points.len()).is_some() {
            return Err(format!("point `{}` is declared twice", p.name));
        }
        s.points.push(DVec2::new(p.x, p.y));
    }
    let pt = |n: &str| points.get(n).copied().ok_or_else(|| format!("unknown point `{n}`"));
    let mut ents: HashMap<&str, (usize, EntKind)> = HashMap::new();
    let mut construction = Vec::new();
    for e in &doc.entities {
        let (ent, kind) = match &e.kind {
            SkEntityKind::Line { a, b } => (Entity::Line { a: pt(a)?, b: pt(b)? }, EntKind::Line),
            SkEntityKind::Arc { center, start, end } => {
                (Entity::Arc { center: pt(center)?, start: pt(start)?, end: pt(end)? }, EntKind::Arc)
            }
            SkEntityKind::Circle { center, r } => (Entity::Circle { center: pt(center)?, r: *r }, EntKind::Circle),
        };
        if ents.insert(&e.name, (s.entities.len(), kind)).is_some() || points.contains_key(e.name.as_str()) {
            return Err(format!("`{}` is declared twice", e.name));
        }
        s.entities.push(ent);
        construction.push(e.construction);
    }
    for c in &doc.constraints {
        let w = kind_word(c.kind);
        let want = |n: usize| -> Result<(), String> {
            if c.refs.len() == n { Ok(()) } else { Err(format!("`{w}` takes {n} name(s), got {}", c.refs.len())) }
        };
        let ent = |i: usize, kinds: &[EntKind]| -> Result<usize, String> {
            let n = &c.refs[i];
            match ents.get(n.as_str()) {
                Some((idx, k)) if kinds.contains(k) => Ok(*idx),
                Some(_) => Err(format!("`{n}` is the wrong kind of entity for `{w}`")),
                None => Err(format!("unknown line/arc/circle `{n}`")),
            }
        };
        let val = || -> Result<f64, String> {
            c.value
                .or_else(|| c.expr.as_deref().and_then(|e| e.trim().parse().ok()))
                .ok_or_else(|| format!("`{w}` has no value yet (its expression `{}` is not evaluated)", c.expr.as_deref().unwrap_or("")))
        };
        let con = match c.kind {
            K::Fix => {
                want(1)?;
                let p = pt(&c.refs[0])?;
                let at = c.expr.as_deref().and_then(literal_pair).unwrap_or(s.points[p]);
                Constraint::Fix { p, at }
            }
            K::Coincident => {
                want(2)?;
                Constraint::Coincident { p1: pt(&c.refs[0])?, p2: pt(&c.refs[1])? }
            }
            K::Horizontal => {
                want(1)?;
                Constraint::Horizontal { l: ent(0, &[EntKind::Line])? }
            }
            K::Vertical => {
                want(1)?;
                Constraint::Vertical { l: ent(0, &[EntKind::Line])? }
            }
            K::Distance | K::Dx | K::Dy => {
                want(2)?;
                let (p1, p2, d) = (pt(&c.refs[0])?, pt(&c.refs[1])?, val()?);
                match c.kind {
                    K::Distance => Constraint::Distance { p1, p2, d },
                    K::Dx => Constraint::DistanceX { p1, p2, d },
                    _ => Constraint::DistanceY { p1, p2, d },
                }
            }
            K::Length => {
                want(1)?;
                Constraint::Length { l: ent(0, &[EntKind::Line])?, d: val()? }
            }
            K::Parallel | K::Perpendicular | K::Equal => {
                want(2)?;
                let (l1, l2) = (ent(0, &[EntKind::Line])?, ent(1, &[EntKind::Line])?);
                match c.kind {
                    K::Parallel => Constraint::Parallel { l1, l2 },
                    K::Perpendicular => Constraint::Perpendicular { l1, l2 },
                    _ => Constraint::EqualLength { l1, l2 },
                }
            }
            K::Angle => {
                want(2)?;
                Constraint::Angle { l1: ent(0, &[EntKind::Line])?, l2: ent(1, &[EntKind::Line])?, a: val()?.to_radians() }
            }
            K::Radius => {
                want(1)?;
                Constraint::Radius { e: ent(0, &[EntKind::Arc, EntKind::Circle])?, r: val()? }
            }
            K::Tangent => {
                want(2)?;
                Constraint::Tangent { l: ent(0, &[EntKind::Line])?, e: ent(1, &[EntKind::Arc, EntKind::Circle])? }
            }
            K::On => {
                want(2)?;
                Constraint::PointOn { p: pt(&c.refs[0])?, e: ent(1, &[EntKind::Line, EntKind::Arc, EntKind::Circle])? }
            }
            K::Midpoint => {
                want(2)?;
                Constraint::Midpoint { p: pt(&c.refs[0])?, l: ent(1, &[EntKind::Line])? }
            }
        };
        s.constraints.push(con);
    }
    Ok((s, construction))
}

/// Solve a doc in memory from its point guesses and each constraint's `value`.
pub fn solve_doc(doc: &SketchDoc) -> SketchSolved {
    let guesses = |msg: String| SketchSolved {
        points: doc.points.iter().map(|p| [p.x, p.y]).collect(),
        radii: doc
            .entities
            .iter()
            .map(|e| if let SkEntityKind::Circle { r, .. } = e.kind { r } else { 0.0 })
            .collect(),
        dof: 0,
        converged: false,
        closed: false,
        message: msg,
    };
    let (s, construction) = match problem(doc) {
        Ok(x) => x,
        Err(m) => return guesses(m),
    };
    let sol = match pm_solve::solve(&s) {
        Ok(x) => x,
        Err(pm_solve::SolveError::Conflict { residual }) => {
            return guesses(format!("constraints conflict (residual {residual:.2e}); remove or relax one"));
        }
        Err(e) => return guesses(e.to_string()),
    };
    let (loops, open) = crate::sketch::loops(&s, &sol, &construction);
    let closed = !loops.is_empty();
    let mut message = String::new();
    if !sol.converged && sol.residual > 1e-6 {
        message = format!("solver did not fully converge (residual {:.2e})", sol.residual);
    } else if let Some(o) = open {
        message = o;
    } else if !closed && construction.iter().any(|c| !c) {
        message = "sketch has no closed outline".into();
    }
    SketchSolved {
        points: sol.points.iter().map(|p| [p.x, p.y]).collect(),
        radii: sol.radii.clone(),
        dof: sol.dof,
        converged: sol.converged,
        closed,
        message,
    }
}

// ---- writing ----

fn print_sketch(doc: &SketchDoc) -> Result<String, String> {
    problem(doc)?;
    let mut o = String::from("sketch");
    let off = doc.offset.trim();
    let has_off = !off.is_empty() && off != "0";
    if doc.plane != SketchPlane::Xy || has_off {
        o.push_str(&format!(" on {}", plane_word(doc.plane)));
        if has_off {
            o.push_str(&format!(" offset {off}"));
        }
    }
    o.push_str(" {\n");
    for p in &doc.points {
        o.push_str(&format!("  point {} = [{}, {}]\n", p.name, fmt3(p.x), fmt3(p.y)));
    }
    for e in &doc.entities {
        let c = if e.construction { "construction " } else { "" };
        match &e.kind {
            SkEntityKind::Line { a, b } => o.push_str(&format!("  {c}line {} = {a} {b}\n", e.name)),
            SkEntityKind::Arc { center, start, end } => o.push_str(&format!("  {c}arc {} = {center} {start} {end}\n", e.name)),
            SkEntityKind::Circle { center, r } => o.push_str(&format!("  {c}circle {} = {center} {}\n", e.name, fmt3(*r))),
        }
    }
    for c in &doc.constraints {
        o.push_str(&format!("  {} {}", kind_word(c.kind), c.refs.join(" ")));
        if c.kind.is_dimension() {
            match (&c.expr, c.value) {
                (Some(e), _) if !e.trim().is_empty() => o.push_str(&format!(" = {}", e.trim())),
                (_, Some(v)) => o.push_str(&format!(" = {}", fmt3(v))),
                _ => return Err(format!("`{}` needs a value", kind_word(c.kind))),
            }
        } else if let (K::Fix, Some(e)) = (c.kind, &c.expr) {
            if !e.trim().is_empty() {
                o.push_str(&format!(" = {}", e.trim()));
            }
        }
        o.push('\n');
    }
    o.push('}');
    Ok(o)
}

pub fn write_sketch(source: &str, doc: &SketchDoc) -> Result<String, String> {
    if !is_ident(&doc.name) {
        return Err(format!("`{}` is not a valid sketch name", doc.name));
    }
    let text = print_sketch(doc)?;
    let mut diags = Vec::new();
    let items = parser::parse(source, &mut diags);
    for it in &items {
        match it {
            Item::Let { name, expr } if name.0 == doc.name => {
                return match &expr.k {
                    EK::Sketch(sk) => {
                        let Span { start, end } = sk.span;
                        Ok(format!("{}{}{}", &source[..start], text, &source[end..]))
                    }
                    _ => Err(format!("`{}` exists but is not a sketch", doc.name)),
                };
            }
            Item::Param(p) if p.name.0 == doc.name => return Err(format!("`{}` is already a param", doc.name)),
            Item::Fn(f) if f.name.0 == doc.name => return Err(format!("`{}` is already a function", doc.name)),
            _ => {}
        }
    }
    let mut out = source.trim_end().to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&format!("let {} = {}\n", doc.name, text));
    Ok(out)
}

// ---- params ----

fn param_items(source: &str) -> Vec<ParamAst> {
    let mut d = Vec::new();
    parser::parse(source, &mut d)
        .into_iter()
        .filter_map(|i| if let Item::Param(p) = i { Some(p) } else { None })
        .collect()
}

fn tokens(source: &str) -> Vec<Token> {
    lex(source, &mut Vec::new())
}

/// Identifier tokens equal to `name` that are uses (not named-argument labels or default-param names).
fn ident_uses(source: &str, name: &str) -> Vec<Span> {
    let toks = tokens(source);
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if matches!(&t.t, T::Ident(s) if s == name) {
            let prev = i.checked_sub(1).map(|j| &toks[j].t);
            let next = toks.get(i + 1).map(|t| &t.t);
            if matches!(prev, Some(T::LParen | T::Comma)) && matches!(next, Some(T::Eq)) {
                continue;
            }
            out.push(t.span);
        }
    }
    out
}

fn line_of(source: &str, pos: usize) -> usize {
    source[..pos.min(source.len())].matches('\n').count() + 1
}

pub fn add_param(source: &str, name: &str, value: &Value, kind: &ParamKind, doc: &str) -> Result<String, String> {
    if !is_ident(name) {
        return Err(format!("`{name}` is not a valid param name"));
    }
    let mut d = Vec::new();
    let items = parser::parse(source, &mut d);
    for it in &items {
        let taken = match it {
            Item::Param(p) => p.name.0 == name,
            Item::Let { name: n, .. } => n.0 == name,
            Item::Fn(f) => f.name.0 == name,
            _ => false,
        };
        if taken {
            return Err(format!("`{name}` is already defined"));
        }
    }
    let q = |s: &str| {
        let mut o = String::from("\"");
        for ch in s.chars() {
            match ch {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                c => o.push(c),
            }
        }
        o.push('"');
        o
    };
    let mut line = format!("param {name} = ");
    match (value, kind) {
        (Value::Num(n), ParamKind::Number { min, max, step }) => {
            if !n.is_finite() {
                return Err("a param needs a finite number".into());
            }
            line.push_str(&builtins::fmt_num(*n));
            if let (Some(lo), Some(hi)) = (min, max) {
                line.push_str(&format!(" [{}..{}", builtins::fmt_num(*lo), builtins::fmt_num(*hi)));
                if let Some(s) = step {
                    line.push_str(&format!(" step {}", builtins::fmt_num(*s)));
                }
                line.push(']');
            }
        }
        (Value::Bool(b), ParamKind::Bool) => line.push_str(&b.to_string()),
        (Value::Str(s), ParamKind::Text) => line.push_str(&q(s)),
        (Value::Str(s), ParamKind::Choice(cs)) => {
            if !cs.contains(s) {
                return Err(format!("`{s}` is not one of the choices"));
            }
            line.push_str(&q(s));
            line.push_str(&format!(" in [{}]", cs.iter().map(|c| q(c)).collect::<Vec<_>>().join(", ")));
        }
        _ => return Err("the value does not match the param kind".into()),
    }
    if !doc.is_empty() {
        line.push(' ');
        line.push_str(&q(doc));
    }
    // After the last param's line, else after `unit`, else at the top.
    let pos = if let Some(p) = param_items(source).last() {
        end_of_line(source, p.lit_span.end)
    } else if let Some(Item::Unit(_, s)) = items.iter().find(|i| matches!(i, Item::Unit(..))) {
        end_of_line(source, s.end)
    } else {
        0
    };
    let mut out = String::new();
    out.push_str(&source[..pos]);
    if pos > 0 && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&line);
    out.push('\n');
    out.push_str(&source[pos..]);
    Ok(out)
}

/// Index just past the newline ending the line that holds `pos` (or the end of the text).
fn end_of_line(source: &str, pos: usize) -> usize {
    match source[pos.min(source.len())..].find('\n') {
        Some(i) => pos + i + 1,
        None => source.len(),
    }
}

pub fn rename_param(source: &str, old: &str, new: &str) -> Result<String, String> {
    if !param_items(source).iter().any(|p| p.name.0 == old) {
        return Err(format!("unknown param {old}"));
    }
    if old == new {
        return Ok(source.to_string());
    }
    if !is_ident(new) {
        return Err(format!("`{new}` is not a valid param name"));
    }
    let mut d = Vec::new();
    for it in parser::parse(source, &mut d) {
        let taken = match &it {
            Item::Param(p) => p.name.0 == new,
            Item::Let { name, .. } => name.0 == new,
            Item::Fn(f) => f.name.0 == new,
            _ => false,
        };
        if taken {
            return Err(format!("`{new}` is already defined"));
        }
    }
    let mut out = source.to_string();
    for s in ident_uses(source, old).into_iter().rev() {
        out.replace_range(s.start..s.end, new);
    }
    Ok(out)
}

pub fn remove_param(source: &str, name: &str) -> Result<String, String> {
    let params = param_items(source);
    let Some(p) = params.iter().find(|p| p.name.0 == name) else {
        return Err(format!("unknown param {name}"));
    };
    let decl = p.name.1;
    let uses: Vec<Span> = ident_uses(source, name).into_iter().filter(|s| s.start != decl.start).collect();
    if !uses.is_empty() {
        let mut lines: Vec<usize> = uses.iter().map(|s| line_of(source, s.start)).collect();
        lines.dedup();
        let list: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        return Err(format!("param `{name}` is still used on line(s) {}", list.join(", ")));
    }
    let start = source[..decl.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = end_of_line(source, p.lit_span.end);
    Ok(format!("{}{}", &source[..start], &source[end..]))
}
