//! Runtime values and argument binding.
use glam::DAffine3;
use pm_core::{Diagnostic, Material, Profile, Shape, Span};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Solid {
    pub shape: Shape,
    pub color: Option<[f32; 4]>,
    pub material: Option<Material>,
    /// kg/m^3 from `density(solid, d)`; `None` = the material's default.
    pub density: Option<f64>,
}

/// One placeable thing: an instance of a component, or a sub-assembly of them. `xf` places it in
/// its parent. A bare `comp(..)` value is an instance at the identity placement.
#[derive(Clone, Debug)]
pub enum Node {
    Inst(Inst),
    Asm(AsmNode),
}

/// The shared definition (`inner`, `def`, look) plus this instance's placement.
#[derive(Clone, Debug)]
pub struct Inst {
    pub def: String,
    pub inner: Rc<Shape>,
    pub color: [f32; 4],
    pub material: Material,
    pub density: Option<f64>,
    pub xf: DAffine3,
}

#[derive(Clone, Debug)]
pub struct AsmNode {
    pub name: String,
    pub children: Vec<Node>,
    pub xf: DAffine3,
}

impl Node {
    /// This node moved by `m` (applied after its current placement).
    pub fn placed(&self, m: DAffine3) -> Node {
        let mut n = self.clone();
        match &mut n {
            Node::Inst(i) => i.xf = m * i.xf,
            Node::Asm(a) => a.xf = m * a.xf,
        }
        n
    }
}

#[derive(Clone, Debug)]
pub enum V {
    Num(f64),
    Bool(bool),
    Str(String),
    List(Vec<V>),
    Solid(Solid),
    Prof(Profile),
    /// A profile from `sketch on <plane> offset <d> { }`: extrude and revolve start at its plane;
    /// every other use treats it as a plain `Prof` (the plane is dropped by `V::unplaced`).
    Placed(Profile, pm_core::SketchPlane, f64),
    /// A component instance or assembly (see `Node`).
    Node(Node),
    /// A `ground(..)`, joint or `gear(..)` entry of a `mechanism` list.
    Mech(crate::motion::MechItem),
    /// A binding whose definition failed; its error was already reported, so uses stay silent.
    Poison,
}

pub enum Fail {
    Diag(Diagnostic),
    Silent,
}

pub type R<T> = Result<T, Fail>;

impl V {
    /// Drop a sketch's plane: a placed sketch is a plain profile everywhere but extrude/revolve.
    pub fn unplaced(self) -> V {
        match self {
            V::Placed(p, ..) => V::Prof(p),
            V::List(l) => V::List(l.into_iter().map(V::unplaced).collect()),
            o => o,
        }
    }
}

pub fn err<T>(span: Span, msg: impl Into<String>) -> R<T> {
    Err(Fail::Diag(Diagnostic::error(msg, span)))
}

pub fn type_name(v: &V) -> &'static str {
    match v {
        V::Num(_) => "a number",
        V::Bool(_) => "a bool",
        V::Str(_) => "a string",
        V::List(_) => "a list",
        V::Solid(_) => "a solid",
        V::Prof(_) | V::Placed(..) => "a 2D profile",
        V::Node(Node::Inst(_)) => "a component",
        V::Node(Node::Asm(_)) => "an assembly",
        V::Mech(_) => "a joint",
        V::Poison => "an invalid value",
    }
}

pub fn as_num(v: &V, span: Span, what: &str) -> R<f64> {
    match v {
        V::Num(n) => Ok(*n),
        V::Poison => Err(Fail::Silent),
        o => err(span, format!("{what} must be a number, got {}", type_name(o))),
    }
}

pub fn as_str<'a>(v: &'a V, span: Span, what: &str) -> R<&'a str> {
    match v {
        V::Str(s) => Ok(s),
        V::Poison => Err(Fail::Silent),
        o => err(span, format!("{what} must be a string, got {}", type_name(o))),
    }
}

pub fn as_list<'a>(v: &'a V, span: Span, what: &str) -> R<&'a Vec<V>> {
    match v {
        V::List(l) => Ok(l),
        V::Poison => Err(Fail::Silent),
        o => err(span, format!("{what} must be a list, got {}", type_name(o))),
    }
}

pub fn as_nums(v: &V, span: Span, what: &str) -> R<Vec<f64>> {
    as_list(v, span, what)?.iter().map(|x| as_num(x, span, what)).collect()
}

/// Arguments of one call, evaluated, before binding to a function's parameter slots.
pub struct Args {
    pub pos: Vec<(V, Span)>,
    pub named: Vec<(String, V, Span)>,
    pub span: Span,
}

/// Arguments matched to parameter names.
pub struct Bound {
    pub m: HashMap<String, (V, Span)>,
    pub span: Span,
}

