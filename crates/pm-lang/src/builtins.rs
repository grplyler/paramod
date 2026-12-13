//! Builtin functions: math, solids, profiles, transforms, patterns, soft ops, looks.
use crate::value::*;
use glam::{DAffine2, DAffine3, DMat3, DVec2, DVec3};
use pm_core::{Material, Path2, Profile, Seg2, Shape, Span};

pub const BUILTINS: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "sqrt", "abs", "min", "max", "floor", "ceil", "round",
    "lerp", "clamp", "sum", "len", "str", "box", "cyl", "cone", "sphere", "torus", "extrude", "revolve", "rect",
    "circle", "polygon", "slot", "ngon", "offset", "move", "rot", "scale", "mirror", "union", "diff", "inter",
    "linear", "polar", "grid", "fillet", "shell", "blend", "color", "material", "comp", "asm", "bbox", "on",
    "density", "ground", "fixed", "revolute", "slider", "cylindrical", "ball", "gear",
];

pub fn fmt_num(v: f64) -> String {
    let r = (v * 1e9).round() / 1e9;
    if r == 0.0 { "0".to_string() } else { format!("{r}") }
}

fn lev(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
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

pub fn unknown_function(name: &str, user_fns: &[String], span: Span) -> Fail {
    let best = BUILTINS
        .iter()
        .chain(crate::hardware::NAMES)
        .map(|s| s.to_string())
        .chain(user_fns.iter().cloned())
        .map(|s| (lev(name, &s), s))
        .min_by_key(|x| x.0);
    let hint = match best {
        Some((d, s)) if d <= 2 => format!(" (did you mean `{s}`?)"),
        _ => String::new(),
    };
    Fail::Diag(pm_core::Diagnostic::error(format!("unknown function `{name}`{hint}"), span))
}

fn solid(shape: Shape) -> V {
    V::Solid(Solid { shape, color: None, material: None, density: None })
}

pub fn t3(shape: Shape, m: DAffine3) -> Shape {
    match shape {
        Shape::Transform(m0, c) => Shape::Transform(m * m0, c),
        s => Shape::Transform(m, Box::new(s)),
    }
}

pub fn t2(p: Profile, m: DAffine2) -> Profile {
    match p {
        Profile::Transform(m0, c) => Profile::Transform(m * m0, c),
        s => Profile::Transform(m, Box::new(s)),
    }
}

fn flatten(vals: Vec<V>, out: &mut Vec<V>) {
    for v in vals {
        match v {
            V::List(l) => flatten(l, out),
            o => out.push(o),
        }
    }
}

fn flat(vals: Vec<V>) -> R<Vec<V>> {
    let mut out = Vec::new();
    flatten(vals, &mut out);
    if out.iter().any(|v| matches!(v, V::Poison)) {
        return Err(Fail::Silent);
    }
    Ok(out)
}

fn merge_look(a: &mut Solid, b: &Solid) {
    if a.color.is_none() {
        a.color = b.color;
    }
    if a.material.is_none() {
        a.material = b.material;
    }
    if a.density.is_none() {
        a.density = b.density;
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum SetOp {
    Union,
    Inter,
}

/// Union or intersection of solids or of profiles. Nested lists are flattened.
pub fn combine(vals: Vec<V>, op: SetOp, span: Span) -> R<V> {
    let vals = flat(vals)?;
    let word = if op == SetOp::Union { "union" } else { "inter" };
    if vals.is_empty() {
        return err(span, format!("{word} of an empty list"));
    }
    if vals.iter().all(|v| matches!(v, V::Solid(_))) {
        let mut look = Solid { shape: Shape::Union(vec![]), color: None, material: None, density: None };
        let mut shapes = Vec::new();
        for v in vals {
            if let V::Solid(s) = v {
                merge_look(&mut look, &s);
                match (op, s.shape) {
                    (SetOp::Union, Shape::Union(c)) => shapes.extend(c),
                    (SetOp::Inter, Shape::Inter(c)) => shapes.extend(c),
                    (_, o) => shapes.push(o),
                }
            }
        }
        look.shape = if shapes.len() == 1 {
            shapes.pop().unwrap()
        } else if op == SetOp::Union {
            Shape::Union(shapes)
        } else {
            Shape::Inter(shapes)
        };
        Ok(V::Solid(look))
    } else if vals.iter().all(|v| matches!(v, V::Prof(_))) {
        let mut ps = Vec::new();
        for v in vals {
            if let V::Prof(p) = v {
                match (op, p) {
                    (SetOp::Union, Profile::Union(c)) => ps.extend(c),
                    (SetOp::Inter, Profile::Inter(c)) => ps.extend(c),
                    (_, o) => ps.push(o),
                }
            }
        }
        Ok(V::Prof(if ps.len() == 1 {
            ps.pop().unwrap()
        } else if op == SetOp::Union {
            Profile::Union(ps)
        } else {
            Profile::Inter(ps)
        }))
    } else {
        err(span, format!("{word} needs all solids or all 2D profiles, not a mix"))
    }
}

pub fn subtract(a: V, rest: Vec<V>, span: Span) -> R<V> {
    let rest = flat(rest)?;
    match a {
        V::Solid(mut s) => {
            let mut cs = Vec::new();
            for v in rest {
                match v {
                    V::Solid(c) => cs.push(c.shape),
                    o => return err(span, format!("can't subtract {} from a solid", type_name(&o))),
                }
            }
            if cs.is_empty() {
                return Ok(V::Solid(s));
            }
            s.shape = match s.shape {
                Shape::Diff(base, mut c0) => {
                    c0.extend(cs);
                    Shape::Diff(base, c0)
                }
                o => Shape::Diff(Box::new(o), cs),
            };
            Ok(V::Solid(s))
        }
        V::Prof(p) => {
            let mut cs = Vec::new();
            for v in rest {
                match v {
                    V::Prof(c) => cs.push(c),
                    o => return err(span, format!("can't subtract {} from a 2D profile", type_name(&o))),
                }
            }
            if cs.is_empty() {
                return Ok(V::Prof(p));
            }
            Ok(V::Prof(match p {
                Profile::Diff(base, mut c0) => {
                    c0.extend(cs);
                    Profile::Diff(base, c0)
                }
                o => Profile::Diff(Box::new(o), cs),
            }))
        }
        V::Poison => Err(Fail::Silent),
        o => err(span, format!("can't subtract from {}", type_name(&o))),
    }
}

fn finite(x: f64, span: Span) -> R<V> {
    if x.is_finite() { Ok(V::Num(x)) } else { err(span, "the result is not a finite number (domain error)") }
}

fn m1(args: Args, f: impl Fn(f64) -> f64) -> R<V> {
    let span = args.span;
    let mut b = args.bind(&["x"], &[])?;
    let x = b.req_num("x")?;
    finite(f(x), span)
}

fn vec3(v: &V, span: Span, what: &str) -> R<DVec3> {
    let n = as_nums(v, span, what)?;
    match n.as_slice() {
        [x, y, z] => Ok(DVec3::new(*x, *y, *z)),
        [x, y] => Ok(DVec3::new(*x, *y, 0.0)),
        _ => err(span, format!("{what} must be a list of 2 or 3 numbers")),
    }
}

fn points2(v: &V, span: Span) -> R<Vec<DVec2>> {
    let l = as_list(v, span, "points")?;
    let mut out = Vec::new();
    for p in l {
        let n = as_nums(p, span, "a point")?;
        match n.as_slice() {
            [x, y] => out.push(DVec2::new(*x, *y)),
            _ => return err(span, "each point must be [x, y]"),
        }
    }
    Ok(out)
}

fn axis_of(v: &V, span: Span) -> R<DVec3> {
    match v {
        V::Str(s) => match s.as_str() {
            "x" | "X" => Ok(DVec3::X),
            "y" | "Y" => Ok(DVec3::Y),
            "z" | "Z" => Ok(DVec3::Z),
            o => err(span, format!("axis must be \"x\", \"y\", \"z\" or a vector, got \"{o}\"")),
        },
        V::List(_) => {
            let a = vec3(v, span, "axis")?;
            if a.length() < 1e-12 { err(span, "axis vector is zero") } else { Ok(a.normalize()) }
        }
        V::Poison => Err(Fail::Silent),
        o => err(span, format!("axis must be \"x\", \"y\", \"z\" or a vector, got {}", type_name(o))),
    }
}

fn rot_xyz(x: f64, y: f64, z: f64) -> DAffine3 {
    DAffine3::from_rotation_z(z.to_radians())
        * DAffine3::from_rotation_y(y.to_radians())
        * DAffine3::from_rotation_x(x.to_radians())
}

fn transform(v: V, m3: DAffine3, m2: Option<DAffine2>, span: Span, what: &str) -> R<V> {
    if crate::asm::is_nodeish(&v) {
        return Ok(crate::asm::place(v, m3));
    }
    match v {
        V::Solid(mut s) => {
            s.shape = t3(s.shape, m3);
            Ok(V::Solid(s))
        }
        V::Prof(p) => match m2 {
            Some(m) => Ok(V::Prof(t2(p, m))),
            None => err(span, format!("{what} does not apply to a 2D profile like this")),
        },
        V::Poison => Err(Fail::Silent),
        o => err(span, format!("{what} needs a solid or profile, got {}", type_name(&o))),
    }
}

fn copies(v: V, mats: Vec<(DAffine3, DAffine2)>, span: Span) -> R<V> {
    if crate::asm::is_nodeish(&v) {
        // Instances, not a union: every copy shares the definition.
        let items: Vec<V> = mats.iter().map(|(m, _)| crate::asm::place(v.clone(), *m)).collect();
        return Ok(V::List(items));
    }
    match v {
        V::Solid(s) => {
            let shapes: Vec<Shape> = mats.iter().map(|(m, _)| t3(s.shape.clone(), *m)).collect();
            let shape = if shapes.len() == 1 { shapes.into_iter().next().unwrap() } else { Shape::Union(shapes) };
            Ok(V::Solid(Solid { shape, ..s }))
        }
        V::Prof(p) => {
            let ps: Vec<Profile> = mats.iter().map(|(_, m)| t2(p.clone(), *m)).collect();
            Ok(V::Prof(if ps.len() == 1 { ps.into_iter().next().unwrap() } else { Profile::Union(ps) }))
        }
        V::Poison => Err(Fail::Silent),
        o => err(span, format!("a pattern needs a solid or profile, got {}", type_name(&o))),
    }
}

fn count(b: &mut Bound, k: &str) -> R<usize> {
    let s = b.span_of(k);
    let n = b.req_num(k)?;
    if n.fract() != 0.0 || !(1.0..=10_000.0).contains(&n) {
        return err(s, format!("`{k}` must be a whole number from 1 to 10000, got {}", fmt_num(n)));
    }
    Ok(n as usize)
}

pub fn parse_color(s: &str) -> Option<[f32; 4]> {
    let hex = if let Some(h) = s.strip_prefix('#') {
        h.to_string()
    } else {
        let h = match s.to_ascii_lowercase().as_str() {
            "black" => "000000",
            "white" => "ffffff",
            "red" => "e03131",
            "green" => "2f9e44",
            "blue" => "1c7ed6",
            "yellow" => "fcc419",
            "cyan" => "15aabf",
            "magenta" => "d6336c",
            "gray" | "grey" => "868e96",
            "lightgray" | "lightgrey" => "ced4da",
            "darkgray" | "darkgrey" => "495057",
            "silver" => "c0c4cc",
            "steel" => "b8bec9",
            "orange" => "f76707",
            "brown" => "8b5a2b",
            "pink" => "f783ac",
            "purple" => "7048e8",
            "teal" => "12b886",
            "navy" => "1b2a6b",
            "maroon" => "7a1f2b",
            "olive" => "808000",
            "lime" => "82c91e",
            "gold" => "d4a017",
            "beige" => "e8dcc0",
            "tan" => "d2b48c",
            "ivory" => "f8f4e6",
            "khaki" => "c3b091",
            "salmon" => "fa8072",
            "coral" => "ff7f50",
            "crimson" => "c2255c",
            "indigo" => "4b0082",
            "violet" => "9775fa",
            "skyblue" => "74c0fc",
            "steelblue" => "4682b4",
            "slategray" | "slategrey" => "708090",
            "darkgreen" => "1b5e20",
            "darkred" => "8b0000",
            "wood" => "b5895a",
            _ => return None,
        };
        h.to_string()
    };
    let h: Vec<u8> = hex.bytes().collect();
    if !h.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let d = |i: usize| -> f32 { (u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0) as f32) / 255.0 };
    let (r, g, b, a) = match h.len() {
        3 | 4 => {
            let e = |i: usize| -> f32 {
                (u8::from_str_radix(&hex[i..i + 1], 16).unwrap_or(0) as f32 * 17.0) / 255.0
            };
            (e(0), e(1), e(2), if h.len() == 4 { e(3) } else { 1.0 })
        }
        6 => (d(0), d(2), d(4), 1.0),
        8 => (d(0), d(2), d(4), d(6)),
        _ => return None,
    };
    Some([lin(r), lin(g), lin(b), a])
}

fn lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub fn call(name: &str, args: Args) -> R<V> {
    let span = args.span;
    match name {
        "sin" => m1(args, |x| x.to_radians().sin()),
        "cos" => m1(args, |x| x.to_radians().cos()),
        "tan" => m1(args, |x| x.to_radians().tan()),
        "asin" => m1(args, |x| x.asin().to_degrees()),
        "acos" => m1(args, |x| x.acos().to_degrees()),
        "atan" => m1(args, |x| x.atan().to_degrees()),
        "sqrt" => m1(args, f64::sqrt),
        "abs" => m1(args, f64::abs),
        "floor" => m1(args, f64::floor),
        "ceil" => m1(args, f64::ceil),
        "round" => m1(args, f64::round),
        "atan2" => {
            let mut b = args.bind(&["y", "x"], &[])?;
            let (y, x) = (b.req_num("y")?, b.req_num("x")?);
            finite(y.atan2(x).to_degrees(), span)
        }
        "min" | "max" => {
            if !args.named.is_empty() {
                return err(span, format!("{name} takes numbers or one list, not named arguments"));
            }
            let mut nums = Vec::new();
            for (v, s) in &args.pos {
                match v {
                    V::List(_) => nums.extend(as_nums(v, *s, "the list")?),
                    o => nums.push(as_num(o, *s, "an argument")?),
                }
            }
            if nums.is_empty() {
                return err(span, format!("{name} of nothing"));
            }
            let f = if name == "min" { f64::min } else { f64::max };
            Ok(V::Num(nums.iter().copied().reduce(f).unwrap_or(0.0)))
        }
        "sum" => {
            let mut b = args.bind(&["list"], &[])?;
            let (v, s) = b.req("list")?;
            Ok(V::Num(as_nums(&v, s, "`list`")?.iter().sum()))
        }
        "len" => {
            let mut b = args.bind(&["x"], &[])?;
            let (v, s) = b.req("x")?;
            match v {
                V::List(l) => Ok(V::Num(l.len() as f64)),
                V::Str(t) => Ok(V::Num(t.chars().count() as f64)),
                V::Poison => Err(Fail::Silent),
                o => err(s, format!("len needs a list or string, got {}", type_name(&o))),
            }
        }
        "str" => {
            let mut b = args.bind(&["x"], &[])?;
            let (v, s) = b.req("x")?;
            match v {
                V::Num(n) => Ok(V::Str(fmt_num(n))),
                V::Bool(x) => Ok(V::Str(x.to_string())),
                V::Str(t) => Ok(V::Str(t)),
                V::Poison => Err(Fail::Silent),
                o => err(s, format!("str needs a number, bool or string, got {}", type_name(&o))),
            }
        }
        "lerp" => {
            let mut b = args.bind(&["a", "b", "t"], &[])?;
            let (a, bb, t) = (b.req_num("a")?, b.req_num("b")?, b.req_num("t")?);
            finite(a + (bb - a) * t, span)
        }
        "clamp" => {
            let mut b = args.bind(&["x", "lo", "hi"], &[])?;
            let (x, lo, hi) = (b.req_num("x")?, b.req_num("lo")?, b.req_num("hi")?);
            if lo > hi {
                return err(span, "clamp: lo is greater than hi");
            }
            Ok(V::Num(x.clamp(lo, hi)))
        }

        name if crate::hardware::NAMES.contains(&name) => crate::hardware::call(name, args).map(solid),
        // ---- solids ----
        "box" => {
            let mut b = args.bind(&["x", "y", "z", "center"], &[])?;
            let (x, y, z) = (b.req_pos("x")?, b.req_pos("y")?, b.req_pos("z")?);
            let center = b.bool_or("center", false)?;
            let half = DVec3::new(x, y, z) / 2.0;
            let s = Shape::Box { half };
            Ok(solid(if center { s } else { t3(s, DAffine3::from_translation(half)) }))
        }
        "cyl" => {
            let mut b = args.bind(&["r", "h", "center"], &[("d", "r")])?;
            let r = radius(&mut b, "r", "d")?;
            let h = b.req_pos("h")?;
            let center = b.bool_or("center", false)?;
            let s = Shape::Cone { r1: r, r2: r, h };
            Ok(solid(if center { t3(s, DAffine3::from_translation(DVec3::new(0.0, 0.0, -h / 2.0))) } else { s }))
        }
        "cone" => {
            let mut b = args.bind(&["r1", "r2", "h", "center"], &[])?;
            let (r1, r2) = (b.req_num("r1")?, b.req_num("r2")?);
            let h = b.req_pos("h")?;
            if r1 < 0.0 || r2 < 0.0 || (r1 == 0.0 && r2 == 0.0) {
                return err(span, "cone radii must be >= 0 and not both 0");
            }
            let center = b.bool_or("center", false)?;
            let s = Shape::Cone { r1, r2, h };
            Ok(solid(if center { t3(s, DAffine3::from_translation(DVec3::new(0.0, 0.0, -h / 2.0))) } else { s }))
        }
        "sphere" => {
            let mut b = args.bind(&["r"], &[("d", "r")])?;
            Ok(solid(Shape::Sphere { r: radius(&mut b, "r", "d")? }))
        }
        "torus" => {
            let mut b = args.bind(&["R", "r"], &[])?;
            let (big, small) = (b.req_pos("R")?, b.req_pos("r")?);
            Ok(solid(Shape::Torus { major: big, minor: small }))
        }
        "extrude" => {
            let mut b = args.bind(&["profile", "h", "twist", "scale", "sym"], &[])?;
            let (profile, placed) = b.req_placed("profile")?;
            let h_span = b.span_of("h");
            let h = b.req_num("h")?;
            if !h.is_finite() || h == 0.0 {
                return err(h_span, format!("`h` must not be 0, got {}", fmt_num(h)));
            }
            let twist = b.num_or("twist", 0.0)?.to_radians();
            let sc_span = b.span_of("scale");
            let scale = b.num_or("scale", 1.0)?;
            if scale <= 0.0 {
                return err(sc_span, "extrude scale must be greater than 0");
            }
            let sym = b.bool_or("sym", false)?;
            // Negative h goes the other way (a sketch extrudes down its normal).
            let mut shape = Shape::Extrude { profile, h: h.abs(), twist, scale };
            let z0 = if sym { -h.abs() / 2.0 } else if h < 0.0 { -h.abs() } else { 0.0 };
            if z0 != 0.0 {
                shape = t3(shape, DAffine3::from_translation(DVec3::new(0.0, 0.0, z0)));
            }
            if let Some((plane, off)) = placed {
                shape = t3(shape, plane_frame(plane, off));
            }
            Ok(solid(shape))
        }
        "revolve" => {
            let mut b = args.bind(&["profile", "angle"], &[])?;
            let (profile, placed) = b.req_placed("profile")?;
            let a_span = b.span_of("angle");
            let angle = b.num_or("angle", 360.0)?;
            if !(angle > 0.0 && angle <= 360.0) {
                return err(a_span, "revolve angle must be in (0, 360] degrees");
            }
            let mut shape = Shape::Revolve { profile, angle: angle.to_radians() };
            if let Some((plane, off)) = placed {
                // A revolve profile reads as (radius, z): u is the radius, v the axis.
                let (u, v, n) = plane_axes(plane);
                let m = DMat3::from_cols(u, -n, v);
                let f = DAffine3 { matrix3: m, translation: n * off };
                shape = t3(shape, f);
            }
            Ok(solid(shape))
        }

        // ---- profiles ----
        "rect" => {
            let mut b = args.bind(&["w", "h", "center", "r"], &[])?;
            let (w, h) = (b.req_pos("w")?, b.req_pos("h")?);
            let center = b.bool_or("center", false)?;
            let r = b.num_or("r", 0.0)?;
            if r < 0.0 {
                return err(span, "corner radius r must be >= 0");
            }
            let half = DVec2::new(w, h) / 2.0;
            let p = Profile::Rect { half, radius: r.min(half.x.min(half.y)) };
            Ok(V::Prof(if center { p } else { t2(p, DAffine2::from_translation(half)) }))
        }
        "circle" => {
            let mut b = args.bind(&["r"], &[("d", "r")])?;
            Ok(V::Prof(Profile::Circle { r: radius(&mut b, "r", "d")? }))
        }
        "polygon" => {
            let mut b = args.bind(&["points"], &[])?;
            let (v, s) = b.req("points")?;
            let pts = points2(&v, s)?;
            if pts.len() < 3 {
                return err(s, "a polygon needs at least 3 points");
            }
            Ok(V::Prof(Profile::Polygon(pts)))
        }
        "ngon" => {
            let mut b = args.bind(&["n", "r"], &[])?;
            let n = count(&mut b, "n")?;
            if n < 3 {
                return err(span, "ngon needs n >= 3");
            }
            let r = b.req_pos("r")?;
            let pts = (0..n)
                .map(|k| {
                    let a = std::f64::consts::TAU * k as f64 / n as f64;
                    DVec2::new(r * a.cos(), r * a.sin())
                })
                .collect();
            Ok(V::Prof(Profile::Polygon(pts)))
        }
        "slot" => {
            let mut b = args.bind(&["length", "width"], &[])?;
            let (l, w) = (b.req_pos("length")?, b.req_pos("width")?);
            let r = w / 2.0;
            if l <= w {
                return Ok(V::Prof(Profile::Circle { r }));
            }
            let c = l / 2.0 - r;
            Ok(V::Prof(Profile::Path(Path2 {
                start: DVec2::new(-c, -r),
                segs: vec![
                    Seg2::Line { to: DVec2::new(c, -r) },
                    Seg2::Arc { to: DVec2::new(c, r), center: DVec2::new(c, 0.0), ccw: true },
                    Seg2::Line { to: DVec2::new(-c, r) },
                    Seg2::Arc { to: DVec2::new(-c, -r), center: DVec2::new(-c, 0.0), ccw: true },
                ],
            })))
        }

        // ---- combinators ----
        "union" | "inter" => {
            let mut b = args.bind(&["items"], &[])?;
            let (v, s) = b.req("items")?;
            let l = as_list(&v, s, "`items`")?.clone();
            combine(l, if name == "union" { SetOp::Union } else { SetOp::Inter }, s)
        }
        "diff" => {
            let mut b = args.bind(&["a", "items"], &[])?;
            let (a, _) = b.req("a")?;
            let (v, s) = b.req("items")?;
            let l = match v {
                V::List(l) => l,
                o => vec![o],
            };
            let _ = s;
            subtract(a, l, span)
        }
        "offset" => {
            let mut b = args.bind(&["s", "d"], &[])?;
            let (v, s) = b.req("s")?;
            let d = b.req_num("d")?;
            match v {
                V::Solid(mut so) => {
                    so.shape = Shape::Offset { d, child: Box::new(so.shape) };
                    Ok(V::Solid(so))
                }
                V::Prof(p) => Ok(V::Prof(Profile::Offset(Box::new(p), d))),
                V::Poison => Err(Fail::Silent),
                o => err(s, format!("offset needs a solid or profile, got {}", type_name(&o))),
            }
        }
        "fillet" | "shell" => {
            let key = if name == "fillet" { "r" } else { "t" };
            let mut b = args.bind(&["s", key], &[])?;
            let mut s = b.req_solid("s")?;
            let v = b.req_pos(key)?;
            s.shape = if name == "fillet" {
                Shape::Fillet { r: v, child: Box::new(s.shape) }
            } else {
                Shape::Shell { t: v, child: Box::new(s.shape) }
            };
            Ok(V::Solid(s))
        }
        "blend" => {
            let mut b = args.bind(&["a", "b", "k"], &[])?;
            let (mut a, bb) = (b.req_solid("a")?, b.req_solid("b")?);
            let k = b.req_pos("k")?;
            merge_look(&mut a, &bb);
            a.shape = Shape::Blend { k, children: vec![a.shape, bb.shape] };
            Ok(V::Solid(a))
        }

        // ---- transforms ----
        "move" => {
            let mut b = args.bind(&["s", "x", "y", "z"], &[])?;
            let (s, _) = b.req("s")?;
            let d = match b.take("x") {
                Some((l @ V::List(_), sp)) => {
                    if b.has("y") || b.has("z") {
                        return err(sp, "give move either one vector or x, y, z");
                    }
                    vec3(&l, sp, "the offset")?
                }
                Some((v, sp)) => DVec3::new(
                    as_num(&v, sp, "`x`")?,
                    b.num_or("y", 0.0)?,
                    b.num_or("z", 0.0)?,
                ),
                None => DVec3::new(0.0, b.num_or("y", 0.0)?, b.num_or("z", 0.0)?),
            };
            if matches!(s, V::Prof(_)) && d.z != 0.0 {
                return err(span, "a 2D profile can't move in z; extrude it first");
            }
            transform(s, DAffine3::from_translation(d), Some(DAffine2::from_translation(d.truncate())), span, "move")
        }
        "rot" => {
            let mut b = args.bind(&["s", "x", "y", "z", "axis", "a"], &[])?;
            let (s, _) = b.req("s")?;
            if matches!(s, V::Prof(_)) {
                let angle = if let Some(a) = b.num("a")? {
                    a
                } else {
                    let x = b.num_or("x", 0.0)?;
                    let (y, z) = (b.num("y")?, b.num("z")?);
                    if y.is_none() && z.is_none() {
                        x
                    } else if x == 0.0 && y.unwrap_or(0.0) == 0.0 {
                        z.unwrap_or(0.0)
                    } else {
                        return err(span, "a 2D profile can only rotate about z: rot(p, angle)");
                    }
                };
                return transform(s, DAffine3::IDENTITY, Some(DAffine2::from_angle(angle.to_radians())), span, "rot");
            }
            let m = if b.has("axis") || b.has("a") {
                let axis = match b.take("axis") {
                    Some((v, sp)) => axis_of(&v, sp)?,
                    None => DVec3::Z,
                };
                DAffine3::from_axis_angle(axis, b.req_num("a")?.to_radians())
            } else {
                rot_xyz(b.num_or("x", 0.0)?, b.num_or("y", 0.0)?, b.num_or("z", 0.0)?)
            };
            transform(s, m, None, span, "rot")
        }
        "scale" => {
            let mut b = args.bind(&["s", "x", "y", "z"], &[])?;
            let (s, _) = b.req("s")?;
            let (x, sx) = b.req("x")?;
            let (kx, ky, kz) = match &x {
                V::List(_) => {
                    let v = vec3(&x, sx, "the scale")?;
                    (v.x, v.y, v.z)
                }
                _ => {
                    let kx = as_num(&x, sx, "`x`")?;
                    match (b.num("y")?, b.num("z")?) {
                        (None, None) => (kx, kx, kx),
                        (y, z) => (kx, y.unwrap_or(1.0), z.unwrap_or(1.0)),
                    }
                }
            };
            if kx == 0.0 || ky == 0.0 || kz == 0.0 {
                return err(span, "scale factors must not be 0");
            }
            transform(
                s,
                DAffine3::from_scale(DVec3::new(kx, ky, kz)),
                Some(DAffine2::from_scale(DVec2::new(kx, ky))),
                span,
                "scale",
            )
        }
        "mirror" => {
            let mut b = args.bind(&["s", "axis"], &[])?;
            let (s, _) = b.req("s")?;
            let (a, sa) = b.req("axis")?;
            let axis = axis_of(&a, sa)?;
            // Flip across the plane through the origin whose normal is `axis`.
            let m3 = DAffine3::from_mat3(glam::DMat3::IDENTITY - 2.0 * glam::DMat3::from_cols(axis * axis.x, axis * axis.y, axis * axis.z));
            let m2 = if axis.z.abs() > 0.5 {
                None
            } else {
                let n = DVec2::new(axis.x, axis.y).normalize();
                Some(DAffine2::from_mat2(glam::DMat2::IDENTITY - 2.0 * glam::DMat2::from_cols(n * n.x, n * n.y)))
            };
            transform(s, m3, m2, span, "mirror")
        }

        // ---- patterns ----
        "linear" => {
            let mut b = args.bind(&["s", "n", "d"], &[])?;
            let (s, _) = b.req("s")?;
            let n = count(&mut b, "n")?;
            let (dv, ds) = b.req("d")?;
            let d = vec3(&dv, ds, "`d`")?;
            let mats = (0..n)
                .map(|k| {
                    let t = d * k as f64;
                    (DAffine3::from_translation(t), DAffine2::from_translation(t.truncate()))
                })
                .collect();
            copies(s, mats, span)
        }
        "polar" => {
            let mut b = args.bind(&["s", "n", "axis", "angle"], &[])?;
            let (s, _) = b.req("s")?;
            let n = count(&mut b, "n")?;
            let axis = match b.take("axis") {
                Some((v, sp)) => axis_of(&v, sp)?,
                None => DVec3::Z,
            };
            let angle = b.num_or("angle", 360.0)?;
            if matches!(s, V::Prof(_)) && (axis - DVec3::Z).length() > 1e-9 {
                return err(span, "a 2D profile can only be patterned about z");
            }
            let step = if angle.abs() >= 360.0 - 1e-9 || n == 1 { angle / n as f64 } else { angle / (n - 1) as f64 };
            let mats = (0..n)
                .map(|k| {
                    let a = (step * k as f64).to_radians();
                    (DAffine3::from_axis_angle(axis, a), DAffine2::from_angle(a))
                })
                .collect();
            copies(s, mats, span)
        }
        "grid" => {
            let mut b = args.bind(&["s", "nx", "ny", "dx", "dy"], &[])?;
            let (s, _) = b.req("s")?;
            let nx = count(&mut b, "nx")?;
            let ny = count(&mut b, "ny")?;
            if nx * ny > 10_000 {
                return err(span, "grid is limited to 10000 copies");
            }
            let (dx, dy) = (b.req_num("dx")?, b.req_num("dy")?);
            let mut mats = Vec::new();
            for j in 0..ny {
                for i in 0..nx {
                    let t = DVec3::new(dx * i as f64, dy * j as f64, 0.0);
                    mats.push((DAffine3::from_translation(t), DAffine2::from_translation(t.truncate())));
                }
            }
            copies(s, mats, span)
        }

        // ---- looks ----
        "color" => {
            let mut b = args.bind(&["s", "c"], &[])?;
            let mut s = b.req_solid("s")?;
            let (c, sc) = b.req("c")?;
            s.color = Some(match &c {
                V::Str(t) => match parse_color(t) {
                    Some(c) => c,
                    None => {
                        return err(sc, format!("unknown color \"{t}\" (use \"#rrggbb\" or a name like \"red\")"));
                    }
                },
                V::List(_) => {
                    let n = as_nums(&c, sc, "the color")?;
                    match n.as_slice() {
                        [r, g, bl] => [lin(*r as f32), lin(*g as f32), lin(*bl as f32), 1.0],
                        [r, g, bl, a] => [lin(*r as f32), lin(*g as f32), lin(*bl as f32), *a as f32],
                        _ => return err(sc, "a color list is [r, g, b] or [r, g, b, a] in 0..1"),
                    }
                }
                V::Poison => return Err(Fail::Silent),
                o => return err(sc, format!("color must be a string, got {}", type_name(o))),
            });
            Ok(V::Solid(s))
        }
        "material" => {
            let mut b = args.bind(&["s", "m"], &[])?;
            let mut s = b.req_solid("s")?;
            let (m, sm) = b.req("m")?;
            let t = as_str(&m, sm, "the material")?;
            s.material = Some(match t {
                "metal" => Material::Metal,
                "plastic" => Material::Plastic,
                "matte" => Material::Matte,
                "glass" => Material::Glass,
                "wood" => Material::Wood,
                o => return err(sm, format!("unknown material \"{o}\" (metal, plastic, matte, glass, wood)")),
            });
            Ok(V::Solid(s))
        }
        "density" => {
            let mut b = args.bind(&["s", "d"], &[])?;
            let mut s = b.req_solid("s")?;
            s.density = Some(b.req_pos("d")?);
            Ok(V::Solid(s))
        }
        "comp" | "asm" | "bbox" | "on" => crate::asm::call(name, args),
        "ground" | "fixed" | "revolute" | "slider" | "cylindrical" | "ball" | "gear" => crate::motion::call(name, args),
        _ => err(span, format!("unknown function `{name}`")),
    }
}

fn radius(b: &mut Bound, r: &str, d: &str) -> R<f64> {
    match (b.has(r), b.has(d)) {
        (true, true) => err(b.span_of(d), format!("give either `{r}` or `{d}`, not both")),
        (false, true) => {
            let s = b.span_of(d);
            let v = b.req_num(d)? / 2.0;
            if v > 0.0 { Ok(v) } else { err(s, format!("`{d}` must be greater than 0")) }
        }
        _ => b.req_pos(r),
    }
}

/// World axes (u, v, normal) of a sketch plane.
fn plane_axes(p: pm_core::SketchPlane) -> (DVec3, DVec3, DVec3) {
    match p {
        pm_core::SketchPlane::Xy => (DVec3::X, DVec3::Y, DVec3::Z),
        pm_core::SketchPlane::Xz => (DVec3::X, DVec3::Z, -DVec3::Y),
        pm_core::SketchPlane::Yz => (DVec3::Y, DVec3::Z, DVec3::X),
    }
}

/// Maps sketch coordinates (u, v, depth) to world, the plane moved `off` along its normal.
fn plane_frame(p: pm_core::SketchPlane, off: f64) -> DAffine3 {
    let (u, v, n) = plane_axes(p);
    DAffine3 { matrix3: DMat3::from_cols(u, v, n), translation: n * off }
}
