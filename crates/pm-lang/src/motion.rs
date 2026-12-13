//! Mechanisms and motion studies: `ground`/joint/`gear` builtins, `mechanism` resolution against
//! the built parts, `motion` blocks sampled per frame, and material default densities.
use crate::ast::*;
use crate::eval::Ev;
use crate::value::*;
use glam::DVec3;
use pm_core::{
    Body, Coupling, Diagnostic, Driver, Joint, JointKind, Load, StateLoad, Material, Mechanism, MotionStudy, Part, Scene, Span,
    StudyKind,
};
use std::collections::{BTreeSet, HashMap};

/// Samples per period in a state-load table (`load .. by .. over ..`): 0.5 degrees over 720.
pub const STATE_SAMPLES: usize = 1440;

/// kg/m^3 when a solid has no `density(..)`.
pub fn default_density(m: Material) -> f64 {
    match m {
        Material::Metal => 7850.0,
        Material::Plastic => 1200.0,
        Material::Wood => 600.0,
        Material::Glass => 2500.0,
        Material::Matte => 1000.0,
    }
}

/// One entry of a `mechanism` list, bodies still by name.
#[derive(Clone, Debug)]
pub enum MechItem {
    Ground { body: String, span: Span },
    Joint { name: String, kind: JointKind, a: String, b: String, origin: DVec3, axis: DVec3, limits: Option<(f64, f64)>, span: Span },
    Gear { name: String, driver: String, driven: String, ratio: f64, offset: f64, span: Span },
}

pub struct PendingMech {
    pub name: NameRef,
    pub items: Vec<MechItem>,
}

fn is_angular(k: JointKind) -> bool {
    matches!(k, JointKind::Revolute | JointKind::Cylindrical)
}

fn kind_name(k: JointKind) -> &'static str {
    match k {
        JointKind::Fixed => "fixed",
        JointKind::Revolute => "revolute",
        JointKind::Slider => "slider",
        JointKind::Cylindrical => "cylindrical",
        JointKind::Ball => "ball",
    }
}

fn req_name(b: &mut Bound, k: &str, what: &str) -> R<String> {
    let (v, s) = b.req(k)?;
    let t = as_str(&v, s, what)?.trim().to_string();
    if t.is_empty() {
        return err(s, format!("{what} must not be empty"));
    }
    Ok(t)
}

fn vec3(v: &V, span: Span, what: &str) -> R<DVec3> {
    let n = as_nums(v, span, what)?;
    match n.as_slice() {
        [x, y, z] if n.iter().all(|c| c.is_finite()) => Ok(DVec3::new(*x, *y, *z)),
        _ => err(span, format!("{what} must be a list of three numbers [x, y, z]")),
    }
}