impl Args {
    /// Match arguments to `slots` (positional order). `aliases` are extra names that can only be
    /// given by name and stand in for a slot, e.g. `("d", "r")` lets `cyl(d = 6, 10)` mean r = 3.
    pub fn bind(self, slots: &[&str], aliases: &[(&str, &str)]) -> R<Bound> {
        let mut m: HashMap<String, (V, Span)> = HashMap::new();
        let mut filled: Vec<&str> = Vec::new();
        for (n, v, s) in self.named {
            let slot = if let Some(sl) = slots.iter().find(|x| **x == n) {
                Some(*sl)
            } else {
                aliases.iter().find(|(a, _)| *a == n).map(|(_, t)| *t)
            };
            let Some(slot) = slot else {
                let mut all: Vec<&str> = slots.to_vec();
                all.extend(aliases.iter().map(|(a, _)| *a));
                return err(s, format!("unknown argument `{n}` (this function takes: {})", all.join(", ")));
            };
            if m.contains_key(&n) || filled.contains(&slot) {
                return err(s, format!("argument `{n}` given twice"));
            }
            filled.push(slot);
            m.insert(n, (v, s));
        }
        let mut free = slots.iter().filter(|s| !filled.contains(s));
        for (v, s) in self.pos {
            match free.next() {
                Some(slot) => {
                    m.insert((*slot).to_string(), (v, s));
                }
                None => {
                    return err(s, format!("too many arguments (this function takes: {})", slots.join(", ")));
                }
            }
        }
        Ok(Bound { m, span: self.span })
    }
}

impl Bound {
    pub fn has(&self, k: &str) -> bool {
        self.m.contains_key(k)
    }
    pub fn span_of(&self, k: &str) -> Span {
        self.m.get(k).map(|x| x.1).unwrap_or(self.span)
    }
    pub fn take(&mut self, k: &str) -> Option<(V, Span)> {
        self.m.remove(k)
    }
    pub fn req(&mut self, k: &str) -> R<(V, Span)> {
        match self.m.remove(k) {
            Some(x) => Ok(x),
            None => err(self.span, format!("missing argument `{k}`")),
        }
    }
    pub fn num(&mut self, k: &str) -> R<Option<f64>> {
        match self.m.remove(k) {
            None => Ok(None),
            Some((v, s)) => as_num(&v, s, &format!("`{k}`")).map(Some),
        }
    }
    pub fn req_num(&mut self, k: &str) -> R<f64> {
        match self.num(k)? {
            Some(n) => Ok(n),
            None => err(self.span, format!("missing argument `{k}`")),
        }
    }
    pub fn num_or(&mut self, k: &str, d: f64) -> R<f64> {
        Ok(self.num(k)?.unwrap_or(d))
    }
    /// A number that must be > 0.
    pub fn req_pos(&mut self, k: &str) -> R<f64> {
        let s = self.span_of(k);
        let n = self.req_num(k)?;
        if n > 0.0 { Ok(n) } else { err(s, format!("`{k}` must be greater than 0, got {n}")) }
    }
    pub fn bool_or(&mut self, k: &str, d: bool) -> R<bool> {
        match self.m.remove(k) {
            None => Ok(d),
            Some((V::Bool(b), _)) => Ok(b),
            Some((V::Poison, _)) => Err(Fail::Silent),
            Some((o, s)) => err(s, format!("`{k}` must be true or false, got {}", type_name(&o))),
        }
    }
    pub fn req_solid(&mut self, k: &str) -> R<Solid> {
        let (v, s) = self.req(k)?;
        match v {
            V::Solid(x) => Ok(x),
            V::Poison => Err(Fail::Silent),
            V::Prof(_) | V::Placed(..) => err(s, format!("`{k}` must be a 3D solid, got a 2D profile (use extrude or revolve first)")),
            V::Node(_) => err(s, format!("`{k}` must be a solid, got a component or assembly (build the solid first, then wrap it with comp)")),
            o => err(s, format!("`{k}` must be a solid, got {}", type_name(&o))),
        }
    }
    /// A profile and, for a placed sketch, its plane and offset.
    pub fn req_placed(&mut self, k: &str) -> R<(Profile, Option<(pm_core::SketchPlane, f64)>)> {
        match self.m.get(k) {
            Some((V::Placed(..), _)) => match self.m.remove(k) {
                Some((V::Placed(p, pl, off), _)) => Ok((p, Some((pl, off)))),
                _ => Err(Fail::Silent),
            },
            _ => self.req_prof(k).map(|p| (p, None)),
        }
    }
    pub fn req_prof(&mut self, k: &str) -> R<Profile> {
        let (v, s) = self.req(k)?;
        match v {
            V::Prof(x) | V::Placed(x, ..) => Ok(x),
            V::Poison => Err(Fail::Silent),
            V::Solid(_) => err(s, format!("`{k}` must be a 2D profile, got a solid")),
            o => err(s, format!("`{k}` must be a 2D profile, got {}", type_name(&o))),
        }
    }
}
