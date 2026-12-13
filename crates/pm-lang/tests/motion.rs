use pm_core::{glam::DVec3, JointKind, Scene, Severity, StudyKind};
use pm_lang::{eval, set_param};

fn errors(s: &Scene) -> Vec<String> {
    s.diagnostics.iter().filter(|d| d.severity == Severity::Error).map(|d| d.message.clone()).collect()
}

fn warnings(s: &Scene) -> Vec<String> {
    s.diagnostics.iter().filter(|d| d.severity == Severity::Warning).map(|d| d.message.clone()).collect()
}

const CRANK: &str = r#"
param stroke = 40 [10..100]
param rod_len = 120
param rpm = 60
let r = stroke / 2
let block  = comp("block", box(200, 60, 20) |> move(-100, -30, -80))
let crank  = comp("crank", box(r, 10, 8) |> move(0, -5, -4))
let rod    = comp("rod", box(8, 8, rod_len) |> move(r - 4, -4, 0))
let piston = comp("piston", cyl(d = 30, h = 30) |> move(r, 0, rod_len))
assembly "engine" = [block, crank, rod, piston]

mechanism "crank" = [
  ground("block"),
  revolute("main", "block", "crank", at = [0, 0, 0], axis = [0, 1, 0]),
  revolute("pin", "crank", "rod", at = [r, 0, 0], axis = [0, 1, 0]),
  revolute("wrist", "rod", "piston", at = [r, 0, rod_len], axis = [0, 1, 0]),
  slider("bore", "block", "piston", at = [r, 0, rod_len], axis = [0, 0, 2]),
]

motion "run" {
  duration 2
  fps 60
  drive "main" = 360 * rpm / 60 * t
}
"#;

#[test]
fn slider_crank_bodies_joints_and_samples() {
    let s = eval(CRANK);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert!(warnings(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.parts.len(), 4);
    assert_eq!(s.densities, vec![1200.0; 4]);
    assert_eq!(s.mechanisms.len(), 1);
    let m = &s.mechanisms[0];
    assert_eq!(m.name, "crank");
    let names: Vec<&str> = m.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["block", "crank", "rod", "piston"]);
    for b in &m.bodies {
        assert_eq!(b.parts.len(), 1);
        assert_eq!(s.parts[b.parts[0]].name, b.name);
    }
    assert_eq!(m.ground, Some(0));
    let kinds: Vec<JointKind> = m.joints.iter().map(|j| j.kind).collect();
    assert_eq!(kinds, [JointKind::Revolute, JointKind::Revolute, JointKind::Revolute, JointKind::Slider]);
    assert_eq!((m.joints[0].a, m.joints[0].b), (0, 1));
    assert_eq!((m.joints[3].a, m.joints[3].b), (0, 3));
    assert_eq!(m.joints[1].origin, DVec3::new(20.0, 0.0, 0.0));
    assert_eq!(m.joints[2].origin, DVec3::new(20.0, 0.0, 120.0));
    assert_eq!(m.joints[3].axis, DVec3::Z, "axes are normalised");

    assert_eq!(s.motions.len(), 1);
    let (mech, study) = &s.motions[0];
    assert_eq!(mech, "crank");
    assert_eq!(study.name, "run");
    assert_eq!(study.kind, StudyKind::Kinematic);
    assert_eq!(study.frames(), 121);
    assert_eq!(study.gravity, DVec3::ZERO);
    assert_eq!(study.drivers.len(), 1);
    let d = &study.drivers[0];
    assert_eq!(d.joint, 0);
    assert_eq!(d.samples.len(), 121);
    assert!(d.samples[0].abs() < 1e-12);
    assert!((d.samples[30] - std::f64::consts::PI).abs() < 1e-12, "half a second at 60 rpm is 180 degrees");
    assert!((d.samples[120] - 4.0 * std::f64::consts::PI).abs() < 1e-12);
}

