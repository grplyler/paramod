use glam::{DVec3, DVec4};
use pm_core::{Severity, Shape, SketchPlane, SkConstraintKind, Value, ParamKind};
use pm_lang::*;

fn errors(s: &pm_core::Scene) -> Vec<String> {
    s.diagnostics.iter().filter(|d| d.severity == Severity::Error).map(|d| d.message.clone()).collect()
}

const PLATE: &str = r#"param width = 60 [20..100] "Width"
let plate = sketch {
  point a = [0, 0]; point b = [60, 2]; point c = [58, 30]; point d = [1, 31]
  line ab = a b; line bc = b c; line cd = c d; line da = d a
  fix a
  horizontal ab; vertical bc; horizontal cd; vertical da
  length ab = width; length bc = 30
}
part "p" = plate |> extrude(5)
"#;

fn bounds(shape: &Shape) -> (DVec3, DVec3) {
    // Corner points of an extruded path under nested transforms.
    fn go(s: &Shape, m: glam::DAffine3, out: &mut Vec<DVec3>) {
        match s {
            Shape::Transform(t, c) => go(c, m * *t, out),
            Shape::Extrude { profile, h, .. } => {
                if let pm_core::Profile::Path(p) = profile {
                    let mut pts = vec![p.start];
                    pts.extend(p.segs.iter().map(|s| match s {
                        pm_core::Seg2::Line { to } | pm_core::Seg2::Arc { to, .. } => *to,
                    }));
                    for q in pts {
                        out.push(m.transform_point3(DVec3::new(q.x, q.y, 0.0)));
                        out.push(m.transform_point3(DVec3::new(q.x, q.y, *h)));
                    }
                }
            }
            _ => {}
        }
    }
    let mut v = vec![];
    go(shape, glam::DAffine3::IDENTITY, &mut v);
    let lo = v.iter().fold(DVec3::splat(1e9), |a, b| a.min(*b));
    let hi = v.iter().fold(DVec3::splat(-1e9), |a, b| a.max(*b));
    (lo, hi)
}

fn tri(plane: &str, tail: &str) -> String {
    format!(
        "let t = sketch on {plane} {{\n point a = [0, 0]; point b = [10, 0]; point c = [10, 6]\n line ab = a b; line bc = b c; line ca = c a\n}}\npart \"p\" = t |> {tail}\n"
    )
}

#[test]
fn placed_extrude_planes() {
    for (plane, tail, lo, hi) in [
        ("xy offset 2", "extrude(3)", DVec3::new(0.0, 0.0, 2.0), DVec3::new(10.0, 6.0, 5.0)),
        ("xz", "extrude(3)", DVec3::new(0.0, -3.0, 0.0), DVec3::new(10.0, 0.0, 6.0)),
        ("xz offset 4", "extrude(3)", DVec3::new(0.0, -7.0, 0.0), DVec3::new(10.0, -4.0, 6.0)),
        ("yz offset 1", "extrude(3)", DVec3::new(1.0, 0.0, 0.0), DVec3::new(4.0, 10.0, 6.0)),
        ("xz", "extrude(3, sym = true)", DVec3::new(0.0, -1.5, 0.0), DVec3::new(10.0, 1.5, 6.0)),
        ("xy", "extrude(-3)", DVec3::new(0.0, 0.0, -3.0), DVec3::new(10.0, 6.0, 0.0)),
    ] {
        let s = eval(&tri(plane, tail));
        assert!(errors(&s).is_empty(), "{plane} {tail}: {:?}", s.diagnostics);
        let (l, h) = bounds(&s.parts[0].shape);
        assert!((l - lo).length() < 1e-9 && (h - hi).length() < 1e-9, "{plane} {tail}: {l:?} {h:?}");
    }
}

#[test]
fn placed_revolve_and_plain_ops() {
    // Revolve around the sketch v axis: on xz the axis is world Z.
    let src = "let t = sketch on xz offset 5 { point a = [2, 0]; point b = [6, 0]; point c = [6, 8]; point d = [2, 8]\n line ab = a b; line bc = b c; line cd = c d; line da = d a }\npart \"r\" = t |> revolve(180)\npart \"s\" = (t - circle(r = 1)) |> offset(0.5) |> extrude(2)\n";
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let Shape::Transform(m, inner) = &s.parts[0].shape else { panic!("{:?}", s.parts[0].shape) };
    assert!(matches!(**inner, Shape::Revolve { .. }));
    // revolve axis (local Z) -> world Z; local X -> world X; offset moves along -Y by 5 -> y = -5.
    assert!((m.transform_vector3(DVec3::Z) - DVec3::Z).length() < 1e-9);
    assert!((m.transform_vector3(DVec3::X) - DVec3::X).length() < 1e-9);
    assert!((m.translation - DVec3::new(0.0, -5.0, 0.0)).length() < 1e-9);
    assert!(m.matrix3.determinant() > 0.0);
    let _ = DVec4::ZERO;
    // A placed sketch is not a part.
    let s = eval(&format!("{}part \"bad\" = t\n", &src[..src.find("part").unwrap()]));
    assert!(!errors(&s).is_empty());
}