pub fn call(name: &str, args: Args) -> R<V> {
    let span = args.span;
    match name {
        "ground" => {
            let mut b = args.bind(&["body"], &[])?;
            let body = req_name(&mut b, "body", "the body name")?;
            Ok(V::Mech(MechItem::Ground { body, span }))
        }
        "gear" => {
            let mut b = args.bind(&["name", "driver", "driven", "ratio", "offset"], &[])?;
            let name = req_name(&mut b, "name", "the coupling name")?;
            let driver = req_name(&mut b, "driver", "the driver joint name")?;
            let driven = req_name(&mut b, "driven", "the driven joint name")?;
            let rs = b.span_of("ratio");
            let ratio = b.req_num("ratio")?;
            if ratio == 0.0 || !ratio.is_finite() {
                return err(rs, "`ratio` must be a non-zero number");
            }
            let offset = b.num_or("offset", 0.0)?;
            Ok(V::Mech(MechItem::Gear { name, driver, driven, ratio, offset, span }))
        }
        _ => {
            let kind = match name {
                "fixed" => JointKind::Fixed,
                "revolute" => JointKind::Revolute,
                "slider" => JointKind::Slider,
                "cylindrical" => JointKind::Cylindrical,
                "ball" => JointKind::Ball,
                o => return err(span, format!("unknown function `{o}`")),
            };
            let has_axis = matches!(kind, JointKind::Revolute | JointKind::Slider | JointKind::Cylindrical);
            let slots: &[&str] =
                if has_axis { &["name", "a", "b", "at", "axis", "min", "max"] } else { &["name", "a", "b", "at"] };
            let mut b = args.bind(slots, &[])?;
            let jname = req_name(&mut b, "name", "the joint name")?;
            let a = req_name(&mut b, "a", "body `a`")?;
            let bb = req_name(&mut b, "b", "body `b`")?;
            let at_needed = matches!(kind, JointKind::Revolute | JointKind::Cylindrical | JointKind::Ball);
            let origin = match b.take("at") {
                Some((v, s)) => vec3(&v, s, "`at`")?,
                None if at_needed => {
                    return err(span, format!("{} joint \"{jname}\" needs `at = [x, y, z]`, a point on its axis", kind_name(kind)));
                }
                None => DVec3::ZERO,
            };
            let axis = if has_axis {
                match b.take("axis") {
                    Some((v, s)) => {
                        let ax = vec3(&v, s, "`axis`")?;
                        if ax.length() < 1e-9 {
                            return err(s, "`axis` must not be the zero vector");
                        }
                        ax.normalize()
                    }
                    None => return err(span, format!("{} joint \"{jname}\" needs `axis = [x, y, z]`", kind_name(kind))),
                }
            } else {
                DVec3::Z
            };
            let limits = if has_axis {
                let (ls, hs) = (b.span_of("min"), b.span_of("max"));
                match (b.num("min")?, b.num("max")?) {
                    (None, None) => None,
                    (Some(lo), Some(hi)) => {
                        if lo > hi {
                            return err(ls, format!("`min` {} is above `max` {}", crate::builtins::fmt_num(lo), crate::builtins::fmt_num(hi)));
                        }
                        let k = if is_angular(kind) { std::f64::consts::PI / 180.0 } else { 1.0 };
                        Some((lo * k, hi * k))
                    }
                    (Some(_), None) => return err(hs, "give both `min` and `max`, or neither"),
                    (None, Some(_)) => return err(ls, "give both `min` and `max`, or neither"),
                }
            } else {
                None
            };
            Ok(V::Mech(MechItem::Joint { name: jname, kind, a, b: bb, origin, axis, limits, span }))
        }
    }
}

