use pm_core::*;
use pm_lang::{eval, set_param};

fn errors(s: &Scene) -> Vec<String> {
    s.diagnostics.iter().filter(|d| d.severity == Severity::Error).map(|d| format!("{}:{} {}", d.line, d.col, d.message)).collect()
}

#[test]
fn bracket_example() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/bracket.pmod")).unwrap();
    let s = eval(&src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.parts.len(), 1);
    assert_eq!(s.params.len(), 4);
    assert_eq!(s.drawings.len(), 1);
    assert_eq!(s.drawings[0].views.len(), 4);
    assert!(matches!(&s.parts[0].shape, Shape::Diff(_, c) if c.len() == 1 || c.len() == 4));
    assert_eq!(s.parts[0].material, Material::Metal);
    // Param literal spans point at the number.
    let w = &s.params[0];
    assert_eq!(&src[w.value_span.start..w.value_span.end], "80");
}

#[test]
fn set_param_rewrites_literal() {
    let src = "param w = 80 [40..200] \"W\"\nparam on = true\nparam s = \"round\" in [\"round\", \"square\"]\npart \"a\" = box(w, 1, 1)\n";
    let out = set_param(src, "w", &Value::Num(95.5)).unwrap();
    assert!(out.starts_with("param w = 95.5 [40..200]"));
    assert_eq!(eval(&out).params[0].value, Value::Num(95.5));
    assert!(set_param(src, "on", &Value::Bool(false)).unwrap().contains("param on = false"));
    assert!(set_param(src, "s", &Value::Str("square".into())).unwrap().contains("= \"square\" in"));
    assert!(set_param(src, "s", &Value::Str("hex".into())).is_err());
    assert!(set_param(src, "w", &Value::Bool(true)).is_err());
    assert!(set_param(src, "nope", &Value::Num(1.0)).is_err());
}

#[test]
fn units_and_suffixes() {
    let s = eval("unit mm\npart \"a\" = box(1in, 10mm, 0.1m)\n");
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    match &s.parts[0].shape {
        Shape::Transform(_, b) => match &**b {
            Shape::Box { half } => {
                assert!((half.x - 12.7).abs() < 1e-9 && (half.y - 5.0).abs() < 1e-9 && (half.z - 50.0).abs() < 1e-9)
            }
            o => panic!("{o:?}"),
        },
        o => panic!("{o:?}"),
    }
    let s = eval("unit in\nparam t = 25.4mm\npart \"a\" = box(t, 1, 1, center = true)\n");
    assert_eq!(s.params[0].value, Value::Num(1.0));
}

#[test]
fn errors_recover_per_item_and_have_positions() {
    let src = "let a = ?\nlet b = 2 +\npart \"ok\" = box(1,2,3)\npart \"bad\" = box(1, 2\npart \"ok2\" = sphere(2)\nlet c = nope + 1\npart \"c\" = box(c, 1, 1)\n";
    let s = eval(src);
    let names: Vec<&str> = s.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["ok", "ok2"], "{:?}", s.diagnostics);
    assert!(s.diagnostics.iter().any(|d| d.line == 6 && d.message.contains("undefined name `nope`")));
    // `c` is poisoned, so using it adds no second error on line 7.
    assert!(!s.diagnostics.iter().any(|d| d.line == 7));
    assert!(s.diagnostics.iter().all(|d| d.line >= 1 && d.col >= 1));
}

#[test]
fn pipes_comprehensions_blocks_fns() {
    let src = r#"
fn rib(l, h, t = 2) = polygon([[0,0],[l,0],[0,h]])
  |> extrude(t)
let n = { let a = 2; let b = a * 3; a + b }
let xs = [for i in 0..=4 if i % 2 == 0: i * 10]
part "p" = rib(10, 5) + rib(l = 4, h = 4, t = 3) |> move(xs[1], len(xs), n)
"#;
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    // xs = [0,20,40], move (20, 3, 8)
    match &s.parts[0].shape {
        Shape::Transform(m, c) => {
            assert!(matches!(**c, Shape::Union(_)));
            assert_eq!(m.translation, glam::DVec3::new(20.0, 3.0, 8.0));
        }
        o => panic!("{o:?}"),
    }
}

#[test]
fn operators_and_patterns() {
    let s = eval("part \"a\" = (box(10,10,10) - cyl(d=4,h=20) & sphere(8)) |> polar(6, angle = 180) |> linear(2, [0,0,30])\n");
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let s = eval("part \"a\" = grid(sphere(1), 3, 2, 5, 5) |> mirror(\"x\") |> rot(0, 0, 90) |> scale(2) |> fillet(0.2)\n");
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert!(s.parts[0].shape.needs_sdf());
}

