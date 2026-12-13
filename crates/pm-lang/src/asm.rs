//! Components and assemblies: `comp`, `asm`, `bbox`, `on`, placement of instances, and turning a
//! placed tree into `Part`s (shape = `Transform(placement, definition)`, `path`, `def`).
use crate::value::*;
use glam::{DAffine3, DVec3};
use pm_core::{Part, Scene, Shape, Span};
use std::collections::HashMap;
use std::rc::Rc;


/// Split off every outer `Transform`: `(placement, definition)`. Matches the engine's peel.
pub fn peel(shape: &Shape) -> (DAffine3, &Shape) {
    let (mut xf, mut s) = (DAffine3::IDENTITY, shape);
    while let Shape::Transform(m, c) = s {
        xf *= *m;
        s = c;
    }
    (xf, s)
}

/// True for a component, an assembly, or a (nested, possibly empty) list of them.
pub fn is_nodeish(v: &V) -> bool {
    match v {
        V::Node(_) => true,
        V::List(l) => l.iter().all(is_nodeish),
        _ => false,
    }
}

/// Move every instance/assembly in `v` by `m` (`is_nodeish(v)` must hold).
pub fn place(v: V, m: DAffine3) -> V {
    match v {
        V::Node(n) => V::Node(n.placed(m)),
        V::List(l) => V::List(l.into_iter().map(|x| place(x, m)).collect()),
        o => o,
    }
}

/// Flatten nested lists into nodes. Anything else is an error.
pub fn nodes_of(v: V, span: Span, what: &str) -> R<Vec<Node>> {
    let mut out = Vec::new();
    collect(v, span, what, &mut out)?;
    Ok(out)
}

fn collect(v: V, span: Span, what: &str, out: &mut Vec<Node>) -> R<()> {
    match v {
        V::Node(n) => out.push(n),
        V::List(l) => {
            for x in l {
                collect(x, span, what, out)?;
            }
        }
        V::Poison => return Err(Fail::Silent),
        V::Solid(_) => {
            return err(span, format!("{what} holds components, but this is a bare solid; wrap it: comp(\"name\", solid)"));
        }
        o => return err(span, format!("{what} holds components and assemblies, got {}", type_name(&o))),
    }
    Ok(())
}

type B3 = (DVec3, DVec3);

fn xf_bounds(t: &DAffine3, b: B3) -> B3 {
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = -lo;
    for k in 0..8 {
        let q = DVec3::new(
            if k & 1 == 0 { b.0.x } else { b.1.x },
            if k & 2 == 0 { b.0.y } else { b.1.y },
            if k & 4 == 0 { b.0.z } else { b.1.z },
        );
        let w = t.transform_point3(q);
        lo = lo.min(w);
        hi = hi.max(w);
    }
    (lo, hi)
}

fn union(a: Option<B3>, b: Option<B3>) -> Option<B3> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
        (a, None) => a,
        (None, b) => b,
    }
}

fn node_bounds(n: &Node) -> Option<B3> {
    match n {
        Node::Inst(i) => pm_sdf::bounds(&i.inner).map(|b| xf_bounds(&i.xf, b)),
        Node::Asm(a) => a.children.iter().fold(None, |acc, c| union(acc, node_bounds(c))).map(|b| xf_bounds(&a.xf, b)),
    }
}

/// Bounds of a solid, component, assembly or list of them.
pub fn bounds_of(v: &V, span: Span, what: &str) -> R<B3> {
    fn go(v: &V, acc: &mut Option<B3>, span: Span, what: &str) -> R<()> {
        match v {
            V::Solid(s) => *acc = union(*acc, pm_sdf::bounds(&s.shape)),
            V::Node(n) => *acc = union(*acc, node_bounds(n)),
            V::List(l) => {
                for x in l {
                    go(x, acc, span, what)?;
                }
            }
            V::Poison => return Err(Fail::Silent),
            o => return err(span, format!("{what} needs a solid, component or assembly, got {}", type_name(o))),
        }
        Ok(())
    }
    let mut acc = None;
    go(v, &mut acc, span, what)?;
    match acc {
        Some(b) => Ok(b),
        None => err(span, format!("{what}: there is nothing with an extent here")),
    }
}

fn vec3v(v: DVec3) -> V {
    V::List(vec![V::Num(v.x), V::Num(v.y), V::Num(v.z)])
}

/// Translate a solid, component, assembly or list of them.
fn shift(v: V, d: DVec3) -> V {
    let m = DAffine3::from_translation(d);
    match v {
        V::Solid(mut s) => {
            s.shape = crate::builtins::t3(s.shape, m);
            V::Solid(s)
        }
        V::List(l) => V::List(l.into_iter().map(|x| shift(x, d)).collect()),
        V::Node(n) => V::Node(n.placed(m)),
        o => o,
    }
}

