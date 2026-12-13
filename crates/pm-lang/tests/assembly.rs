use pm_core::{glam::DVec3, Scene, Severity, Shape};
use pm_lang::{eval, eval_at};
use std::path::PathBuf;

fn errors(s: &Scene) -> Vec<String> {
    s.diagnostics.iter().filter(|d| d.severity == Severity::Error).map(|d| d.message.clone()).collect()
}

fn warnings(s: &Scene) -> Vec<String> {
    s.diagnostics.iter().filter(|d| d.severity == Severity::Warning).map(|d| d.message.clone()).collect()
}

/// (placement translation, inner definition)
fn split(shape: &Shape) -> (DVec3, &Shape) {
    match shape {
        Shape::Transform(m, c) => (m.translation, c),
        o => panic!("instance is not a Transform: {o:?}"),
    }
}

const TABLE: &str = r#"
param width = 100
param depth = 60
param height = 70
let top = comp("top", box(width, depth, 10) |> move(0, 0, height))
let leg = comp("leg", cyl(d = 8, h = height))
assembly "table" = [
  top,
  leg |> grid(2, 2, width - 8, depth - 8) |> move(4, 4, 0),
]
drawing "table" { view front }
drawing "leg" { view front }
drawing "nothing" { view front }
"#;

#[test]
fn four_legs_share_one_definition() {
    let s = eval(TABLE);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.parts.len(), 5);
    let legs: Vec<_> = s.parts.iter().filter(|p| p.def == "leg").collect();
    assert_eq!(legs.len(), 4);
    let names: Vec<&str> = legs.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["leg 1", "leg 2", "leg 3", "leg 4"]);
    let first = split(&legs[0].shape).1;
    for l in &legs {
        assert_eq!(l.path, ["table"]);
        assert_eq!(split(&l.shape).1, first, "legs must share the definition");
    }
    let spots: Vec<DVec3> = legs.iter().map(|p| split(&p.shape).0).collect();
    assert_eq!(spots[0], DVec3::new(4.0, 4.0, 0.0));
    assert_eq!(spots[1], DVec3::new(96.0, 4.0, 0.0));
    assert_eq!(spots[3], DVec3::new(96.0, 56.0, 0.0));
    // a single instance keeps the plain name
    let top = s.parts.iter().find(|p| p.def == "top").unwrap();
    assert_eq!(top.name, "top");
    // the box's own corner offset lives in the placement, so the definition is a centred Box
    assert!(matches!(split(&top.shape).1, Shape::Box { .. }));
    assert_eq!(split(&top.shape).0, DVec3::new(50.0, 30.0, 75.0));
}

#[test]
fn drawing_targets() {
    let s = eval(TABLE);
    let w = warnings(&s);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("\"nothing\""), "{w:?}");
    assert_eq!(s.drawings.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["table", "leg", "nothing"]);
}

#[test]
fn param_change_moves_dependents_only() {
    let a = eval(TABLE);
    let b = eval(&TABLE.replace("param height = 70", "param height = 90"));
    assert!(errors(&b).is_empty());
    let top = |s: &Scene| split(&s.parts.iter().find(|p| p.def == "top").unwrap().shape).0;
    assert_eq!(top(&b).z - top(&a).z, 20.0);
    // the leg's definition (a taller cylinder) changed for every instance together
    let legs = |s: &Scene| s.parts.iter().filter(|p| p.def == "leg").map(|p| split(&p.shape).1.clone()).collect::<Vec<_>>();
    let (la, lb) = (legs(&a), legs(&b));
    assert!(la.iter().all(|x| *x == la[0]) && lb.iter().all(|x| *x == lb[0]));
    assert_ne!(la[0], lb[0]);
    // widening moves the far legs
    let c = eval(&TABLE.replace("param width = 100", "param width = 140"));
    let xs: Vec<f64> = c.parts.iter().filter(|p| p.def == "leg").map(|p| split(&p.shape).0.x).collect();
    assert_eq!(xs, [4.0, 136.0, 4.0, 136.0]);
}

#[test]
fn nested_assembly_paths() {
    let src = r#"
let wheel = comp("wheel", cyl(d = 20, h = 6, center = true) |> rot(90, 0, 0))
let stem  = comp("stem", cyl(d = 6, h = 30))
let caster = asm("caster", [stem, wheel |> move(0, 0, -10)])
let one = asm("holder", [caster |> move(50, 0, 0)])
assembly "cart" = [
  [for i in 0..2: caster |> move(i * 100, 0, 0)],
  one,
]
"#;
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.parts.len(), 6);
    let at = |path: &[&str]| s.parts.iter().filter(|p| p.path == path).count();
    assert_eq!(at(&["cart", "caster 1"]), 2);
    assert_eq!(at(&["cart", "caster 2"]), 2);
    assert_eq!(at(&["cart", "holder", "caster"]), 2, "a caster placed once keeps its plain name");
    let w1 = s.parts.iter().find(|p| p.path == ["cart", "caster 2"] && p.def == "wheel").unwrap();
    assert_eq!(split(&w1.shape).0, DVec3::new(100.0, 3.0, -10.0)); // y: the wheel's own centring, rotated
    let w2 = s.parts.iter().find(|p| p.path == ["cart", "holder", "caster"] && p.def == "wheel").unwrap();
    assert_eq!(split(&w2.shape).0, DVec3::new(50.0, 3.0, -10.0));
    assert_eq!(split(&w1.shape).1, split(&w2.shape).1);
}