#[test]
fn construction_is_not_in_profile() {
    let src = "let t = sketch {\n point a = [0, 0]; point b = [10, 0]; point c = [10, 6]\n line ab = a b; line bc = b c; line ca = c a\n construction line axis = a c\n point z = [20, 20]\n construction line dangling = c z\n}\npart \"p\" = t |> extrude(1)\n";
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let docs = sketches(src);
    assert_eq!(docs.len(), 1);
    assert!(docs[0].entities[3].construction);
    assert!(docs[0].solved.closed);
}

#[test]
fn sketches_reads_docs() {
    let d = sketches(PLATE);
    assert_eq!(d.len(), 1);
    let d = &d[0];
    assert_eq!(d.name, "plate");
    assert_eq!(d.plane, SketchPlane::Xy);
    assert_eq!(d.offset, "0");
    assert_eq!(d.points.len(), 4);
    assert_eq!(d.entities.len(), 4);
    assert_eq!(d.constraints.len(), 7);
    let len = d.constraints.iter().find(|c| c.expr.as_deref() == Some("width")).unwrap();
    assert_eq!(len.kind, SkConstraintKind::Length);
    assert_eq!(len.value, Some(60.0));
    assert!(d.solved.converged, "{:?}", d.solved);
    assert!(d.solved.closed);
    assert_eq!(d.solved.dof, 0, "{:?}", d.solved);
    assert!((d.solved.points[1][0] - 60.0).abs() < 1e-6);
    assert_eq!(d.solved.points.len(), 4);
    assert_eq!(d.solved.radii.len(), 4);
}

#[test]
fn round_trip() {
    let src = "unit mm\nparam width = 60\nlet k = sketch on yz offset width / 2 {\n  point a = [0.12345, 0]; point b = [60, 2.5]; point c = [58, 30]; point o = [30, 15]\n  line ab = a b; line bc = b c; arc ca = o c a\n  circle hole = o 3\n  construction line m = a c\n  fix a = [0, 0]; horizontal ab; length bc = width / 2; angle ab bc = 80; radius hole = 2.5 * 2\n  on o m; midpoint o m; distance a b = 5\n}\npart \"p\" = box(1,1,1)\n// tail\n";
    let d1 = sketches(src);
    assert_eq!(d1.len(), 1);
    assert_eq!(d1[0].plane, SketchPlane::Yz);
    assert_eq!(d1[0].offset, "width / 2");
    let out = write_sketch(src, &d1[0]).unwrap();
    assert!(out.contains("part \"p\" = box(1,1,1)\n// tail\n"));
    assert!(out.starts_with("unit mm\nparam width = 60\nlet k = sketch on yz offset width / 2 {\n"));
    let d2 = sketches(&out);
    let strip = |mut d: pm_core::SketchDoc| {
        d.span = Default::default();
        d
    };
    assert_eq!(strip(d1[0].clone()), strip(d2[0].clone()));
    assert!(out.contains("point a = [0.123, 0]"));
    // Writing again is a fixed point.
    let out2 = write_sketch(&out, &d2[0]).unwrap();
    assert_eq!(out, out2);
    assert_eq!(sketches(&out2), d2);
}

#[test]
fn write_appends_and_edits() {
    let mut d = sketches(PLATE).remove(0);
    d.name = "fresh".into();
    d.plane = SketchPlane::Xz;
    d.offset = "10".into();
    let out = write_sketch(PLATE, &d).unwrap();
    assert!(out.starts_with(PLATE.trim_end()));
    let docs = sketches(&out);
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[1].plane, SketchPlane::Xz);
    assert_eq!(docs[1].offset, "10");
    let s = eval(&out);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    // Bad reference is refused.
    d.constraints[0].refs[0] = "nope".into();
    assert!(write_sketch(PLATE, &d).is_err());
    // A non-sketch binding is refused.
    let mut e = sketches(PLATE).remove(0);
    e.name = "width".into();
    assert!(write_sketch(PLATE, &e).is_err());
}

