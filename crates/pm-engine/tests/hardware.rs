use pm_engine::{Engine, ExportFormat, tools};
use serde_json::{Value, json};
use std::f64::consts::PI;

const HINGE: &str = include_str!("../../../examples/door_hinge.pmod");

fn validate(source: &str, clearance: f64) -> Value {
    let o = tools::call(
        &Engine::new().shared(),
        "build_and_validate",
        &json!({"source":source,"preview":false,"clearance":clearance}),
    );
    assert!(!o.is_error, "{}", o.text);
    serde_json::from_str(&o.text).unwrap()
}

#[test]
fn exact_holes_remove_the_expected_volumes() {
    let mut e = Engine::new();
    e.set_source(
        r#"
let stock = box(20,20,4)
part "plain" = stock - (hole(5,4) |> move(10,10,0))
part "taper" = stock - (hole(5,4,countersink=10) |> move(10,10,0))
part "step" = stock - (hole(5,4,counterbore=10,depth=2) |> move(10,10,0))
part "pattern" = stock - (hole(2,4,countersink=4,angle=82) |> grid(2,2,10,10) |> move(5,5,0))
"#,
    );
    assert!(e.diagnostics().is_empty(), "{:?}", e.diagnostics());
    let parts = e.summary().parts;
    assert_eq!(parts.len(), 4);
    let frustum = |r: f64, h: f64| PI * r * r * h * 7.0 / 3.0;
    let taper = 1.0 / 41f64.to_radians().tan();
    let removed = [25.0 * PI, 6.25 * PI * 1.5 + frustum(2.5, 2.5), 62.5 * PI, 4.0 * (PI * (4.0 - taper) + frustum(1.0, taper))];
    for (p, v) in parts.iter().zip(removed) {
        assert_eq!(p.backend, "brep");
        assert!((1600.0 - p.volume - v).abs() < v * 0.015, "{p:?}, expected removal {v}");
    }
    let step = String::from_utf8(e.export(ExportFormat::Step, None).unwrap()).unwrap();
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP").count(), 4);
}

#[test]
fn malformed_hardware_has_source_diagnostics() {
    for expr in [
        "hole(5,4,countersink=5)",
        "hole(5,4,countersink=9,angle=180)",
        "hole(4,2,counterbore=8,depth=2)",
        "hole(5,4,counterbore=8,countersink=9)",
        "thread(2,10,3)",
        "bearing(8,3,5)",
        "nut(9,4,8)",
        "bolt(6,10,5,2)",
    ] {
        let s = pm_lang::eval(&format!("unit mm\npart \"bad\" = {expr}"));
        assert_eq!(s.diagnostics.len(), 1, "{expr}");
        assert_eq!(s.diagnostics[0].line, 2);
    }
}

#[test]
fn thread_has_pitch_depth_and_handedness() {
    use glam::DVec3;
    for left in [true, false] {
        let s = pm_lang::eval(&format!("part \"shaft\" = thread(8,12,2,depth=1,left={left})"));
        let f = pm_sdf::DistanceField::new(&s.parts[0].shape);
        assert!(f.at(DVec3::new(3.5, 0.0, 2.0)) < 0.0);
        assert!(f.at(DVec3::new(3.5, 0.0, 3.0)) > 0.0);
        assert_eq!(f.at(DVec3::new(0.0, 3.5, 2.5)) > 0.0, left);
    }
    let hardware = include_str!("../../../examples/hardware.pmod");
    let smooth = validate(hardware, 0.0);
    assert_eq!(smooth["quality"]["all_brep"], true);
    let cut = validate(&hardware.replace("threaded = false", "threaded = true"), 0.0);
    assert_eq!(cut["quality"]["faceted_parts"], json!([0, 4]));
    assert_eq!(cut["clearance"]["interferences"], 0, "{cut}");
}

#[test]
fn reports_interference_clearance_and_contact_separately() {
    let boxes = |x: f64| format!("part \"a\" = box(10,10,10)\npart \"b\" = box(10,10,10) |> move({x},0,0)");
    assert_eq!(validate(&boxes(8.0), 0.0)["clearance"]["interferences"], 1);
    assert_eq!(validate(&boxes(10.0), 0.0)["clearance"]["pairs"][0]["kind"], "contact");
    let gap = validate(&boxes(10.25), 0.5);
    assert_eq!(gap["clearance"]["clearance_violations"], 1);
    assert_eq!(gap["clearance"]["pairs"][0]["estimated_gap"], 0.25);
    assert_eq!(validate(&boxes(11.0), 0.5)["clearance"]["pairs"], json!([]));
    let fit = validate("part \"a\" = bearing(6,10,15)\npart \"b\" = cyl(d=5,h=10)", 0.3);
    assert_eq!(fit["status"], "no_sampled_conflicts");
}

#[test]
fn hinge_validates_reuses_geometry_and_rejects_stale_results() {
    let engine = Engine::new().shared();
    let call = |src: &str| {
        let result = tools::call(&engine, "build_and_validate", &json!({"source":src,"preview":false}));
        serde_json::from_str::<Value>(&result.text).unwrap()
    };
    let v = call(HINGE);
    assert_eq!(v["status"], "no_sampled_conflicts", "{v}");
    assert_eq!(v["quality"]["all_brep"], true);
    assert_eq!(v["motion"]["table"][2]["Fold"], 180.0);
    assert_eq!(v["clearance"]["pairs_checked"], 189);
    assert_eq!(call(&HINGE.replace("travel = 180", "travel = 90"))["definitions_built"], 0);
    let bad = call("part \"bad\" = box(");
    assert_eq!(bad["status"], "source_error");
    assert!(bad.get("model").is_none() && bad.get("motion").is_none());
}

#[test]
fn conflict_during_motion() {
    let v = validate(
        r#"
part "wall" = box(2,2,2)
part "moving" = box(2,2,2) |> move(-5,0,0)
mechanism "slide" = [ground("wall"), slider("x","wall","moving",axis=[1,0,0])]
motion "run" { duration 1; fps 8; drive "x" = 10*t }
"#,
        0.0,
    );
    assert_eq!(v["clearance"]["pairs"][0]["time_s"], 0.5, "{v}");
    assert_eq!(v["status"], "conflicts");
}

#[test]
fn cached_failure_relocates_the_operand() {
    let mut e = Engine::new();
    let src = "let first = box(10,10,5)\nlet combo = first +\n  cyl(d=6,h=5)\npart \"test\" = combo";
    for (line, src) in [(3, src.to_owned()), (4, format!("\n{src}"))] {
        e.set_source(src);
        assert_eq!(e.mesh_builds(), 1);
        let warning = &e.diagnostics()[0];
        assert!(warning.message.contains("union operand 2") && warning.message.contains("coplanar"));
        assert_eq!((warning.line, warning.col), (line, 3));
    }
}