#[test]
fn profiles_and_revolve() {
    let src = "part \"r\" = revolve(polygon([[5,0],[10,0],[10,20],[5,20]]), 270)\npart \"s\" = (slot(30, 8) - circle(d=3)) |> offset(0.5) |> extrude(4, twist = 30, scale = 0.5)\npart \"n\" = ngon(6, 10) |> rot(15) |> move(1, 2) |> extrude(3)\n";
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.parts.len(), 3);
    assert!(s.parts[1].shape.needs_sdf());
}

#[test]
fn sketch_makes_a_path() {
    let src = r#"
param width = 60
let plate = sketch {
  point a = [0, 0]; point b = [60, 2]; point c = [58, 30]; point d = [1, 31]
  line ab = a b; line bc = b c; line cd = c d; line da = d a
  fix a
  horizontal ab; vertical bc; horizontal cd; vertical da
  length ab = width; length bc = 30
}
part "p" = plate |> extrude(5)
"#;
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    match &s.parts[0].shape {
        Shape::Extrude { profile: Profile::Path(p), .. } => assert_eq!(p.segs.len(), 4),
        o => panic!("{o:?}"),
    }
    // Sketch errors are reported.
    let s = eval("let k = sketch { point a = [0,0]; line l = a z }\npart \"p\" = box(1,1,1)\n");
    assert!(errors(&s).iter().any(|e| e.contains("unknown point `z`")), "{:?}", s.diagnostics);
    let s = eval("let k = sketch { point a = [0,0]; point b = [1,0]; line l = a b }\npart \"p\" = k |> extrude(1)\n");
    assert!(errors(&s).iter().any(|e| e.contains("not closed")), "{:?}", s.diagnostics);
}

#[test]
fn sketch_with_arc_and_hole() {
    let src = r#"
let k = sketch {
  point a = [0,0]; point b = [10,0]; point c = [10,10]; point d = [0,10]; point m = [5, 10]
  line ab = a b; line bc = b c; arc t = m c d; line da = d a
  point o = [5, 5]
  circle hole = o 2
}
part "p" = k |> extrude(2)
"#;
    let s = eval(src);
    // arc isn't a closed chain with these lines (bc ends at c, arc starts at c: c->d via arc, d->a): closed
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert!(matches!(&s.parts[0].shape, Shape::Extrude { profile: Profile::Diff(..), .. }));
}

#[test]
fn drawing_block() {
    let src = r#"
param w = 40
part "body" = box(w, 10, 10)
drawing "body" {
  title "Body"
  sheet A2
  scale 1:2
  style architectural
  view front hidden; view top nodims label "PLAN"
  section B z = w / 4
  note "n " + w
}
"#;
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let d = &s.drawings[0];
    assert_eq!(d.sheet, SheetSize::A2);
    assert_eq!(d.scale, Some(0.5));
    assert_eq!(d.style, DraftStyle::Architectural);
    assert!(d.views[0].hidden_lines);
    assert_eq!(d.views[1].dims, DimMode::None);
    assert_eq!(d.views[1].label.as_deref(), Some("PLAN"));
    assert!(matches!(&d.views[2].kind, ViewKind::Section { axis: SectionAxis::Z, offset, .. } if *offset == 10.0));
    assert_eq!(d.notes, ["n 40"]);
}

#[test]
fn guards() {
    let s = eval("fn f(x) = f(x + 1)\nlet a = f(0)\npart \"p\" = box(1,1,1)\n");
    assert!(errors(&s).iter().any(|e| e.contains("recurses")), "{:?}", s.diagnostics);
    let s = eval("part \"p\" = box(1, 1, 1) |> boxx(2)\n");
    assert!(errors(&s).iter().any(|e| e.contains("unknown function `boxx`")));
    let s = eval("part \"p\" = box(1, 1, 0)\npart \"q\" = box(1,2,3,4)\nlet z = 1 / 0\n");
    assert_eq!(errors(&s).len(), 3, "{:?}", s.diagnostics);
    let deep = format!("let a = {}1{}\n", "(".repeat(2000), ")".repeat(2000));
    let _ = eval(&deep);
    let _ = eval("\u{1F600} \"unterminated");
}

#[test]
fn spec_example_in_reference() {
    let start = pm_lang::REFERENCE.rfind("```\nunit mm").expect("example") + 4;
    let end = start + pm_lang::REFERENCE[start..].find("```").unwrap();
    let s = eval(&pm_lang::REFERENCE[start..end]);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.parts.len(), 1);
}
