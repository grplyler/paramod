use glam::{DAffine3, DVec2, DVec3};
use pm_brep::{StepPart, build, tessellate, write_step};
use pm_core::{Material, Mesh, Part, Path2, Profile, Seg2, Shape, Unit};
use std::collections::HashMap;
use std::f64::consts::PI;

fn volume(m: &Mesh) -> f64 {
    m.indices
        .chunks_exact(3)
        .map(|t| {
            let p = |i: u32| DVec3::from(m.positions[i as usize].map(|x| x as f64));
            p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0
        })
        .sum()
}

/// Every edge of the welded mesh is used exactly twice, in opposite directions.
fn closed(m: &Mesh) -> bool {
    let mut weld = HashMap::new();
    let ids: Vec<usize> = m
        .positions
        .iter()
        .map(|p| {
            let k = p.map(|x| (x * 1e3).round() as i64);
            let n = weld.len();
            *weld.entry(k).or_insert(n)
        })
        .collect();
    let mut count: HashMap<(usize, usize), i32> = HashMap::new();
    for t in m.indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (ids[t[k] as usize], ids[t[(k + 1) % 3] as usize]);
            if a == b {
                continue;
            }
            *count.entry((a, b)).or_default() += 1;
        }
    }
    count.iter().all(|(&(a, b), &c)| c == 1 && count.get(&(b, a)) == Some(&1))
}

fn check(shape: &Shape, expect: f64) -> Mesh {
    let b = build(shape).unwrap_or_else(|e| panic!("{shape:?}: {e}"));
    let m = tessellate(&b, 0.005);
    assert!(!m.is_empty());
    let v = volume(&m);
    assert!((v - expect).abs() / expect < 0.01, "{shape:?}: volume {v} vs {expect}");
    assert!(closed(&m), "not closed: {shape:?}");
    assert_eq!(m.positions.len(), m.normals.len());
    m
}

fn bx(x: f64, y: f64, z: f64) -> Shape {
    Shape::Box { half: DVec3::new(x, y, z) / 2.0 }
}

fn mv(v: DVec3, s: Shape) -> Shape {
    Shape::Transform(DAffine3::from_translation(v), Box::new(s))
}

#[test]
fn primitives() {
    check(&bx(10.0, 20.0, 30.0), 6000.0);
    check(&Shape::Sphere { r: 5.0 }, 4.0 / 3.0 * PI * 125.0);
    check(&Shape::Cone { r1: 5.0, r2: 5.0, h: 10.0 }, PI * 250.0);
    check(&Shape::Cone { r1: 5.0, r2: 2.0, h: 10.0 }, PI * 10.0 / 3.0 * (25.0 + 10.0 + 4.0));
    check(&Shape::Cone { r1: 5.0, r2: 0.0, h: 10.0 }, PI * 250.0 / 3.0);
    check(&Shape::Torus { major: 10.0, minor: 2.0 }, 2.0 * PI * PI * 10.0 * 4.0);
}

#[test]
fn transforms() {
    check(&mv(DVec3::new(5.0, 0.0, 0.0), bx(1.0, 2.0, 3.0)), 6.0);
    let mirror = Shape::Transform(DAffine3::from_scale(DVec3::new(-1.0, 1.0, 1.0)), Box::new(Shape::Cone { r1: 2.0, r2: 1.0, h: 3.0 }));
    check(&mirror, PI * 3.0 / 3.0 * 7.0);
    let rot = Shape::Transform(DAffine3::from_rotation_x(0.7), Box::new(bx(2.0, 3.0, 4.0)));
    check(&rot, 24.0);
}