#[test]
fn on_stacks_exactly() {
    let src = r#"
let a = box(10, 20, 30)
let b = box(4, 4, 4) |> on(a)
let c = box(4, 4, 4) |> on(a, side = "right", offset = 2)
let d = box(4, 4, 4) |> on(a, side = "front")
let bb = bbox(a)
part "check" = union([a, b, c, d])
"#;
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    // top: centred on the 10 x 20 face, resting at z = 30
    let b = pm_sdf_bounds(src, "b");
    assert_eq!(b, ([3.0, 8.0, 30.0], [7.0, 12.0, 34.0]));
    let c = pm_sdf_bounds(src, "c");
    assert_eq!(c, ([12.0, 8.0, 13.0], [16.0, 12.0, 17.0]));
    let d = pm_sdf_bounds(src, "d");
    assert_eq!(d, ([3.0, -4.0, 13.0], [7.0, 0.0, 17.0]));
}

/// Bounds of a `let` through a one-part model.
fn pm_sdf_bounds(src: &str, name: &str) -> ([f64; 3], [f64; 3]) {
    let s = eval(&format!("{src}\npart \"probe\" = {name}\n"));
    let (lo, hi) = pm_sdf::bounds(&s.parts.last().unwrap().shape).expect("bounds");
    (lo.to_array(), hi.to_array())
}

#[test]
fn on_works_on_components_and_assemblies() {
    let src = r#"
let base = comp("base", box(40, 40, 10))
let cap = comp("cap", box(10, 10, 5))
let col = asm("col", [cap]) |> on(base)
assembly "stack" = [base, col, cap |> on(col, offset = 1)]
"#;
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let z = |name: &str, path: &[&str]| {
        let p = s.parts.iter().find(|p| p.def == name && p.path == path).unwrap();
        pm_sdf::bounds(&p.shape).unwrap()
    };
    assert_eq!(z("base", &["stack"]).1.z, 10.0);
    assert_eq!(z("cap", &["stack", "col"]).0.z, 10.0);
    // the second cap sits one unit above the first
    let caps: Vec<_> = s.parts.iter().filter(|p| p.def == "cap").collect();
    assert_eq!(caps.len(), 2);
    assert_eq!(pm_sdf::bounds(&caps[1].shape).map(|b| b.0.z), Some(16.0));
}

#[test]
fn bbox_value() {
    let s = eval("let b = bbox(box(10, 20, 30) |> move(1, 2, 3))\npart \"p\" = box(b[2][0], b[2][1], b[3][2])\n");
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let (lo, hi) = pm_sdf::bounds(&s.parts[0].shape).unwrap();
    assert_eq!(hi - lo, DVec3::new(10.0, 20.0, 18.0));
}

#[test]
fn comp_errors_are_clear() {
    let s = eval("let a = comp(\"a\", rect(2, 2))\n");
    assert!(errors(&s).iter().any(|e| e.contains("solid")), "{:?}", s.diagnostics);
    let s = eval("assembly \"x\" = [box(1,1,1)]\n");
    assert!(errors(&s).iter().any(|e| e.contains("comp(")), "{:?}", s.diagnostics);
    let s = eval("let a = comp(\"a\", box(1,1,1))\npart \"p\" = a\n");
    assert!(errors(&s).iter().any(|e| e.contains("assembly")), "{:?}", s.diagnostics);
    let s = eval("let a = comp(\"a\", box(1,1,1))\nlet b = a + a\n");
    assert!(errors(&s).iter().any(|e| e.contains("component")), "{:?}", s.diagnostics);
    let s = eval("assembly \"x\" = []\n");
    assert!(errors(&s).iter().any(|e| e.contains("no components")), "{:?}", s.diagnostics);
}

// ---- imports ----

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pm-lang-asm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const BOLT: &str = r#"
param d = 6 [2..20] "Diameter"
param len = 20
let head = comp("head", cyl(d = d * 1.6, h = d * 0.6))
let shank = comp("shank", cyl(d = d, h = len) |> move(0, 0, -len))
assembly "bolt" = [head, shank]
"#;