#[test]
fn solve_doc_moves_and_is_fast() {
    let mut d = sketches(PLATE).remove(0);
    d.constraints.iter_mut().find(|c| c.kind == SkConstraintKind::Length && c.refs[0] == "ab").unwrap().value = Some(40.0);
    let s = solve_doc(&d);
    assert!(s.converged && s.dof == 0, "{s:?}");
    assert!((s.points[1][0] - 40.0).abs() < 1e-6);
    // Conflict is reported, not a panic.
    d.constraints.push(pm_core::SkConstraint { kind: SkConstraintKind::Length, refs: vec!["ab".into()], expr: None, value: Some(10.0) });
    let s = solve_doc(&d);
    assert!(!s.converged && !s.message.is_empty());

    // 50 entities: a chain of 25 squares-ish segments, solved from perturbed guesses.
    let mut doc = pm_core::SketchDoc { name: "big".into(), ..Default::default() };
    let n = 50;
    for i in 0..n {
        let a = std::f64::consts::TAU * i as f64 / n as f64;
        doc.points.push(pm_core::SkPoint { name: format!("p{i}"), x: 50.0 * a.cos() + 0.3, y: 50.0 * a.sin() - 0.2 });
    }
    for i in 0..n {
        doc.entities.push(pm_core::SkEntity {
            name: format!("l{i}"),
            kind: pm_core::SkEntityKind::Line { a: format!("p{i}"), b: format!("p{}", (i + 1) % n) },
            construction: false,
        });
    }
    doc.constraints.push(pm_core::SkConstraint { kind: SkConstraintKind::Fix, refs: vec!["p0".into()], expr: None, value: None });
    for i in 1..n {
        doc.constraints.push(pm_core::SkConstraint { kind: SkConstraintKind::Equal, refs: vec!["l0".into(), format!("l{i}")], expr: None, value: None });
    }
    doc.constraints.push(pm_core::SkConstraint { kind: SkConstraintKind::Length, refs: vec!["l0".into()], expr: None, value: Some(6.0) });
    let cold = solve_doc(&doc);
    assert!(cold.converged && cold.closed, "{cold:?}");
    // A drag step: start from the solved positions, nudge one point, re-solve.
    for (p, q) in doc.points.iter_mut().zip(&cold.points) {
        p.x = q[0];
        p.y = q[1];
    }
    doc.points[25].x += 0.5;
    let t = std::time::Instant::now();
    let s = solve_doc(&doc);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    eprintln!("solve_doc 50 entities, drag step: {ms:.2} ms");
    assert!(s.converged, "{s:?}");
    assert!(ms < 10.0, "{ms} ms (target 5 ms, ~2 ms typical)");
}

#[test]
fn param_edits() {
    let src = "unit mm\nparam width = 60 [20..100] \"Width\"\nparam depth = 40\nlet k = width + depth\nlet f = cyl(r = 3, h = depth)\n// width stays in comments \"width\"\npart \"p\" = box(width, depth, 5)\n";
    let out = add_param(src, "thick", &Value::Num(6.0), &ParamKind::Number { min: Some(2.0), max: Some(20.0), step: Some(1.0) }, "Thickness").unwrap();
    assert!(out.contains("param depth = 40\nparam thick = 6 [2..20 step 1] \"Thickness\"\nlet k"), "{out}");
    assert!(errors(&eval(&out)).is_empty());
    assert!(add_param(src, "width", &Value::Num(1.0), &ParamKind::Number { min: None, max: None, step: None }, "").is_err());
    assert!(add_param(src, "9x", &Value::Num(1.0), &ParamKind::Number { min: None, max: None, step: None }, "").is_err());
    let b = add_param("part \"p\" = box(1,1,1)\n", "on", &Value::Bool(true), &ParamKind::Bool, "").unwrap();
    assert!(b.starts_with("param on = true\n"));
    let c = add_param(src, "style", &Value::Str("a".into()), &ParamKind::Choice(vec!["a".into(), "b".into()]), "S").unwrap();
    assert!(c.contains("param style = \"a\" in [\"a\", \"b\"] \"S\""));
    assert!(errors(&eval(&c)).is_empty(), "{:?}", eval(&c).diagnostics);

    let r = rename_param(src, "depth", "dep").unwrap();
    assert!(r.contains("param dep = 40") && r.contains("width + dep") && r.contains("h = dep)") && r.contains("box(width, dep, 5)"));
    assert!(r.contains("\"width\""));
    assert!(rename_param(src, "depth", "width").is_err());
    assert!(rename_param(src, "nope", "x").is_err());
    // named-arg label `r` is not touched
    let r2 = rename_param("param r = 3\npart \"p\" = cyl(r = r, h = 2)\n", "r", "rad").unwrap();
    assert_eq!(r2, "param rad = 3\npart \"p\" = cyl(r = rad, h = 2)\n");

    let e = remove_param(src, "depth").unwrap_err();
    assert!(e.contains("line") && e.contains('4'), "{e}");
    let ok = remove_param("param a = 1\nparam b = 2\npart \"p\" = box(a,1,1)\n", "b").unwrap();
    assert_eq!(ok, "param a = 1\npart \"p\" = box(a,1,1)\n");
    assert!(remove_param(src, "zzz").is_err());
}