#[test]
fn profiles() {
    let rr = Profile::Rect { half: DVec2::new(10.0, 5.0), radius: 2.0 };
    check(&Shape::Extrude { profile: rr, h: 3.0, twist: 0.0, scale: 1.0 }, (20.0 * 10.0 - (4.0 - PI) * 4.0) * 3.0);
    let holed = Profile::Diff(
        Box::new(Profile::Rect { half: DVec2::new(10.0, 10.0), radius: 0.0 }),
        vec![Profile::Transform(glam::DAffine2::from_translation(DVec2::new(4.0, 0.0)), Box::new(Profile::Circle { r: 2.0 }))],
    );
    check(&Shape::Extrude { profile: holed, h: 2.0, twist: 0.0, scale: 1.0 }, (400.0 - PI * 4.0) * 2.0);
    // Path with an arc: half-disc.
    let half = Profile::Path(Path2 {
        start: DVec2::new(-3.0, 0.0),
        segs: vec![Seg2::Line { to: DVec2::new(3.0, 0.0) }, Seg2::Arc { to: DVec2::new(-3.0, 0.0), center: DVec2::ZERO, ccw: true }],
    });
    check(&Shape::Extrude { profile: half, h: 1.0, twist: 0.0, scale: 1.0 }, PI * 9.0 / 2.0);
    // Revolved ring (washer) and a revolved profile touching the axis (cylinder).
    let ring = Profile::Polygon(vec![DVec2::new(3.0, 0.0), DVec2::new(5.0, 0.0), DVec2::new(5.0, 2.0), DVec2::new(3.0, 2.0)]);
    check(&Shape::Revolve { profile: ring, angle: 2.0 * PI }, PI * (25.0 - 9.0) * 2.0);
    let rect = Profile::Polygon(vec![DVec2::new(0.0, 0.0), DVec2::new(4.0, 0.0), DVec2::new(4.0, 3.0), DVec2::new(0.0, 3.0)]);
    check(&Shape::Revolve { profile: rect, angle: 2.0 * PI }, PI * 16.0 * 3.0);
    let quarter = Profile::Polygon(vec![DVec2::new(3.0, 0.0), DVec2::new(5.0, 0.0), DVec2::new(5.0, 2.0), DVec2::new(3.0, 2.0)]);
    check(&Shape::Revolve { profile: quarter, angle: PI / 2.0 }, PI * 16.0 * 2.0 / 4.0);
}

fn box_minus_cyl() -> Shape {
    Shape::Diff(Box::new(bx(20.0, 20.0, 10.0)), vec![mv(DVec3::new(0.0, 0.0, -6.0), Shape::Cone { r1: 4.0, r2: 4.0, h: 12.0 })])
}

#[test]
fn booleans() {
    let m = check(&box_minus_cyl(), 4000.0 - PI * 16.0 * 10.0);
    assert!(!m.edges.is_empty());
    check(&Shape::Union(vec![bx(10.0, 10.0, 10.0), mv(DVec3::new(5.0, 5.0, 5.0), bx(10.0, 10.0, 10.0))]), 2000.0 - 125.0);
    // Disjoint union needs no boolean.
    check(&Shape::Union(vec![bx(1.0, 1.0, 1.0), mv(DVec3::new(5.0, 0.0, 0.0), bx(1.0, 1.0, 1.0))]), 2.0);
    check(&Shape::Inter(vec![bx(10.0, 10.0, 10.0), mv(DVec3::new(5.0, 5.0, 5.0), bx(10.0, 10.0, 10.0))]), 125.0);
}

#[test]
fn errors_not_panics() {
    assert!(build(&Shape::Fillet { r: 1.0, child: Box::new(bx(1.0, 1.0, 1.0)) }).is_err());
    assert!(build(&Shape::Box { half: DVec3::new(0.0, 1.0, 1.0) }).is_err());
    assert!(build(&Shape::Sphere { r: -1.0 }).is_err());
    let r = build(&Shape::Revolve { profile: Profile::Circle { r: 1.0 }, angle: PI });
    assert!(r.is_err());
}

fn part(name: &str, shape: Shape) -> Part {
    Part { path: vec![], def: name.into(), name: name.into(), shape, color: [0.8, 0.2, 0.1, 1.0], material: Material::Metal }
}

fn assert_step(s: &str) {
    assert!(s.starts_with("ISO-10303-21;\nHEADER;"));
    assert!(s.contains("FILE_SCHEMA(("));
    assert!(s.trim_end().ends_with("END-ISO-10303-21;"));
    // Every referenced entity is defined.
    let mut defined = std::collections::HashSet::new();
    for l in s.lines() {
        if let Some((n, _)) = l.strip_prefix('#').and_then(|r| r.split_once(" = ")) {
            assert!(defined.insert(n.parse::<usize>().unwrap()), "duplicate #{n}");
        }
    }
    let raw = &s[s.find("DATA;").unwrap()..];
    let mut data = String::new();
    let mut q = false;
    for c in raw.chars() {
        if c == '\'' {
            q = !q;
        } else if !q {
            data.push(c);
        }
    }
    let data = data.as_str();
    let mut chars = data.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '#' && i > 0 && !data[..i].ends_with('\n') {
            let num: String = data[i + 1..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if !num.is_empty() {
                assert!(defined.contains(&num.parse::<usize>().unwrap()), "dangling #{num}");
            }
        }
    }
}