#[test]
fn import_with_overrides() {
    let dir = tmp("import");
    std::fs::write(dir.join("bolt.pmod"), BOLT).unwrap();
    let src = r#"
import "bolt.pmod" as bolt
let m6 = bolt()
let m8 = bolt(d = 8, len = 30)
assembly "kit" = [
  m6 |> move(0, 0, 0),
  m8 |> move(20, 0, 0),
  m8 |> move(40, 0, 0),
]
"#;
    let s = eval_at(src, Some(&dir));
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let heads: Vec<_> = s.parts.iter().filter(|p| p.def == "head").collect();
    assert_eq!(heads.len(), 3);
    // each bolt is a sub-assembly under the kit: bolt 1..3, the same name numbered
    let paths: Vec<_> = heads.iter().map(|p| p.path.join("/")).collect();
    assert_eq!(paths, ["kit/bolt 1", "kit/bolt 2", "kit/bolt 3"]);
    // m8 twice shares a definition; m6 differs
    let inner = |i: usize| split(&heads[i].shape).1.clone();
    assert_eq!(inner(1), inner(2));
    assert_ne!(inner(0), inner(1));
    // the override really changed the geometry: head height is 0.6 * d
    let hb = pm_sdf::bounds(&heads[1].shape).unwrap();
    assert!((hb.1.z - hb.0.z - 4.8).abs() < 1e-9, "{hb:?}");
    assert_eq!(split(&heads[2].shape).0, DVec3::new(40.0, 0.0, 0.0));
}

#[test]
fn import_of_plain_parts() {
    let dir = tmp("plain");
    std::fs::write(dir.join("plate.pmod"), "param t = 3\npart \"plate\" = box(10, 10, t)\n").unwrap();
    let s = eval_at(
        "import \"plate.pmod\" as plate\nassembly \"stack\" = [plate(t = 2), plate(t = 2) |> move(0, 0, 5)]\n",
        Some(&dir),
    );
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.parts.len(), 2);
    assert_eq!(s.parts[0].path, ["stack", "plate 1"]);
    assert_eq!(s.parts[1].path, ["stack", "plate 2"]);
    assert_eq!(s.parts[0].def, "plate");
    assert_eq!(split(&s.parts[0].shape).1, split(&s.parts[1].shape).1);
}

#[test]
fn import_diagnostics() {
    let dir = tmp("diag");
    std::fs::write(dir.join("bolt.pmod"), BOLT).unwrap();
    std::fs::write(dir.join("a.pmod"), "import \"b.pmod\" as b\nlet x = b()\nassembly \"a\" = [comp(\"c\", box(1,1,1))]\n").unwrap();
    std::fs::write(dir.join("b.pmod"), "import \"a.pmod\" as a\nlet x = a()\nassembly \"b\" = [comp(\"c\", box(1,1,1))]\n").unwrap();
    std::fs::write(dir.join("bad.pmod"), "part \"p\" = box(1, 1, 0)\n").unwrap();
    // missing file
    let s = eval_at("import \"nope.pmod\" as n\nlet x = n()\npart \"p\" = box(1,1,1)\n", Some(&dir));
    let e = errors(&s);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].contains("nope.pmod"), "{e:?}");
    assert_eq!(s.parts.len(), 1, "the rest of the file still evaluates");
    // unknown param
    let s = eval_at("import \"bolt.pmod\" as bolt\nlet x = bolt(dia = 3)\n", Some(&dir));
    assert!(errors(&s).iter().any(|e| e.contains("no param `dia`") && e.contains("d, len")), "{:?}", s.diagnostics);
    // wrong type
    let s = eval_at("import \"bolt.pmod\" as bolt\nlet x = bolt(d = \"big\")\n", Some(&dir));
    assert!(errors(&s).iter().any(|e| e.contains("number")), "{:?}", s.diagnostics);
    // error inside the imported file points at its line
    let s = eval_at("import \"bad.pmod\" as bad\nlet x = bad()\n", Some(&dir));
    assert!(errors(&s).iter().any(|e| e.contains("bad.pmod") && e.contains("line 1")), "{:?}", s.diagnostics);
    // cycle
    let s = eval_at("import \"a.pmod\" as a\nlet x = a()\n", Some(&dir));
    assert!(errors(&s).iter().any(|e| e.contains("import cycle") && e.contains("a.pmod") && e.contains("b.pmod")), "{:?}", s.diagnostics);
}

#[test]
fn import_without_a_folder_and_units() {
    let s = eval("import \"x.pmod\" as x\n");
    assert!(errors(&s).iter().any(|e| e.contains("cannot read import")), "{:?}", s.diagnostics);
    let dir = tmp("units");
    std::fs::write(dir.join("m.pmod"), "unit cm\nassembly \"m\" = [comp(\"blk\", box(10, 10, 10))]\n").unwrap();
    let s = eval_at("unit mm\nimport \"m.pmod\" as m\nassembly \"a\" = [m()]\n", Some(&dir));
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let (lo, hi) = pm_sdf::bounds(&s.parts[0].shape).unwrap();
    assert!(((hi - lo).x - 100.0).abs() < 1e-9, "10 cm is 100 mm: {lo:?} {hi:?}");
}

#[test]
fn drawing_of_repeated_subassembly_matches_its_base_name() {
    let src = r#"
let w = comp("w", box(1,1,1))
let c = asm("caster", [w])
assembly "cart" = [c |> linear(2, [5, 0, 0])]
drawing "caster" { view front }
drawing "caster 1" { view front }
"#;
    let s = eval(src);
    // "caster" (the base name, as the engine matches it) and "caster 1" both resolve
    let w = warnings(&s);
    assert!(w.is_empty(), "{w:?}");
}
