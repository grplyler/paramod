//! The evaluator: items in source order -> `Scene`.
use crate::ast::*;
use crate::builtins::{self, combine, fmt_num, subtract, SetOp, BUILTINS};
use crate::value::*;
use pm_core::{
    DimMode, Diagnostic, DraftStyle, DrawingSpec, Param, ParamKind, Part, Scene, SectionAxis, SheetSize, Span, Unit,
    Value, ViewKind, ViewSpec,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const STEP_LIMIT: u64 = 3_000_000;
const LIST_LIMIT: usize = 100_000;
const CALL_DEPTH: usize = 48;

pub struct Ev {
    pub unit: Unit,
    pub globals: HashMap<String, V>,
    pub fns: HashMap<String, Rc<FnAst>>,
    pub frames: Vec<Vec<HashMap<String, V>>>,
    pub diags: Vec<Diagnostic>,
    pub locations: crate::Locations,
    steps: u64,
    /// Folder `import` paths are relative to.
    pub dir: Option<PathBuf>,
    /// Files being evaluated above this one (cycle check).
    chain: Vec<PathBuf>,
    /// Param values given by the importing file.
    overrides: HashMap<String, (V, Span)>,
    imports: HashMap<String, Import>,
    import_cache: HashMap<String, V>,
    /// `mechanism` items, resolved against the finished part list at the end of the run.
    pub mechs: Vec<crate::motion::PendingMech>,
    /// `motion` blocks, resolved after the mechanisms.
    pub motions: Vec<MotionAst>,
}

/// An `import "file" as name`: the parsed file, ready to evaluate once per distinct call.
enum Import {
    Ok { file: String, path: PathBuf, source: Rc<String>, items: Rc<Vec<Item>> },
    Failed,
}

const IMPORT_DEPTH: usize = 8;

impl Ev {
    pub fn new() -> Self {
        Ev {
            unit: Unit::Mm,
            globals: HashMap::new(),
            fns: HashMap::new(),
            frames: vec![vec![]],
            diags: Vec::new(),
            locations: Default::default(),
            steps: 0,
            dir: None,
            chain: Vec::new(),
            overrides: HashMap::new(),
            imports: HashMap::new(),
            import_cache: HashMap::new(),
            mechs: Vec::new(),
            motions: Vec::new(),
        }
    }

    pub fn conv(&self, v: f64, u: Option<Unit>) -> f64 {
        match u {
            Some(u) => v * u.to_mm() / self.unit.to_mm(),
            None => v,
        }
    }

    pub(crate) fn report<T>(&mut self, r: R<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(Fail::Diag(d)) => {
                self.diags.push(d);
                None
            }
            Err(Fail::Silent) => None,
        }
    }

    fn lookup(&self, name: &str) -> Option<&V> {
        if let Some(f) = self.frames.last() {
            for sc in f.iter().rev() {
                if let Some(v) = sc.get(name) {
                    return Some(v);
                }
            }
        }
        self.globals.get(name)
    }

    pub fn push_scope(&mut self) {
        self.frames.last_mut().unwrap().push(HashMap::new());
    }
    pub fn pop_scope(&mut self) {
        self.frames.last_mut().unwrap().pop();
    }
    pub fn bind_local(&mut self, name: &str, v: V) {
        match self.frames.last_mut().unwrap().last_mut() {
            Some(sc) => {
                sc.insert(name.to_string(), v);
            }
            None => {
                self.globals.insert(name.to_string(), v);
            }
        }
    }

    pub fn eval_num(&mut self, e: &Expr, what: &str) -> R<f64> {
        let v = self.eval(e)?;
        as_num(&v, e.span, what)
    }

    pub fn eval(&mut self, e: &Expr) -> R<V> {
        self.steps += 1;
        if self.steps > STEP_LIMIT {
            return err(e.span, "evaluation is taking too long (step limit reached); is there a runaway loop?");
        }
        match &e.k {
            EK::Num(v, u) => Ok(V::Num(self.conv(*v, *u))),
            EK::Bool(b) => Ok(V::Bool(*b)),
            EK::Str(s) => Ok(V::Str(s.clone())),
            EK::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for i in items {
                    out.push(self.eval(i)?);
                }
                Ok(V::List(out))
            }
            EK::Ident(n) => match self.lookup(n) {
                Some(V::Poison) => Err(Fail::Silent),
                Some(v) => Ok(v.clone()),
                None if n == "pi" => Ok(V::Num(std::f64::consts::PI)),
                None => {
                    let mut names: Vec<String> = self.globals.keys().cloned().collect();
                    if let Some(f) = self.frames.last() {
                        for sc in f {
                            names.extend(sc.keys().cloned());
                        }
                    }
                    let hint = names
                        .iter()
                        .filter(|x| builtins_lev(n, x) <= 2)
                        .min_by_key(|x| builtins_lev(n, x))
                        .map(|x| format!(" (did you mean `{x}`?)"))
                        .unwrap_or_default();
                    err(e.span, format!("undefined name `{n}`{hint}"))
                }
            },
            EK::Neg(x) => {
                let v = self.eval(x)?;
                Ok(V::Num(-as_num(&v, x.span, "the operand of `-`")?))
            }
            EK::Not(x) => match self.eval(x)? {
                V::Bool(b) => Ok(V::Bool(!b)),
                o => err(x.span, format!("`not` needs a bool, got {}", type_name(&o))),
            },
            EK::Bin(op, l, r) => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    let a = match self.eval(l)? {
                        V::Bool(b) => b,
                        o => return err(l.span, format!("`and`/`or` need bools, got {}", type_name(&o))),
                    };
                    if (*op == BinOp::And && !a) || (*op == BinOp::Or && a) {
                        return Ok(V::Bool(a));
                    }
                    return match self.eval(r)? {
                        V::Bool(b) => Ok(V::Bool(b)),
                        o => err(r.span, format!("`and`/`or` need bools, got {}", type_name(&o))),
                    };
                }
                let a = self.eval(l)?;
                let b = self.eval(r)?;
                if let V::Solid(s) = &b {
                    let kind = match op {
                        BinOp::Add => "union",
                        BinOp::Sub => "difference",
                        BinOp::Inter => "intersection",
                        _ => "",
                    };
                    if !kind.is_empty() {
                        self.locations.record(kind, &s.shape, r.span);
                    }
                }
                binop(*op, a, b, e.span)
            }
            EK::Call(c) => self.call(c, e.span),
            EK::Index(x, i) => {
                let xs = self.eval(x)?;
                let iv = self.eval(i)?;
                let idx = as_num(&iv, i.span, "an index")?;
                let l = as_list(&xs, x.span, "the indexed value")?;
                if idx.fract() != 0.0 || idx < 0.0 || idx as usize >= l.len() {
                    return err(i.span, format!("index {} is out of range for a list of {}", fmt_num(idx), l.len()));
                }
                Ok(l[idx as usize].clone())
            }
            EK::If(c, a, b) => match self.eval(c)? {
                V::Bool(true) => self.eval(a),
                V::Bool(false) => self.eval(b),
                o => err(c.span, format!("`if` needs a bool condition, got {}", type_name(&o))),
            },
            EK::Block(lets, last) => {
                self.push_scope();
                let r = (|| {
                    for (n, _, ex) in lets {
                        let v = self.eval(ex)?;
                        self.bind_local(n, v);
                    }
                    self.eval(last)
                })();
                self.pop_scope();
                r
            }
            EK::Range(a, b, incl) => {
                let x = self.eval_num(a, "a range bound")?;
                let y = self.eval_num(b, "a range bound")?;
                let mut out = Vec::new();
                let mut k = 0.0;
                loop {
                    let v = x + k;
                    if (*incl && v > y + 1e-9) || (!*incl && v >= y - 1e-9) {
                        break;
                    }
                    if out.len() >= LIST_LIMIT {
                        return err(e.span, "range is too long");
                    }
                    out.push(V::Num(v));
                    k += 1.0;
                }
                Ok(V::List(out))
            }
            EK::Comp { var, iter, filter, body } => {
                let it = self.eval(iter)?;
                let items = as_list(&it, iter.span, "the loop source")?.clone();
                let mut out = Vec::new();
                self.push_scope();
                let r = (|| {
                    for item in items {
                        self.bind_local(var, item);
                        if let Some(f) = filter {
                            match self.eval(f)? {
                                V::Bool(true) => {}
                                V::Bool(false) => continue,
                                o => return err(f.span, format!("a filter must be a bool, got {}", type_name(&o))),
                            }
                        }
                        out.push(self.eval(body)?);
                    }
                    Ok(())
                })();
                self.pop_scope();
                r?;
                Ok(V::List(out))
            }
            EK::Sketch(sk) => self.eval_sketch(sk),
        }
    }

    fn call(&mut self, c: &Call, span: Span) -> R<V> {
        let user = self.fns.get(&c.name).cloned();
        if user.is_none() && self.imports.contains_key(&c.name) {
            return self.call_import(c, span);
        }
        if user.is_none() && !BUILTINS.contains(&c.name.as_str()) && !crate::hardware::NAMES.contains(&c.name.as_str()) {
            let names: Vec<String> = self.fns.keys().cloned().collect();
            return Err(builtins::unknown_function(&c.name, &names, c.name_span));
        }
        let mut pos = Vec::new();
        let mut named = Vec::new();
        for a in &c.args {
            let v = self.eval(&a.value)?;
            match &a.name {
                None => pos.push((v, a.value.span)),
                Some(n) => named.push((n.clone(), v, a.value.span)),
            }
        }
        if user.is_none() && !matches!(c.name.as_str(), "extrude" | "revolve") {
            for (v, _) in pos.iter_mut() {
                *v = std::mem::replace(v, V::Poison).unplaced();
            }
            for (_, v, _) in named.iter_mut() {
                *v = std::mem::replace(v, V::Poison).unplaced();
            }
        }
        let args = Args { pos, named, span: Span { start: c.name_span.start, end: span.end } };
        match user {
            Some(f) => self.call_fn(&f, args),
            None => {
                let result = builtins::call(&c.name, args)?;
                if let V::Solid(s) = &result {
                    use pm_core::Shape;
                    let op = match (&s.shape, c.name.as_str()) {
                        (Shape::Union(xs), "union" | "linear" | "polar" | "grid") => Some(("union", xs)),
                        (Shape::Diff(_, xs), "diff") => Some(("difference", xs)),
                        (Shape::Inter(xs), "inter") => Some(("intersection", xs)),
                        _ => None,
                    };
                    if let Some((op, items)) = op {
                        for shape in items {
                            self.locations.record(op, shape, c.name_span);
                        }
                    }
                }
                Ok(result)
            }
        }
    }

    fn call_fn(&mut self, f: &Rc<FnAst>, args: Args) -> R<V> {
        if self.frames.len() > CALL_DEPTH {
            return err(args.span, format!("`{}` recurses too deeply", f.name.0));
        }
        let slots: Vec<&str> = f.params.iter().map(|p| p.0.as_str()).collect();
        let span = args.span;
        let mut b = args.bind(&slots, &[])?;
        self.frames.push(vec![HashMap::new()]);
        let r = (|| {
            for (name, def) in &f.params {
                let v = match (b.take(name), def) {
                    (Some((v, _)), _) => v,
                    (None, Some(d)) => self.eval(d)?,
                    (None, None) => return err(span, format!("missing argument `{name}` for `{}`", f.name.0)),
                };
                self.bind_local(name, v);
            }
            self.eval(&f.body)
        })();
        self.frames.pop();
        r
    }

    // ---- top level ----

    pub fn run_items(&mut self, items: Vec<Item>) -> Scene {
        let mut scene = Scene::default();
        // `unit` first so numbers with suffixes convert correctly.
        let mut seen_unit = false;
        let mut first_item = true;
        for it in &items {
            if let Item::Unit(u, s) = it {
                if seen_unit {
                    self.diags.push(Diagnostic::error("`unit` may appear only once", *s));
                } else {
                    if !first_item {
                        self.diags.push(Diagnostic::warning("`unit` should be the first line of the file", *s));
                    }
                    self.unit = *u;
                    seen_unit = true;
                }
            }
            first_item = false;
        }
        scene.unit = self.unit;
        for it in items {
            match it {
                Item::Unit(..) => {}
                Item::Param(p) => self.param(&p, &mut scene),
                Item::Let { name, expr } => {
                    let r = self.eval(&expr);
                    let v = self.report(r).unwrap_or(V::Poison);
                    self.globals.insert(name.0, v);
                }
                Item::Fn(f) => {
                    self.fns.insert(f.name.0.clone(), Rc::new(f));
                }
                Item::Import { file, alias } => self.import(&file, &alias),
                Item::Assembly { name, expr } => {
                    let r = self.eval(&expr);
                    let Some(v) = self.report(r) else { continue };
                    let r = crate::asm::nodes_of(v, expr.span, "an assembly");
                    let Some(nodes) = self.report(r) else { continue };
                    if nodes.is_empty() {
                        self.diags.push(Diagnostic::error(format!("assembly \"{}\" has no components", name.0), name.1));
                        continue;
                    }
                    if scene.parts.iter().any(|p| p.path.first() == Some(&name.0)) {
                        self.diags.push(Diagnostic::warning(format!("duplicate assembly name \"{}\"", name.0), name.1));
                    }
                    crate::asm::emit(&name.0, &nodes, &mut scene.parts, &mut scene.densities);
                    self.locations.parts.resize(scene.parts.len(), expr.span);
                }
                Item::Part { name, expr } => {
                    let r = self.eval(&expr);
                    let Some(v) = self.report(r) else { continue };
                    match v {
                        V::Solid(s) => {
                            if scene.parts.iter().any(|p| p.name == name.0) {
                                self.diags.push(Diagnostic::warning(format!("duplicate part name \"{}\"", name.0), name.1));
                            }
                            scene.densities.push(s.density.unwrap_or_else(|| crate::motion::default_density(s.material.unwrap_or_default())));
                            self.locations.parts.push(expr.span);
                            scene.parts.push(Part {
                                path: vec![],
                                def: name.0.clone(),
                                name: name.0,
                                shape: s.shape,
                                color: s.color.unwrap_or_else(|| builtins::parse_color("steel").unwrap_or([0.5; 4])),
                                material: s.material.unwrap_or_default(),
                            });
                        }
                        V::Prof(_) | V::Placed(..) => self.diags.push(Diagnostic::error(
                            "a part must be a solid, but this is a 2D profile; use extrude(...) or revolve(...)",
                            expr.span,
                        )),
                        V::Node(_) => self.diags.push(Diagnostic::error(
                            "a part must be a solid, but this is a component or assembly; list it in `assembly \"name\" = [...]`",
                            expr.span,
                        )),
                        V::Poison => {}
                        o => self.diags.push(Diagnostic::error(
                            format!("a part must be a solid, got {}", type_name(&o)),
                            expr.span,
                        )),
                    }
                }
                Item::Mechanism { name, expr } => {
                    let r = self.eval(&expr);
                    let Some(v) = self.report(r) else { continue };
                    let r = crate::motion::mech_items(v, expr.span);
                    let Some(items) = self.report(r) else { continue };
                    if self.mechs.iter().any(|m| m.name.0 == name.0) {
                        self.diags.push(Diagnostic::error(format!("duplicate mechanism name \"{}\"", name.0), name.1));
                        continue;
                    }
                    self.mechs.push(crate::motion::PendingMech { name, items });
                }
                Item::Motion(m) => self.motions.push(m),
                Item::Drawing(d) => {
                    if let Some(spec) = self.drawing(&d) {
                        self.check_drawing_target(&scene, &spec.name, d.name.1);
                        scene.drawings.push(spec);
                    }
                }
            }
        }
        self.finish_motion(&mut scene);
        scene.diagnostics = std::mem::take(&mut self.diags);
        scene
    }

    pub(crate) fn param(&mut self, p: &ParamAst, scene: &mut Scene) {
        let (name, nspan) = &p.name;
        if scene.params.iter().any(|q| &q.name == name) {
            self.diags.push(Diagnostic::error(format!("duplicate param `{name}`"), *nspan));
            return;
        }
        let (value, kind) = match &p.lit {
            Lit::Num(v, u) => {
                let v = self.conv(*v, *u);
                if p.choices.is_some() {
                    self.diags.push(Diagnostic::error("a choice param needs a string default", p.lit_span));
                    return;
                }
                let kind = match &p.range {
                    Some(r) => {
                        let (min, max) = (self.conv(r.min.0, r.min.1), self.conv(r.max.0, r.max.1));
                        let step = r.step.map(|s| self.conv(s.0, s.1));
                        if min > max {
                            self.diags.push(Diagnostic::error(format!("`{name}`: range min is above max"), p.lit_span));
                        } else if v < min - 1e-9 || v > max + 1e-9 {
                            self.diags.push(Diagnostic::warning(
                                format!("`{name}` default {} is outside its range {}..{}", fmt_num(v), fmt_num(min), fmt_num(max)),
                                p.lit_span,
                            ));
                        }
                        if step.is_some_and(|s| s <= 0.0) {
                            self.diags.push(Diagnostic::error(format!("`{name}`: step must be positive"), p.lit_span));
                        }
                        ParamKind::Number { min: Some(min), max: Some(max), step }
                    }
                    None => ParamKind::Number { min: None, max: None, step: None },
                };
                (Value::Num(v), kind)
            }
            Lit::Bool(b) => (Value::Bool(*b), ParamKind::Bool),
            Lit::Str(s) => match &p.choices {
                Some(c) => {
                    if !c.contains(s) {
                        self.diags.push(Diagnostic::warning(
                            format!("`{name}` default \"{s}\" is not one of its choices"),
                            p.lit_span,
                        ));
                    }
                    (Value::Str(s.clone()), ParamKind::Choice(c.clone()))
                }
                None => (Value::Str(s.clone()), ParamKind::Text),
            },
        };
        let mut value = value;
        if let Some((ov, ospan)) = self.overrides.remove(name) {
            match (&ov, &kind) {
                (V::Num(n), ParamKind::Number { .. }) => value = Value::Num(*n),
                (V::Bool(b), ParamKind::Bool) => value = Value::Bool(*b),
                (V::Str(t), ParamKind::Choice(c)) if c.contains(t) => value = Value::Str(t.clone()),
                (V::Str(t), ParamKind::Choice(c)) => {
                    self.diags.push(Diagnostic::error(format!("`{name}` must be one of: {}", c.join(", ")), ospan));
                    let _ = t;
                }
                (V::Str(t), ParamKind::Text) => value = Value::Str(t.clone()),
                (o, _) => self.diags.push(Diagnostic::error(
                    format!("`{name}` was given {} but the param is {}", type_name(o), kind_word(&kind)),
                    ospan,
                )),
            }
        }
        let rv = match &value {
            Value::Num(n) => V::Num(*n),
            Value::Bool(b) => V::Bool(*b),
            Value::Str(s) => V::Str(s.clone()),
        };
        self.globals.insert(name.clone(), rv);
        scene.params.push(Param { name: name.clone(), value, kind, doc: p.doc.clone(), value_span: p.lit_span });
    }

    /// A drawing shows an assembly, a component or a part: warn when its name is none of them.
    /// Like the engine, a sub-assembly placed several times ("caster 1".."caster 4") is also
    /// matched by its base name ("caster").
    fn check_drawing_target(&mut self, scene: &Scene, name: &str, span: Span) {
        let base = |s: &str| -> String {
            match s.rsplit_once(' ') {
                Some((b, n)) if !b.is_empty() && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => b.to_string(),
                _ => s.to_string(),
            }
        };
        let hit = scene
            .parts
            .iter()
            .any(|p| p.name == name || p.def == name || p.path.iter().any(|a| a == name || base(a) == name));
        if !hit {
            self.diags.push(Diagnostic::warning(
                format!("drawing \"{name}\" does not match a part, component or assembly defined above it"),
                span,
            ));
        }
    }

    // ---- imports ----

    fn import(&mut self, file: &NameRef, alias: &NameRef) {
        let (f, fspan) = (&file.0, file.1);
        let fail = |ev: &mut Ev, msg: String| {
            ev.diags.push(Diagnostic::error(msg, fspan));
            ev.imports.insert(alias.0.clone(), Import::Failed);
        };
        if self.imports.contains_key(&alias.0) || self.fns.contains_key(&alias.0) || BUILTINS.contains(&alias.0.as_str()) {
            self.diags.push(Diagnostic::error(format!("`{}` is already a function; pick another name for the import", alias.0), alias.1));
            return;
        }
        let path = match &self.dir {
            Some(d) => d.join(f),
            None => PathBuf::from(f),
        };
        let canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if self.chain.contains(&canon) || self.chain.len() >= IMPORT_DEPTH {
            let mut names: Vec<String> = self.chain.iter().map(|p| short_name(p)).collect();
            names.push(short_name(&canon));
            let msg = if self.chain.contains(&canon) {
                format!("import cycle: {}", names.join(" -> "))
            } else {
                format!("imports are nested too deeply ({})", names.join(" -> "))
            };
            return fail(self, msg);
        }
        let source = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                let where_ = match &self.dir {
                    Some(d) => format!(" (looked in {})", d.display()),
                    None => " (no base folder: save the model first, or give an absolute path)".into(),
                };
                return fail(self, format!("cannot read import \"{f}\": {e}{where_}"));
            }
        };
        let mut pd = Vec::new();
        let items = crate::parser::parse(&source, &mut pd);
        let bad: Vec<String> = pd
            .iter()
            .filter(|d| d.severity == pm_core::Severity::Error)
            .map(|d| format!("line {}: {}", line_of(&source, d.span), d.message))
            .collect();
        if !bad.is_empty() {
            return fail(self, format!("import \"{f}\" does not parse ({})", bad.join("; ")));
        }
        self.imports.insert(
            alias.0.clone(),
            Import::Ok { file: f.clone(), path: canon, source: Rc::new(source), items: Rc::new(items) },
        );
    }

    fn call_import(&mut self, c: &Call, span: Span) -> R<V> {
        let (file, path, source, items) = match self.imports.get(&c.name) {
            Some(Import::Ok { file, path, source, items }) => (file.clone(), path.clone(), source.clone(), items.clone()),
            _ => return Err(Fail::Silent),
        };
        let mut over: Vec<(String, V, Span)> = Vec::new();
        for a in &c.args {
            let v = self.eval(&a.value)?;
            match &a.name {
                Some(n) => over.push((n.clone(), v.unplaced(), a.value.span)),
                None => return err(a.value.span, format!("give `{}` its params by name, e.g. {}(size = 10)", c.name, c.name)),
            }
        }
        let call_span = Span { start: c.name_span.start, end: span.end };
        let key = format!("{}|{:?}", c.name, over.iter().map(|(n, v, _)| (n, v)).collect::<Vec<_>>());
        if let Some(v) = self.import_cache.get(&key) {
            return match v {
                V::Poison => Err(Fail::Silent),
                v => Ok(v.clone()),
            };
        }
        let mut sub = Ev::new();
        sub.dir = path.parent().map(Path::to_path_buf);
        sub.chain = self.chain.clone();
        sub.chain.push(path);
        let names: Vec<String> = over.iter().map(|(n, ..)| n.clone()).collect();
        sub.overrides = over.into_iter().map(|(n, v, s)| (n, (v, s))).collect();
        let mut scene = sub.run_items((*items).clone());
        let mut failed = false;
        for d in scene.diagnostics.drain(..) {
            if d.severity == pm_core::Severity::Error {
                failed = true;
                self.diags.push(Diagnostic::error(
                    format!("in import \"{file}\" line {}: {}", line_of(&source, d.span), d.message),
                    call_span,
                ));
            }
        }
        for n in &names {
            if !scene.params.iter().any(|p| &p.name == n) {
                failed = true;
                let have: Vec<&str> = scene.params.iter().map(|p| p.name.as_str()).collect();
                self.diags.push(Diagnostic::error(
                    format!("import \"{file}\" has no param `{n}` (it has: {})", if have.is_empty() { "none".into() } else { have.join(", ") }),
                    call_span,
                ));
            }
        }
        if failed {
            self.import_cache.insert(key, V::Poison);
            return Err(Fail::Silent);
        }
        let scale = scene.unit.to_mm() / self.unit.to_mm();
        let v = V::Node(crate::asm::scene_to_node(&c.name, &scene, scale));
        self.import_cache.insert(key, v.clone());
        Ok(v)
    }

    fn drawing(&mut self, d: &DrawingAst) -> Option<DrawingSpec> {
        let mut spec = DrawingSpec {
            name: d.name.0.clone(),
            title: d.name.0.clone(),
            sheet: SheetSize::default(),
            sheet_set: false,
            scale: None,
            style: DraftStyle::default(),
            views: Vec::new(),
            notes: Vec::new(),
        };
        for item in &d.items {
            let r = self.drawing_item(&mut spec, item);
            self.report(r);
        }
        Some(spec)
    }

    fn eval_str(&mut self, e: &Expr, what: &str) -> R<String> {
        let v = self.eval(e)?;
        Ok(as_str(&v, e.span, what)?.to_string())
    }

    fn drawing_item(&mut self, spec: &mut DrawingSpec, item: &DItem) -> R<()> {
        match item {
            DItem::Title(e) => spec.title = self.eval_str(e, "the title")?,
            DItem::Note(e) => {
                let s = self.eval_str(e, "a note")?;
                spec.notes.push(s);
            }
            DItem::Sheet((n, s)) => {
                spec.sheet_set = true;
                spec.sheet = match n.as_str() {
                    "A4" => SheetSize::A4,
                    "A3" => SheetSize::A3,
                    "A2" => SheetSize::A2,
                    "A1" => SheetSize::A1,
                    "Letter" => SheetSize::Letter,
                    "Tabloid" => SheetSize::Tabloid,
                    "ArchC" => SheetSize::ArchC,
                    "ArchD" => SheetSize::ArchD,
                    o => return err(*s, format!("unknown sheet `{o}` (A4 A3 A2 A1 Letter Tabloid ArchC ArchD)")),
                }
            }
            DItem::Scale(f) => {
                if *f <= 0.0 {
                    return err(Span::default(), "drawing scale must be positive");
                }
                spec.scale = Some(*f);
            }
            DItem::Style((n, s)) => {
                spec.style = match n.as_str() {
                    "mechanical" => DraftStyle::Mechanical,
                    "architectural" => DraftStyle::Architectural,
                    o => return err(*s, format!("unknown style `{o}` (mechanical or architectural)")),
                }
            }
            DItem::View { kind: (k, ks), mods } => {
                let kind = match k.as_str() {
                    "front" => ViewKind::Front,
                    "back" => ViewKind::Back,
                    "left" => ViewKind::Left,
                    "right" => ViewKind::Right,
                    "top" | "plan" => ViewKind::Top,
                    "bottom" => ViewKind::Bottom,
                    "iso" => ViewKind::Iso,
                    o => return err(*ks, format!("unknown view `{o}` (front back left right top bottom iso)")),
                };
                let mut v = ViewSpec { kind, label: None, scale: None, hidden_lines: false, dims: DimMode::Auto };
                for m in mods {
                    match m {
                        ViewMod::Hidden => v.hidden_lines = true,
                        ViewMod::NoDims => v.dims = DimMode::None,
                        ViewMod::Label(e) => v.label = Some(self.eval_str(e, "a view label")?),
                        ViewMod::Scale(f) => v.scale = Some(*f),
                    }
                }
                spec.views.push(v);
            }
            DItem::Section { label, axis: (a, asp), offset } => {
                let axis = match a.as_str() {
                    "x" => SectionAxis::X,
                    "y" => SectionAxis::Y,
                    "z" => SectionAxis::Z,
                    o => return err(*asp, format!("section axis must be x, y or z, got `{o}`")),
                };
                let off = self.eval_num(offset, "the section offset")?;
                spec.views.push(ViewSpec {
                    kind: ViewKind::Section { label: label.0.clone(), axis, offset: off },
                    label: None,
                    scale: None,
                    hidden_lines: false,
                    dims: DimMode::Auto,
                });
            }
        }
        Ok(())
    }
}