#[test]
fn step_exact_and_faceted() {
    let p1 = part("plate", box_minus_cyl());
    let b1 = build(&p1.shape).unwrap();
    let m1 = tessellate(&b1, 0.1);
    let p2 = part("blob", Shape::Blend { k: 1.0, children: vec![Shape::Sphere { r: 1.0 }] });
    let m2 = tessellate(&build(&bx(2.0, 2.0, 2.0)).unwrap(), 0.1); // stands in for an SDF mesh
    let s = write_step(
        &[StepPart { part: &p1, brep: Some(&b1), mesh: &m1 }, StepPart { part: &p2, brep: None, mesh: &m2 }],
        Unit::Mm,
    )
    .unwrap();
    assert_step(&s);
    assert!(s.contains("MANIFOLD_SOLID_BREP('plate'"));
    assert!(s.contains("ADVANCED_FACE"));
    assert!(s.contains("MANIFOLD_SOLID_BREP('blob'"));
    assert!(s.contains("PRODUCT('plate'") && s.contains("PRODUCT('blob'"));
    assert!(s.contains("COLOUR_RGB"));
    assert!(s.contains("SI_UNIT(.MILLI.,.METRE.)"));
    let _ = std::fs::create_dir_all("../../out");
    let _ = std::fs::write("../../out/T3-plate.step", &s);

    let si = write_step(&[StepPart { part: &p2, brep: None, mesh: &m2 }], Unit::In).unwrap();
    assert_step(&si);
    assert!(si.contains("CONVERSION_BASED_UNIT('INCH'"));
    assert!(write_step(&[], Unit::Mm).is_err());
}

#[test]
fn l_bracket() {
    let hole = |x: f64, y: f64| mv(DVec3::new(x, y, -1.0), Shape::Cone { r1: 3.0, r2: 3.0, h: 7.0 });
    let side = Shape::Transform(
        DAffine3::from_translation(DVec3::new(-51.0, 0.0, 35.0)) * DAffine3::from_rotation_y(PI / 2.0),
        Box::new(Shape::Cone { r1: 4.0, r2: 4.0, h: 7.0 }),
    );
    let expect = 100.0 * 40.0 * 5.0 + 5.0 * 40.0 * 45.0 - 2.0 * PI * 9.0 * 5.0 - PI * 16.0 * 5.0;

    // Known truck-shapeops limit: unions with coplanar faces fail. Must be a quick, clean error
    // (the engine then falls back to the SDF mesher).
    let base = mv(DVec3::new(0.0, 0.0, 2.5), bx(100.0, 40.0, 5.0));
    let up = mv(DVec3::new(-47.5, 0.0, 25.0), bx(5.0, 40.0, 50.0));
    let stacked = Shape::Diff(Box::new(Shape::Union(vec![base, up])), vec![hole(20.0, 10.0), hole(20.0, -10.0), side.clone()]);
    let t = std::time::Instant::now();
    assert!(build(&stacked).is_err());
    assert!(t.elapsed().as_secs() < 5);

    // The same bracket as one extruded L profile builds exactly.
    let l = Profile::Polygon(vec![
        DVec2::new(-50.0, 0.0),
        DVec2::new(50.0, 0.0),
        DVec2::new(50.0, 5.0),
        DVec2::new(-45.0, 5.0),
        DVec2::new(-45.0, 50.0),
        DVec2::new(-50.0, 50.0),
    ]);
    let body = Shape::Transform(
        DAffine3::from_translation(DVec3::new(0.0, 20.0, 0.0)) * DAffine3::from_rotation_x(PI / 2.0),
        Box::new(Shape::Extrude { profile: l, h: 40.0, twist: 0.0, scale: 1.0 }),
    );
    let s = Shape::Diff(Box::new(body), vec![hole(20.0, 10.0), hole(20.0, -10.0), side]);
    let b = build(&s).unwrap();
    let m = tessellate(&b, 0.05);
    let v = volume(&m);
    assert!((v - expect).abs() / expect < 0.01, "volume {v} vs {expect}");
    assert!(closed(&m));
    let p = part("bracket", s.clone());
    let step = write_step(&[StepPart { part: &p, brep: Some(&b), mesh: &m }], Unit::Mm).unwrap();
    assert_step(&step);
    let _ = std::fs::write("../../out/T3-bracket.step", &step);
}