pub fn call(name: &str, args: Args) -> R<V> {
    let span = args.span;
    match name {
        "comp" => {
            let mut b = args.bind(&["name", "solid"], &[])?;
            let (n, ns) = b.req("name")?;
            let n = as_str(&n, ns, "the component name")?.to_string();
            if n.trim().is_empty() {
                return err(ns, "a component needs a name");
            }
            let s = b.req_solid("solid")?;
            let (xf, inner) = peel(&s.shape);
            let color = s.color.unwrap_or_else(|| crate::builtins::parse_color("steel").unwrap_or([0.5; 4]));
            Ok(V::Node(Node::Inst(Inst {
                def: n,
                inner: Rc::new(inner.clone()),
                color,
                material: s.material.unwrap_or_default(),
                density: s.density,
                xf,
            })))
        }
        "asm" => {
            let mut b = args.bind(&["name", "children"], &[])?;
            let (n, ns) = b.req("name")?;
            let n = as_str(&n, ns, "the assembly name")?.to_string();
            if n.trim().is_empty() {
                return err(ns, "an assembly needs a name");
            }
            let (c, cs) = b.req("children")?;
            let children = nodes_of(c, cs, "an assembly")?;
            Ok(V::Node(Node::Asm(AsmNode { name: n, children, xf: DAffine3::IDENTITY })))
        }
        "bbox" => {
            let mut b = args.bind(&["s"], &[])?;
            let (v, s) = b.req("s")?;
            let (lo, hi) = bounds_of(&v, s, "bbox")?;
            Ok(V::List(vec![vec3v(lo), vec3v(hi), vec3v(hi - lo), vec3v((lo + hi) * 0.5)]))
        }
        "on" => {
            let mut b = args.bind(&["s", "target", "side", "offset"], &[])?;
            let (v, vs) = b.req("s")?;
            let (t, ts) = b.req("target")?;
            let side = match b.take("side") {
                Some((sv, ss)) => as_str(&sv, ss, "`side`")?.to_string(),
                None => "top".to_string(),
            };
            let off = b.num_or("offset", 0.0)?;
            let (sl, sh) = bounds_of(&v, vs, "on")?;
            let (tl, th) = bounds_of(&t, ts, "on")?;
            let (sc, tc) = ((sl + sh) * 0.5, (tl + th) * 0.5);
            // Centre on the two axes along the face, touch (plus offset) along the third.
            let mut d = tc - sc;
            match side.as_str() {
                "top" => d.z = th.z + off - sl.z,
                "bottom" => d.z = tl.z - off - sh.z,
                "right" => d.x = th.x + off - sl.x,
                "left" => d.x = tl.x - off - sh.x,
                "back" => d.y = th.y + off - sl.y,
                "front" => d.y = tl.y - off - sh.y,
                o => return err(span, format!("unknown side \"{o}\" (top bottom left right front back)")),
            }
            Ok(shift(v, d))
        }
        _ => err(span, format!("unknown function `{name}`")),
    }
}

// ---- placed tree -> parts ----

/// Turn the children of the top-level `assembly name` into parts, appended to `out`.
pub fn emit(root: &str, children: &[Node], out: &mut Vec<Part>, dens: &mut Vec<f64>) {
    emit_level(children, DAffine3::IDENTITY, &[root.to_string()], out, dens);
}

fn base_name(n: &Node) -> &str {
    match n {
        Node::Inst(i) => &i.def,
        Node::Asm(a) => &a.name,
    }
}

fn emit_level(children: &[Node], parent: DAffine3, path: &[String], out: &mut Vec<Part>, dens: &mut Vec<f64>) {
    let mut total: HashMap<&str, usize> = HashMap::new();
    for c in children {
        *total.entry(base_name(c)).or_default() += 1;
    }
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for c in children {
        let base = base_name(c);
        let k = seen.entry(base).or_default();
        *k += 1;
        let name = if total[base] > 1 { format!("{base} {k}") } else { base.to_string() };
        match c {
            Node::Inst(i) => {
                dens.push(i.density.unwrap_or_else(|| crate::motion::default_density(i.material)));
                out.push(Part {
                name,
                shape: Shape::Transform(parent * i.xf, Box::new((*i.inner).clone())),
                color: i.color,
                material: i.material,
                path: path.to_vec(),
                def: i.def.clone(),
                });
            }
            Node::Asm(a) => {
                let mut p = path.to_vec();
                p.push(name);
                emit_level(&a.children, parent * a.xf, &p, out, dens);
            }
        }
    }
}

/// An imported model as one assembly value: its plain parts and assemblies become children.
pub fn scene_to_node(alias: &str, scene: &Scene, scale: f64) -> Node {
    fn insert(children: &mut Vec<Node>, path: &[String], inst: Inst) {
        match path.split_first() {
            None => children.push(Node::Inst(inst)),
            Some((head, rest)) => {
                let at = children.iter().position(|c| matches!(c, Node::Asm(a) if &a.name == head)).unwrap_or_else(|| {
                    children.push(Node::Asm(AsmNode { name: head.clone(), children: vec![], xf: DAffine3::IDENTITY }));
                    children.len() - 1
                });
                if let Node::Asm(a) = &mut children[at] {
                    insert(&mut a.children, rest, inst);
                }
            }
        }
    }
    let mut children = Vec::new();
    for (pi, p) in scene.parts.iter().enumerate() {
        let (xf, inner) = peel(&p.shape);
        let def = if p.def.is_empty() { p.name.clone() } else { p.def.clone() };
        insert(&mut children, &p.path, Inst { def, inner: Rc::new(inner.clone()), color: p.color, material: p.material, density: scene.densities.get(pi).copied(), xf });
    }
    // A file that is just `assembly "x" = [..]`: use its children directly.
    if let [Node::Asm(a)] = children.as_slice() {
        children = a.children.clone();
    }
    let xf = if (scale - 1.0).abs() > 1e-12 { DAffine3::from_scale(DVec3::splat(scale)) } else { DAffine3::IDENTITY };
    Node::Asm(AsmNode { name: alias.to_string(), children, xf })
}