fn kind_word(k: &ParamKind) -> &'static str {
    match k {
        ParamKind::Number { .. } => "a number",
        ParamKind::Bool => "a bool",
        ParamKind::Choice(_) => "a choice",
        ParamKind::Text => "text",
    }
}

fn short_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string())
}

fn line_of(src: &str, span: Span) -> usize {
    let upto = span.start.min(src.len());
    let upto = (0..=upto).rev().find(|i| src.is_char_boundary(*i)).unwrap_or(0);
    src[..upto].matches('\n').count() + 1
}

fn builtins_lev(a: &str, b: &str) -> usize {
    // Small edit-distance guard so unrelated names are not suggested.
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 2 {
        return 99;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            let c = usize::from(a[i - 1] != b[j - 1]);
            cur.push((prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + c));
        }
        prev = cur;
    }
    prev[b.len()]
}

fn binop(op: BinOp, a: V, b: V, span: Span) -> R<V> {
    let (a, b) = (a.unplaced(), b.unplaced());
    use BinOp::*;
    if matches!(a, V::Poison) || matches!(b, V::Poison) {
        return Err(Fail::Silent);
    }
    let sym = match op {
        Add => "+",
        Sub => "-",
        Mul => "*",
        Div => "/",
        Mod => "%",
        Pow => "^",
        Inter => "&",
        Eq => "==",
        Ne => "!=",
        Lt => "<",
        Le => "<=",
        Gt => ">",
        Ge => ">=",
        And => "and",
        Or => "or",
    };
    let bad = |a: &V, b: &V| -> R<V> {
        err(span, format!("can't apply `{sym}` to {} and {}", type_name(a), type_name(b)))
    };
    let num = |x: f64| -> R<V> {
        if x.is_finite() { Ok(V::Num(x)) } else { err(span, "the result is not a finite number") }
    };
    match op {
        Add => match (&a, &b) {
            (V::Num(x), V::Num(y)) => num(x + y),
            (V::Str(x), V::Str(y)) => Ok(V::Str(format!("{x}{y}"))),
            (V::Str(x), V::Num(y)) => Ok(V::Str(format!("{x}{}", fmt_num(*y)))),
            (V::Num(x), V::Str(y)) => Ok(V::Str(format!("{}{y}", fmt_num(*x)))),
            (V::List(x), V::List(y)) => Ok(V::List(x.iter().chain(y.iter()).cloned().collect())),
            (V::Solid(_), V::Solid(_)) | (V::Prof(_), V::Prof(_)) => combine(vec![a, b], SetOp::Union, span),
            _ => bad(&a, &b),
        },
        Sub => match (&a, &b) {
            (V::Num(x), V::Num(y)) => num(x - y),
            (V::Solid(_), V::Solid(_)) | (V::Prof(_), V::Prof(_)) => subtract(a, vec![b], span),
            _ => bad(&a, &b),
        },
        Inter => match (&a, &b) {
            (V::Solid(_), V::Solid(_)) | (V::Prof(_), V::Prof(_)) => combine(vec![a, b], SetOp::Inter, span),
            _ => bad(&a, &b),
        },
        Mul | Div | Mod | Pow => match (&a, &b) {
            (V::Num(x), V::Num(y)) => {
                if matches!(op, Div | Mod) && *y == 0.0 {
                    return err(span, "division by zero");
                }
                num(match op {
                    Mul => x * y,
                    Div => x / y,
                    Mod => x % y,
                    _ => x.powf(*y),
                })
            }
            _ => bad(&a, &b),
        },
        Lt | Le | Gt | Ge => match (&a, &b) {
            (V::Num(x), V::Num(y)) => Ok(V::Bool(match op {
                Lt => x < y,
                Le => x <= y,
                Gt => x > y,
                _ => x >= y,
            })),
            _ => bad(&a, &b),
        },
        Eq | Ne => {
            let same = match (&a, &b) {
                (V::Num(x), V::Num(y)) => (x - y).abs() < 1e-12,
                (V::Bool(x), V::Bool(y)) => x == y,
                (V::Str(x), V::Str(y)) => x == y,
                _ => return bad(&a, &b),
            };
            Ok(V::Bool(same == (op == Eq)))
        }
        And | Or => unreachable_logic(span),
    }
}

fn unreachable_logic(span: Span) -> R<V> {
    err(span, "internal error: logic operator reached binop")
}