/// Flatten a `mechanism` expression (nested lists) into its entries.
pub fn mech_items(v: V, span: Span) -> R<Vec<MechItem>> {
    fn go(v: V, span: Span, out: &mut Vec<MechItem>) -> R<()> {
        match v {
            V::Mech(m) => out.push(m),
            V::List(l) => {
                for x in l {
                    go(x, span, out)?;
                }
            }
            V::Poison => return Err(Fail::Silent),
            o => {
                return err(span, format!("a mechanism lists ground(..), joints (revolute, slider, ...) and gear(..), got {}", type_name(&o)));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    go(v, span, &mut out)?;
    Ok(out)
}

// ---- resolving body names against the parts ----

struct Resolver<'a> {
    parts: &'a [Part],
    mech: Mechanism,
    keys: HashMap<String, Option<usize>>,
    owner: Vec<Option<usize>>,
    diags: &'a mut Vec<Diagnostic>,
}

impl Resolver<'_> {
    fn address(&self, pi: usize) -> Vec<&str> {
        let p = &self.parts[pi];
        p.path.iter().map(String::as_str).chain(std::iter::once(p.name.as_str())).collect()
    }

    fn body(&mut self, key: &str, span: Span) -> Option<usize> {
        if let Some(r) = self.keys.get(key) {
            return *r;
        }
        let r = self.resolve(key, span);
        self.keys.insert(key.to_string(), r);
        r
    }

    fn resolve(&mut self, key: &str, span: Span) -> Option<usize> {
        let segs: Vec<&str> = key.split('/').collect();
        // (part, length of the matched address prefix); root-anchored first, then at any depth.
        let mut hits: Vec<(usize, usize)> = Vec::new();
        for pass in 0..2 {
            for pi in 0..self.parts.len() {
                let a = self.address(pi);
                if segs.len() > a.len() {
                    continue;
                }
                let starts: Vec<usize> = if pass == 0 { vec![0] } else { (0..=a.len() - segs.len()).collect() };
                if let Some(i) = starts.into_iter().find(|&i| a[i..i + segs.len()] == segs[..]) {
                    hits.push((pi, i + segs.len()));
                }
            }
            if !hits.is_empty() {
                break;
            }
        }
        if hits.is_empty() {
            // a component name that has exactly one instance
            let by_def: Vec<usize> = (0..self.parts.len()).filter(|&i| self.parts[i].def == key).collect();
            match by_def.len() {
                0 => {}
                1 => hits.push((by_def[0], self.address(by_def[0]).len())),
                n => {
                    let first = self.parts[by_def[0]].name.clone();
                    self.diags.push(Diagnostic::error(
                        format!("body \"{key}\" names {n} instances of one component; use an instance name such as \"{first}\""),
                        span,
                    ));
                    return None;
                }
            }
        }
        if hits.is_empty() {
            let low = key.to_lowercase();
            let mut names: BTreeSet<String> = BTreeSet::new();
            for pi in 0..self.parts.len() {
                let a = self.address(pi);
                for j in 0..a.len() {
                    names.insert(a[..=j].join("/"));
                }
            }
            let close: Vec<&String> = names
                .iter()
                .filter(|n| {
                    let l = n.to_lowercase();
                    l.contains(&low) || low.contains(&l) || n.rsplit('/').next().is_some_and(|t| t.to_lowercase().contains(&low))
                })
                .take(6)
                .collect();
            let list = if close.is_empty() {
                names.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
            } else {
                close.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            };
            let list = if list.is_empty() { "there are no parts".to_string() } else { format!("try: {list}") };
            self.diags.push(Diagnostic::error(
                format!("body \"{key}\" matches no part or assembly ({list}); mechanisms are resolved against the `assembly` and `part` items of this file"),
                span,
            ));
            return None;
        }
        let roots: BTreeSet<String> = hits.iter().map(|&(pi, l)| self.address(pi)[..l].join("/")).collect();
        if roots.len() > 1 {
            let r: Vec<String> = roots.into_iter().take(5).collect();
            self.diags.push(Diagnostic::error(
                format!("body \"{key}\" is ambiguous: it matches {}; write the full path", r.join(", ")),
                span,
            ));
            return None;
        }
        let idx = self.mech.bodies.len();
        let mut mine: Vec<usize> = hits.iter().map(|h| h.0).collect();
        mine.sort_unstable();
        mine.dedup();
        for &pi in &mine {
            if let Some(o) = self.owner[pi] {
                if o != idx {
                    self.diags.push(Diagnostic::error(
                        format!(
                            "part \"{}\" is in body \"{}\" and also in body \"{key}\"; bodies must not overlap",
                            self.parts[pi].name, self.mech.bodies[o].name
                        ),
                        span,
                    ));
                    return None;
                }
            }
        }
        for &pi in &mine {
            self.owner[pi] = Some(idx);
        }
        self.mech.bodies.push(Body { name: key.to_string(), parts: mine });
        Some(idx)
    }
}

fn resolve_mechanism(pm: &PendingMech, parts: &[Part], diags: &mut Vec<Diagnostic>) -> Mechanism {
    let mname = &pm.name.0;
    let mut rs = Resolver {
        parts,
        mech: Mechanism { name: mname.clone(), ..Default::default() },
        keys: HashMap::new(),
        owner: vec![None; parts.len()],
        diags,
    };
    let mut gears = Vec::new();
    for it in &pm.items {
        match it {
            MechItem::Ground { body, span } => {
                let Some(g) = rs.body(body, *span) else { continue };
                match rs.mech.ground {
                    Some(old) if old != g => rs.diags.push(Diagnostic::error(
                        format!("mechanism \"{mname}\" has two ground bodies (\"{}\" and \"{body}\"); there is one", rs.mech.bodies[old].name),
                        *span,
                    )),
                    _ => rs.mech.ground = Some(g),
                }
            }
            MechItem::Joint { name, kind, a, b, origin, axis, limits, span } => {
                if rs.mech.joints.iter().any(|j| &j.name == name) {
                    rs.diags.push(Diagnostic::error(format!("duplicate joint name \"{name}\" in mechanism \"{mname}\""), *span));
                    continue;
                }
                let (ia, ib) = (rs.body(a, *span), rs.body(b, *span));
                let (Some(ia), Some(ib)) = (ia, ib) else { continue };
                if ia == ib {
                    rs.diags.push(Diagnostic::error(format!("joint \"{name}\" connects \"{a}\" to itself"), *span));
                    continue;
                }
                rs.mech.joints.push(Joint { name: name.clone(), kind: *kind, a: ia, b: ib, origin: *origin, axis: *axis, limits: *limits });
            }
            MechItem::Gear { .. } => gears.push(it),
        }
    }
    for g in gears {
        let MechItem::Gear { name, driver, driven, ratio, offset, span } = g else { continue };
        if rs.mech.couplings.iter().any(|c| &c.name == name) {
            rs.diags.push(Diagnostic::error(format!("duplicate coupling name \"{name}\" in mechanism \"{mname}\""), *span));
            continue;
        }
        let find = |n: &str| rs.mech.joints.iter().position(|j| j.name == n);
        let (di, ni) = (find(driver), find(driven));
        let mut ok = true;
        for (idx, n) in [(di, driver), (ni, driven)] {
            if idx.is_none() {
                let have: Vec<&str> = rs.mech.joints.iter().map(|j| j.name.as_str()).collect();
                let msg = format!("gear \"{name}\": no joint named \"{n}\" in mechanism \"{mname}\" (joints: {})", have.join(", "));
                rs.diags.push(Diagnostic::error(msg, *span));
                ok = false;
            }
        }
        let (Some(di), Some(ni)) = (di, ni) else { continue };
        if !ok {
            continue;
        }
        if di == ni {
            rs.diags.push(Diagnostic::error(format!("gear \"{name}\" couples joint \"{driver}\" to itself"), *span));
            continue;
        }
        // Language units are degrees for rotary joints; the model is radians.
        let k = |j: usize| if is_angular(rs.mech.joints[j].kind) { 180.0 / std::f64::consts::PI } else { 1.0 };
        let (kd, kn) = (k(di), k(ni));
        rs.mech.couplings.push(Coupling { name: name.clone(), driver: di, driven: ni, ratio: ratio * kd / kn, offset: offset / kn });
    }
    // A mechanism needs a ground body; without one everything floats.
    if rs.mech.ground.is_none() && !rs.mech.joints.is_empty() {
        let mut cand: Vec<usize> = (0..rs.mech.bodies.len()).filter(|&i| !rs.mech.joints.iter().any(|j| j.b == i)).collect();
        // bodies that only appear in no joint cannot be a ground either
        cand.retain(|&i| rs.mech.joints.iter().any(|j| j.a == i));
        match cand.as_slice() {
            [g] => rs.mech.ground = Some(*g),
            _ => rs.diags.push(Diagnostic::warning(
                format!(
                    "mechanism \"{mname}\" has no ground body and none can be inferred; add ground(\"<body>\"), or the whole mechanism floats (6 extra degrees of freedom)"
                ),
                pm.name.1,
            )),
        }
    } else if rs.mech.joints.is_empty() {
        rs.diags.push(Diagnostic::warning(format!("mechanism \"{mname}\" has no joints"), pm.name.1));
    }
    rs.mech
}

impl Ev {
    pub(crate) fn finish_motion(&mut self, scene: &mut Scene) {
        let mechs = std::mem::take(&mut self.mechs);
        let motions = std::mem::take(&mut self.motions);
        for m in &mechs {
            let mech = resolve_mechanism(m, &scene.parts, &mut self.diags);
            scene.mechanisms.push(mech);
        }
        for m in &motions {
            self.motion(m, scene);
        }
    }

    fn eval_str_at(&mut self, e: &Expr, what: &str) -> Option<String> {
        let r = self.eval(e).and_then(|v| as_str(&v, e.span, what).map(str::to_string));
        self.report(r)
    }

    fn eval_f(&mut self, e: &Expr, what: &str) -> Option<f64> {
        let r = self.eval_num(e, what);
        let v = self.report(r)?;
        if v.is_finite() {
            Some(v)
        } else {
            self.diags.push(Diagnostic::error(format!("{what} must be a finite number"), e.span));
            None
        }
    }

    /// Sample `e` at every frame time with `t` bound; `None` after reporting the first problem.
    fn sample(&mut self, e: &Expr, frames: usize, fps: f64, what: &str) -> Option<Vec<f64>> {
        let mut out = Vec::with_capacity(frames);
        self.push_scope();
        let mut ok = true;
        for k in 0..frames {
            self.bind_local("t", V::Num(k as f64 / fps));
            let r = self.eval_num(e, what);
            match self.report(r) {
                Some(v) if v.is_finite() => out.push(v),
                Some(_) => {
                    self.diags.push(Diagnostic::error(format!("{what} is not a finite number at t = {:.3} s", k as f64 / fps), e.span));
                    ok = false;
                    break;
                }
                None => {
                    ok = false;
                    break;
                }
            }
        }
        self.pop_scope();
        ok.then_some(out)
    }

    /// Resolve a joint named in a motion statement; it must exist and have a value.
    fn motion_joint(&mut self, mech: &Mechanism, je: &Expr, kw: &str) -> Option<usize> {
        let jn = self.eval_str_at(je, "the joint name")?;
        let Some(ji) = mech.joints.iter().position(|j| j.name == jn) else {
            let have: Vec<&str> = mech.joints.iter().map(|j| j.name.as_str()).collect();
            self.diags.push(Diagnostic::error(
                format!("`{kw}`: mechanism \"{}\" has no joint \"{jn}\" (joints: {})", mech.name, have.join(", ")),
                je.span,
            ));
            return None;
        };
        let jk = mech.joints[ji].kind;
        if matches!(jk, JointKind::Fixed | JointKind::Ball) {
            self.diags.push(Diagnostic::error(format!("`{kw}`: a {} joint (\"{jn}\") has no axis or value", kind_name(jk)), je.span));
            return None;
        }
        Some(ji)
    }

    /// Sample `e` with `a` bound over one period `[0, period)` into `STATE_SAMPLES` evenly spaced values.
    fn sample_state(&mut self, e: &Expr, period: f64, what: &str) -> Option<Vec<f64>> {
        let mut out = Vec::with_capacity(STATE_SAMPLES);
        self.push_scope();
        let mut ok = true;
        for k in 0..STATE_SAMPLES {
            let a = k as f64 * period / STATE_SAMPLES as f64;
            self.bind_local("a", V::Num(a));
            let r = self.eval_num(e, what);
            match self.report(r) {
                Some(v) if v.is_finite() => out.push(v),
                Some(_) => {
                    self.diags.push(Diagnostic::error(format!("{what} is not a finite number at a = {a:.3}"), e.span));
                    ok = false;
                    break;
                }
                None => {
                    ok = false;
                    break;
                }
            }
        }
        self.pop_scope();
        ok.then_some(out)
    }

    fn motion(&mut self, m: &MotionAst, scene: &mut Scene) {
        let (name, nspan) = (&m.name.0, m.name.1);
        if scene.motions.iter().any(|(_, s)| &s.name == name) {
            self.diags.push(Diagnostic::error(format!("duplicate motion name \"{name}\""), nspan));
            return;
        }
        let (mut mech_ref, mut duration, mut fps, mut kind, mut gravity) = (None, None, None, None, None);
        let mut ok = true;
        macro_rules! once {
            ($slot:expr, $val:expr, $kw:expr, $s:expr) => {
                if $slot.is_some() {
                    self.diags.push(Diagnostic::error(format!("`{}` given twice in motion \"{name}\"", $kw), $s));
                    ok = false;
                } else {
                    $slot = Some($val);
                }
            };
        }
        for (ks, it) in &m.items {
            match it {
                MItem::Mechanism(e) => {
                    if let Some(s) = self.eval_str_at(e, "the mechanism name") {
                        once!(mech_ref, (s, e.span), "mechanism", *ks)
                    } else {
                        ok = false;
                    }
                }
                MItem::Duration(e) => match self.eval_f(e, "`duration`") {
                    Some(v) if (0.0..=3600.0).contains(&v) => once!(duration, v, "duration", *ks),
                    Some(_) => {
                        self.diags.push(Diagnostic::error("`duration` must be between 0 and 3600 seconds", e.span));
                        ok = false;
                    }
                    None => ok = false,
                },
                MItem::Fps(e) => match self.eval_f(e, "`fps`") {
                    Some(v) if v > 0.0 && v <= 1000.0 => once!(fps, v, "fps", *ks),
                    Some(_) => {
                        self.diags.push(Diagnostic::error("`fps` must be greater than 0 and at most 1000", e.span));
                        ok = false;
                    }
                    None => ok = false,
                },
                MItem::Kind((k, s)) => match k.as_str() {
                    "kinematic" => once!(kind, StudyKind::Kinematic, "kind", *ks),
                    "dynamic" => once!(kind, StudyKind::Dynamic, "kind", *ks),
                    o => {
                        self.diags.push(Diagnostic::error(format!("unknown study kind `{o}` (kinematic or dynamic)"), *s));
                        ok = false;
                    }
                },
                MItem::Gravity(g) => {
                    let v = match g {
                        None => Some(DVec3::ZERO),
                        Some(e) => {
                            let r = self.eval(e).and_then(|v| as_nums(&v, e.span, "`gravity`"));
                            match self.report(r) {
                                Some(n) if n.len() == 3 && n.iter().all(|x| x.is_finite()) => Some(DVec3::new(n[0], n[1], n[2])),
                                Some(_) => {
                                    self.diags.push(Diagnostic::error("`gravity` must be [x, y, z] in m/s^2, or `off`", e.span));
                                    None
                                }
                                None => None,
                            }
                        }
                    };
                    match v {
                        Some(v) => once!(gravity, v, "gravity", *ks),
                        None => ok = false,
                    }
                }
                MItem::Drive { .. } | MItem::Load { .. } | MItem::StateLoad { .. } | MItem::Brake { .. } => {}
            }
        }
        if !ok {
            return;
        }
        let mi = match &mech_ref {
            Some((n, s)) => match scene.mechanisms.iter().position(|x| &x.name == n) {
                Some(i) => i,
                None => {
                    let have: Vec<&str> = scene.mechanisms.iter().map(|x| x.name.as_str()).collect();
                    let have = if have.is_empty() { "the file has none".to_string() } else { format!("have: {}", have.join(", ")) };
                    self.diags.push(Diagnostic::error(format!("motion \"{name}\": no mechanism named \"{n}\" ({have})"), *s));
                    return;
                }
            },
            None => match scene.mechanisms.len() {
                1 => 0,
                0 => {
                    self.diags.push(Diagnostic::error(format!("motion \"{name}\" needs a mechanism, but the file defines none"), nspan));
                    return;
                }
                _ => {
                    let have: Vec<&str> = scene.mechanisms.iter().map(|x| x.name.as_str()).collect();
                    self.diags.push(Diagnostic::error(
                        format!("motion \"{name}\": name its mechanism with `mechanism \"..\"` (have: {})", have.join(", ")),
                        nspan,
                    ));
                    return;
                }
            },
        };
        let kind = kind.unwrap_or_default();
        let (duration, fps) = (duration.unwrap_or(1.0), fps.unwrap_or(30.0));
        let mut study = MotionStudy {
            name: name.clone(),
            kind,
            duration,
            fps,
            drivers: Vec::new(),
            loads: Vec::new(),
            state_loads: Vec::new(),
            gravity: gravity.unwrap_or(if kind == StudyKind::Dynamic { DVec3::new(0.0, 0.0, -9.81) } else { DVec3::ZERO }),
        };
        let frames = study.frames();
        if frames > 100_000 {
            self.diags.push(Diagnostic::error(format!("motion \"{name}\" has {frames} frames; the limit is 100000 (shorten `duration` or lower `fps`)"), nspan));
            return;
        }
        let mech = scene.mechanisms[mi].clone();
        // Which statements already set a joint, per kind: 0 drive, 1 load, 2 state load, 3 brake.
        let mut seen: Vec<(usize, u8)> = Vec::new();
        for (ks, it) in &m.items {
            let (je, ve, slot, kw, by) = match it {
                MItem::Drive { joint, value } => (joint, value, 0u8, "drive", None),
                MItem::Load { joint, value } => (joint, value, 1, "load", None),
                MItem::StateLoad { joint, by, over, value } => (joint, value, 2, "load", Some((by, over))),
                MItem::Brake { joint, value } => (joint, value, 3, "brake", None),
                _ => continue,
            };
            let Some(ji) = self.motion_joint(&mech, je, kw) else { continue };
            let jn = mech.joints[ji].name.clone();
            let jk = mech.joints[ji].kind;
            if seen.contains(&(ji, slot)) {
                let what = if slot == 2 { "`load .. by`".to_string() } else { format!("`{kw}`") };
                self.diags.push(Diagnostic::error(format!("joint \"{jn}\" has two {what} lines"), *ks));
                continue;
            }
            seen.push((ji, slot));
            match slot {
                0 | 1 => {
                    let Some(mut samples) = self.sample(ve, frames, fps, &format!("the `{kw}` value for \"{jn}\"")) else { continue };
                    if slot == 0 {
                        if mech.couplings.iter().any(|c| c.driven == ji) {
                            self.diags.push(Diagnostic::warning(format!("joint \"{jn}\" is driven by a gear and by `drive`; the study is over-constrained"), *ks));
                        }
                        if is_angular(jk) {
                            samples.iter_mut().for_each(|v| *v = v.to_radians());
                        }
                        study.drivers.push(Driver { joint: ji, samples });
                    } else {
                        study.loads.push(Load { joint: ji, samples });
                    }
                }
                2 => {
                    let (be, oe) = by.unwrap();
                    let Some(bi) = self.motion_joint(&mech, be, "load .. by") else { continue };
                    let bk = mech.joints[bi].kind;
                    let Some(period) = self.eval_f(oe, "`over`") else { continue };
                    if !(period.is_finite() && period > 0.0) {
                        self.diags.push(Diagnostic::error("`over` must be a positive period (degrees for a revolute, length for a slider)", oe.span));
                        continue;
                    }
                    let Some(table) = self.sample_state(ve, period, &format!("the `load` value for \"{jn}\"")) else { continue };
                    let period = if is_angular(bk) { period.to_radians() } else { period };
                    study.state_loads.push(StateLoad { joint: ji, by: bi, period, table });
                }
                _ => {
                    let Some(c) = self.eval_f(ve, "the `brake` coefficient") else { continue };
                    if !(c.is_finite() && c >= 0.0) {
                        self.diags.push(Diagnostic::error("the `brake` coefficient must be a number >= 0 (N·m per rad/s, or N per unit/s)", ve.span));
                        continue;
                    }
                    // pm_motion::damper convention: a state load on its own joint, period 0.
                    study.state_loads.push(StateLoad { joint: ji, by: ji, period: 0.0, table: vec![c] });
                }
            }
        }
        if kind == StudyKind::Kinematic && study.drivers.is_empty() && !mech.joints.is_empty() {
            self.diags.push(Diagnostic::warning(format!("kinematic motion \"{name}\" has no `drive`, so nothing moves"), nspan));
        }
        scene.motions.push((mech.name.clone(), study));
    }
}