#[test]
fn param_change_moves_joint_origins() {
    let src = set_param(CRANK, "stroke", &pm_core::Value::Num(60.0)).unwrap();
    let src = set_param(&src, "rod_len", &pm_core::Value::Num(150.0)).unwrap();
    let s = eval(&src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let m = &s.mechanisms[0];
    assert_eq!(m.joints[1].origin, DVec3::new(30.0, 0.0, 0.0));
    assert_eq!(m.joints[3].origin, DVec3::new(30.0, 0.0, 150.0));
    let src = set_param(CRANK, "rpm", &pm_core::Value::Num(120.0)).unwrap();
    let s = eval(&src);
    assert!((s.motions[0].1.drivers[0].samples[30] - 2.0 * std::f64::consts::PI).abs() < 1e-12);
}

#[test]
fn comprehension_of_eight_cylinders() {
    let src = r#"
let block = comp("block", box(400, 60, 20))
let piston = comp("piston", cyl(d = 14, h = 20))
assembly "bank" = [block, [for i in 0..8: piston |> move(10 + i * 50, 30, 20)]]
mechanism "bank" = [
  ground("block"),
  [for i in 0..8: slider("bore " + str(i + 1), "block", "piston " + str(i + 1), at = [10 + i * 50, 30, 20], axis = [0, 0, 1])],
]
motion "run" {
  mechanism "bank"
  duration 1
  fps 10
  kind dynamic
  [for i in 0..2: 0]
}
"#;
    // the stray line is a parse error; remove it and check the rest
    let src = src.replace("  [for i in 0..2: 0]\n", "");
    let s = eval(&src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.parts.len(), 9);
    assert_eq!(s.densities.len(), 9);
    let m = &s.mechanisms[0];
    assert_eq!(m.bodies.len(), 9);
    assert_eq!(m.joints.len(), 8);
    assert_eq!(m.ground, Some(0));
    for (i, j) in m.joints.iter().enumerate() {
        assert_eq!(j.name, format!("bore {}", i + 1));
        assert_eq!(j.kind, JointKind::Slider);
        assert_eq!(j.a, 0);
        assert_eq!(m.bodies[j.b].name, format!("piston {}", i + 1));
        assert_eq!(j.origin.x, 10.0 + i as f64 * 50.0);
    }
    let (_, st) = &s.motions[0];
    assert_eq!(st.kind, StudyKind::Dynamic);
    assert_eq!(st.gravity, DVec3::new(0.0, 0.0, -9.81));
    assert_eq!(st.frames(), 11);
}

#[test]
fn assembly_paths_and_loads_and_gears() {
    let src = r#"
let blk = comp("blk", box(10, 10, 10))
let cam = comp("cam", cyl(d = 6, h = 4))
let valve = comp("valve", cyl(d = 2, h = 20))
assembly "engine" = [
  blk,
  asm("valvetrain", [valve |> move(5, 0, 0), valve |> move(-5, 0, 0)]),
  cam |> move(0, 0, 20),
]
mechanism "e" = [
  ground("blk"),
  revolute("crank", "blk", "cam", at = [0, 0, 0], axis = [0, 0, 1], min = -90, max = 90),
  slider("lift", "blk", "engine/valvetrain", at = [0, 0, 0], axis = [0, 0, 1], min = 0, max = 4),
  gear("timing", "crank", "lift", ratio = 0.5, offset = 10),
]
motion "m" {
  duration 1
  fps 4
  drive "crank" = 10 * t
  load "lift" = 5 + t
  gravity off
}
"#;
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let m = &s.mechanisms[0];
    let vt = m.bodies.iter().find(|b| b.name == "engine/valvetrain").unwrap();
    assert_eq!(vt.parts.len(), 2, "the whole sub-assembly is one body");
    let lim = m.joints[0].limits.unwrap();
    assert!((lim.0 + std::f64::consts::FRAC_PI_2).abs() < 1e-12 && (lim.1 - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert_eq!(m.joints[1].limits, Some((0.0, 4.0)), "slider limits stay in model units");
    // value(lift) [mm] = 0.5 * crank [deg] + 10  ->  per radian of crank: 0.5 * 180/pi
    let c = &m.couplings[0];
    assert_eq!((c.driver, c.driven, c.offset), (0, 1, 10.0));
    assert!((c.ratio - 0.5 * 180.0 / std::f64::consts::PI).abs() < 1e-12);
    let st = &s.motions[0].1;
    assert_eq!(st.frames(), 5);
    assert!((st.drivers[0].samples[4] - 10.0_f64.to_radians()).abs() < 1e-12);
    assert_eq!(st.loads[0].samples, vec![5.0, 5.25, 5.5, 5.75, 6.0]);
}

#[test]
fn ground_is_inferred_or_warned() {
    let parts = r#"
let a = comp("a", box(1, 1, 1))
let b = comp("b", box(1, 1, 1) |> move(5, 0, 0))
let c = comp("c", box(1, 1, 1) |> move(10, 0, 0))
assembly "x" = [a, b, c]
"#;
    let s = eval(&format!("{parts}mechanism \"m\" = [revolute(\"j1\", \"a\", \"b\", at = [0,0,0], axis = [0,0,1]), revolute(\"j2\", \"b\", \"c\", at = [5,0,0], axis = [0,0,1])]"));
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert!(warnings(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.mechanisms[0].ground, Some(0), "the body no joint moves is the ground");
    // a closed ring has no natural ground
    let s = eval(&format!("{parts}mechanism \"m\" = [revolute(\"j1\", \"a\", \"b\", at = [0,0,0], axis = [0,0,1]), revolute(\"j2\", \"b\", \"a\", at = [5,0,0], axis = [0,0,1])]"));
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.mechanisms[0].ground, None);
    assert!(warnings(&s).iter().any(|w| w.contains("no ground")), "{:?}", s.diagnostics);
}

#[test]
fn mistakes_are_diagnostics_not_panics() {
    let parts = r#"
let a = comp("a", box(1, 1, 1))
let b = comp("b", box(1, 1, 1) |> move(5, 0, 0))
assembly "x" = [a, b]
"#;
    let run = |body: &str| errors(&eval(&format!("{parts}{body}")));
    let e = run("mechanism \"m\" = [ground(\"a\"), revolute(\"j\", \"a\", \"zzz\", at = [0,0,0], axis = [0,0,1])]");
    assert!(e.iter().any(|m| m.contains("\"zzz\"") && m.contains("matches no part")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\"), revolute(\"j\", \"a\", \"b\", axis = [0,0,1])]");
    assert!(e.iter().any(|m| m.contains("needs `at")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\"), revolute(\"j\", \"a\", \"b\", at = [0,0,0], axis = [0,0,0])]");
    assert!(e.iter().any(|m| m.contains("zero vector")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\"), revolute(\"j\", \"a\", \"a\", at = [0,0,0], axis = [0,0,1])]");
    assert!(e.iter().any(|m| m.contains("to itself")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\"), revolute(\"j\", \"a\", \"b\", at = [0,0,0], axis = [0,0,1], min = 5)]");
    assert!(e.iter().any(|m| m.contains("both `min` and `max`")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\"), revolute(\"j\", \"a\", \"b\", at = [0,0,0], axis = [0,0,1]), gear(\"g\", \"j\", \"nope\", ratio = 2)]");
    assert!(e.iter().any(|m| m.contains("no joint named \"nope\"")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\"), ground(\"b\")]");
    assert!(e.iter().any(|m| m.contains("two ground")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"x\"), revolute(\"j\", \"a\", \"b\", at = [0,0,0], axis = [0,0,1])]");
    assert!(e.iter().any(|m| m.contains("bodies must not overlap")), "{e:?}");
    let e = run("mechanism \"m\" = [3]");
    assert!(e.iter().any(|m| m.contains("a mechanism lists")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\"), revolute(\"j\", \"a\", \"b\", at = [0,0,0], axis = [0,0,1])]\nmotion \"s\" { drive \"q\" = t }");
    assert!(e.iter().any(|m| m.contains("no joint \"q\"")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\"), revolute(\"j\", \"a\", \"b\", at = [0,0,0], axis = [0,0,1])]\nmotion \"s\" { mechanism \"w\" }");
    assert!(e.iter().any(|m| m.contains("no mechanism named \"w\"")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\"), revolute(\"j\", \"a\", \"b\", at = [0,0,0], axis = [0,0,1])]\nmotion \"s\" { drive \"j\" = 1 / (t - 0.5); fps 2; duration 1 }");
    assert!(e.iter().any(|m| m.contains("division by zero")), "{e:?}");
    let e = run("motion \"s\" { duration 1 }");
    assert!(e.iter().any(|m| m.contains("needs a mechanism")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\")]\nmotion \"s\" { kind sideways }");
    assert!(e.iter().any(|m| m.contains("unknown study kind")), "{e:?}");
    let e = run("mechanism \"m\" = [ground(\"a\")]\nmotion \"s\" { colour red }");
    assert!(e.iter().any(|m| m.contains("unknown motion statement")), "{e:?}");
    // the model still builds
    let s = eval(&format!("{parts}mechanism \"m\" = [ground(\"nope\")]"));
    assert_eq!(s.parts.len(), 2);
}

#[test]
fn densities_follow_parts() {
    let src = r#"
part "light" = box(10, 10, 10)
part "steel" = box(10, 10, 10) |> material("metal")
part "lead" = box(10, 10, 10) |> density(11340)
let c = comp("c", cyl(d = 4, h = 4) |> material("wood") |> density(700))
let w = comp("w", cyl(d = 4, h = 4) |> material("wood"))
assembly "a" = [c, w |> move(10, 0, 0), c |> move(20, 0, 0)]
"#;
    let s = eval(src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    assert_eq!(s.densities, vec![1200.0, 7850.0, 11340.0, 700.0, 600.0, 700.0]);
    assert_eq!(s.parts.len(), s.densities.len());
    let e = errors(&eval("part \"x\" = box(1,1,1) |> density(-3)"));
    assert!(!e.is_empty());
}

#[test]
fn drawing_named_after_a_repeated_subassembly_matches() {
    let src = r#"
let wheel = comp("wheel", cyl(d = 4, h = 2))
let caster = asm("caster", [wheel])
assembly "cart" = [caster |> move(0, 0, 0), caster |> move(20, 0, 0)]
drawing "caster" { view front }
drawing "caster 2" { view front }
drawing "caste" { view front }
"#;
    let s = eval(src);
    let w = warnings(&s);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("\"caste\""));
}

#[test]
fn state_loads_brake_and_starter() {
    let src = CRANK.replace(
        "  drive \"main\" = 360 * rpm / 60 * t\n",
        "  kind dynamic\n  load \"bore\" by \"main\" over 720 = if a < 30 then -1000 else 0\n  load \"main\" = if t < 0.1 then 5 else 0\n  brake \"main\" = 0.25\n  load \"pin\" by \"bore\" over 40 = a\n",
    );
    let s = eval(&src);
    assert!(errors(&s).is_empty(), "{:?}", s.diagnostics);
    let st = &s.motions[0].1;
    assert_eq!(st.loads.len(), 1);
    assert_eq!(st.loads[0].joint, 0);
    assert_eq!(st.state_loads.len(), 3);
    let gas = &st.state_loads[0];
    assert_eq!((gas.joint, gas.by), (3, 0));
    assert!((gas.period - 4.0 * std::f64::consts::PI).abs() < 1e-12, "720 degrees in radians");
    assert_eq!(gas.table.len(), 1440);
    assert_eq!(gas.at(10f64.to_radians()), -1000.0);
    assert_eq!(gas.at(100f64.to_radians()), 0.0);
    // periodic: one cycle later it fires again
    assert_eq!(gas.at(730f64.to_radians()), -1000.0);
    let brake = &st.state_loads[1];
    assert_eq!((brake.joint, brake.by, brake.period, brake.table.clone()), (0, 0, 0.0, vec![0.25]));
    let lin = &st.state_loads[2];
    assert_eq!((lin.joint, lin.by, lin.period), (1, 3, 40.0));
    assert!((lin.at(10.0) - 10.0).abs() < 1e-9);
}

#[test]
fn state_load_errors() {
    let bad = |line: &str| {
        let s = eval(&CRANK.replace("  drive \"main\" = 360 * rpm / 60 * t\n", &format!("  drive \"main\" = 360 * rpm / 60 * t\n{line}\n")));
        errors(&s).join("; ")
    };
    assert!(bad("  load \"bore\" by \"nope\" over 720 = 1").contains("no joint \"nope\""));
    assert!(bad("  load \"bore\" by \"main\" over 0 = 1").contains("positive period"));
    assert!(!bad("  load \"bore\" by \"main\" over 720 = 1 / (a - a)").is_empty());
    assert!(bad("  load \"bore\" by \"main\" over 720 = 1\n  load \"bore\" by \"main\" over 720 = 2").contains("two `load .. by` lines"));
    assert!(bad("  brake \"main\" = -1").contains(">= 0"));
    // a time load and a state load on one joint are fine
    assert_eq!(bad("  load \"bore\" by \"main\" over 720 = 1\n  load \"bore\" = 2"), "");
}
