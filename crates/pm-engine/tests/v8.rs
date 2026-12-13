//! The V8 benchmark (examples/v8.pmod): the crank train has one degree of freedom, every piston
//! follows the slider-crank formula, TDCs come in firing order, the loops close, and the stroke
//! param moves every piston. Prints the numbers docs/v8.md quotes (run with `--nocapture`).
use pm_core::{JointKind, Value};
use pm_engine::{Engine, ViewPreset, parse_section};
use std::path::PathBuf;
use std::time::Instant;

const V8: &str = include_str!("../../../examples/v8.pmod");
const FIRING: [usize; 8] = [1, 8, 4, 3, 6, 5, 7, 2];
const FIRE_ANGLE: [f64; 8] = [0.0, 630.0, 270.0, 180.0, 450.0, 360.0, 540.0, 90.0]; // per cylinder, as in the file

fn out(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/T39");
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn num(e: &Engine, name: &str) -> f64 {
    match &e.params().iter().find(|p| p.name == name).unwrap().value {
        Value::Num(v) => *v,
        v => panic!("{name} = {v:?}"),
    }
}

/// Distance from the crank axis to the wrist pin along the bore, for the angle (degrees) between
/// the crank pin and the bore axis.
fn wrist_dist(r: f64, l: f64, a: f64) -> f64 {
    let a = a.to_radians();
    r * a.cos() + (l * l - (r * a.sin()).powi(2)).sqrt()
}

/// (pin angle as built, bank tilt) in degrees for cylinder index i (0 = cylinder 1).
fn geometry(i: usize, bank: f64) -> (f64, f64) {
    let half = bank / 2.0;
    let psi = half - FIRE_ANGLE[2 * (i / 2)];
    (psi, if i % 2 == 0 { half } else { -half })
}

fn wrap360(a: f64) -> f64 {
    (a + 180.0).rem_euclid(360.0) - 180.0
}

fn joint(e: &Engine, name: &str) -> usize {
    e.mechanisms()[0].joints.iter().position(|j| j.name == name).unwrap_or_else(|| panic!("no joint {name}"))
}

/// Travel of every piston between its TDC and BDC crank angles, by hand-posing the crank.
fn travels(e: &Engine) -> Vec<f64> {
    let bank = num(e, "bank_angle");
    (0..8)
        .map(|i| {
            let (psi, tilt) = geometry(i, bank);
            let tdc = (tilt - psi).to_radians();
            let bj = joint(e, &format!("bore {}", i + 1));
            let a = e.pose("engine", &[("main", tdc)]).unwrap().frame.joint_values[bj];
            let b = e.pose("engine", &[("main", tdc + std::f64::consts::PI)]).unwrap().frame.joint_values[bj];
            a - b
        })
        .collect()
}

#[test]
fn v8_engine() {
    let mut e = Engine::new();
    let t = Instant::now();
    e.set_source(V8);
    let build_ms = t.elapsed().as_secs_f64() * 1e3;
    let errs: Vec<_> = e.diagnostics().iter().filter(|d| d.severity == pm_core::Severity::Error).collect();
    assert!(errs.is_empty(), "{errs:?}");
    let s = e.summary();
    let tris: usize = s.parts.iter().map(|p| p.triangles).sum();
    let mut defs: Vec<(String, usize, usize, String)> = vec![];
    for p in &s.parts {
        match defs.iter_mut().find(|d| d.0 == p.def) {
            Some(d) => d.1 += 1,
            None => defs.push((p.def.clone(), 1, p.triangles, p.backend.clone())),
        }
    }
    eprintln!("build: {build_ms:.0} ms, {} parts, {} definitions meshed ({} mesh builds), {tris} triangles", s.parts.len(), defs.len(), e.mesh_builds());
    for d in &defs {
        eprintln!("  def {:<14} x{:<2} {:>6} tris  {}", d.0, d.1, d.2, d.3);
    }
    assert_eq!(e.mesh_builds(), defs.len(), "each definition meshes once");

    // Mobility: the crank train has one degree of freedom; the 16 valves are sliders the studies drive.
    let mech = e.mechanisms()[0].clone();
    let valves = mech.joints.iter().filter(|j| j.name.starts_with("valve")).count();
    assert_eq!(valves, 16);
    assert_eq!(e.mobility("engine").unwrap(), 1 + valves);
    let mut held = mech.clone();
    for j in held.joints.iter_mut().filter(|j| j.name.starts_with("valve")) {
        j.kind = JointKind::Fixed;
    }
    assert_eq!(pm_motion::mobility(&held), 1, "crank train with the valves held");

    // As built is crank angle 0: posing there leaves every body where it was modelled.
    let p = e.pose("engine", &[("main", 0.0)]).unwrap();
    for (bi, a) in p.frame.bodies.iter().enumerate() {
        let d = (a.matrix3 - glam::DMat3::IDENTITY).to_cols_array().iter().fold(0.0f64, |m, v| m.max(v.abs())) + a.translation.length();
        assert!(d < 1e-6, "body {} moved {d} as built", mech.bodies[bi].name);
    }

    // Kinematic study at 600 rpm: 5 degree steps over the 720 degree cycle.
    e.set_param("rpm", Value::Num(600.0)).unwrap();
    let r = e.run_motion("run").unwrap();
    assert_eq!(r.frames.len(), 145);
    assert!(r.max_residual < 1e-6, "residual {}", r.max_residual);
    let (rr, l, bank) = (num(&e, "stroke") / 2.0, num(&e, "rod_len"), num(&e, "bank_angle"));
    let main = joint(&e, "main");
    for f in &r.frames {
        let th = f.joint_values[main].to_degrees();
        for i in 0..8 {
            let (psi, tilt) = geometry(i, bank);
            let expect = wrist_dist(rr, l, psi + th - tilt) - wrist_dist(rr, l, psi - tilt);
            let got = f.joint_values[joint(&e, &format!("bore {}", i + 1))];
            assert!((got - expect).abs() < 1e-6, "cyl {} at {th:.1} deg: {got} vs {expect}", i + 1);
        }
    }
    // TDC order: the k-th cylinder of the firing order reaches TDC at 90 k degrees (mod 360), and its
    // gas load peaks just after the TDC at 90 k (mod 720), with both its valves shut.
    let st = &r.study;
    for (k, &c) in FIRING.iter().enumerate() {
        let bj = joint(&e, &format!("bore {c}"));
        let top = (0..73).max_by(|&a, &b| r.frames[a].joint_values[bj].total_cmp(&r.frames[b].joint_values[bj])).unwrap();
        let th = r.frames[top].joint_values[main].to_degrees();
        assert!(wrap360(th - 90.0 * k as f64).abs() <= 2.5 + 1e-9, "cylinder {c} TDC at {th}, expected {}", 90 * k);
        let load = st.loads.iter().find(|ld| ld.joint == bj).unwrap();
        let peak = (0..load.samples.len()).min_by(|&a, &b| load.samples[a].total_cmp(&load.samples[b])).unwrap();
        let fire = r.frames[peak].joint_values[main].to_degrees() - 90.0 * k as f64;
        assert!((0.0..=60.0).contains(&fire.rem_euclid(720.0)), "cylinder {c} fires {fire} deg after its slot");
        let at = (90 * k) / 5; // frame of that firing TDC
        for v in [2 * (c - 1) + 1, 2 * (c - 1) + 2] {
            let vj = joint(&e, &format!("valve {v}"));
            let d = st.drivers.iter().find(|d| d.joint == vj).unwrap();
            assert!(d.samples[at].abs() < 1e-9, "valve {v} open at cylinder {c}'s firing TDC");
            assert!(d.samples.iter().any(|x| *x < -5.0), "valve {v} never opens");
        }
    }
    // The engine makes torque: the crank driver's mean effort over the cycle is negative.
    let eff = &r.efforts[0];
    let mean = eff.iter().sum::<f64>() / eff.len() as f64;
    assert!(mean < 0.0, "mean crank effort {mean} N·m");
    let mut csv = String::from("crank_deg,effort_Nm\n");
    for (f, v) in r.frames.iter().zip(eff) {
        csv += &format!("{:.1},{:.1}\n", f.joint_values[main].to_degrees(), v);
    }
    std::fs::write(out("torque-600.csv"), csv).unwrap();
    eprintln!("kinematic run @600 rpm: {} frames in {:.1} ms; crank effort mean {mean:.0} N·m", r.frames.len(), r.solve_ms);

    // Default rpm: the numbers docs/v8.md quotes.
    e.set_param("rpm", Value::Num(3000.0)).unwrap();
    let r = e.run_motion("run").unwrap();
    let eff = &r.efforts[0];
    let mean = eff.iter().sum::<f64>() / eff.len() as f64;
    let (lo, hi) = eff.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    eprintln!(
        "kinematic run @3000 rpm: {} frames in {:.1} ms ({:.2} ms/frame), residual {:.1e}; crank effort mean {mean:.0} N·m, min {lo:.0}, max {hi:.0}",
        r.frames.len(),
        r.solve_ms,
        r.solve_ms / r.frames.len() as f64,
        r.max_residual
    );
    let mut csv = String::from("crank_deg,effort_Nm\n");
    for f in r.frames.iter().zip(eff) {
        csv += &format!("{:.1},{:.1}\n", f.0.joint_values[main].to_degrees(), f.1);
    }
    std::fs::write(out("torque-3000.csv"), csv).unwrap();

    // Dynamic spin-up: the motor-driven crank follows its ramp and the joints hold together.
    let t = Instant::now();
    let d = e.run_motion("spinup").unwrap();
    let wall = t.elapsed().as_secs_f64() * 1e3;
    let last = d.frames.last().unwrap();
    let target = d.study.drivers.iter().find(|x| x.joint == main).unwrap().samples.last().copied().unwrap();
    let lag = wrap360((last.joint_values[main] - target).to_degrees());
    eprintln!(
        "dynamic spinup: {} frames in {:.0} ms ({:.2} ms/step), max joint gap {:.3} mm, crank lag at the end {lag:.2} deg, notes {}",
        d.frames.len(),
        wall,
        wall / (d.frames.len() - 1) as f64,
        d.max_residual,
        d.notes.len()
    );
    assert!(d.max_residual < 1.0, "dynamic joints drift {}", d.max_residual);
    assert!(lag.abs() < 10.0, "crank lags its motor by {lag} deg");

    // Renders: whole engine and a section through cylinder 1 (x = its bore centre), cold and warm.
    let x1 = -(11.0 + 0.5);
    let sec = parse_section(&format!("x={x1}")).unwrap();
    for (name, t) in [("t000", 0.0), ("t010", 0.01), ("t020", 0.02)] {
        let ts = Instant::now();
        let png = e.render_png_at(ViewPreset::Right, 1200, 1000, Some(("run", t)), Some(sec)).unwrap();
        let sec_ms = ts.elapsed().as_secs_f64() * 1e3;
        let ts = Instant::now();
        let whole = e.render_png_at(ViewPreset::Iso, 1200, 1000, Some(("run", t)), None).unwrap();
        let iso_ms = ts.elapsed().as_secs_f64() * 1e3;
        eprintln!("render {name}: section {sec_ms:.0} ms, whole {iso_ms:.0} ms (1200x1000)");
        std::fs::write(out(&format!("section-{name}.png")), png).unwrap();
        std::fs::write(out(&format!("iso-{name}.png")), whole).unwrap();
    }

    // Changing the stroke moves every piston's travel (and only rebuilds what depends on it).
    assert!(travels(&e).iter().all(|t| (t - 2.0 * rr).abs() < 1e-6), "{:?}", travels(&e));
    let before = e.mesh_builds();
    let t = Instant::now();
    e.set_param("stroke", Value::Num(80.0)).unwrap();
    eprintln!("stroke 88.4 -> 80: rebuilt {} definitions in {:.0} ms", e.mesh_builds() - before, t.elapsed().as_secs_f64() * 1e3);
    assert!(travels(&e).iter().all(|t| (t - 80.0).abs() < 1e-6), "{:?}", travels(&e));
    let r = e.run_motion("run").unwrap();
    assert!(r.max_residual < 1e-6);
}

/// The experiment docs/v8.md reports: `spinup` with the crank motor removed, so only the gas loads
/// (functions of time along the motor's ramp, not of the simulated angle) and gravity act.
/// `cargo test --release -p pm-engine --test v8 -- --ignored --nocapture`
#[test]
#[ignore]
fn free_crank_spinup() {
    let mut e = Engine::new();
    e.set_source(V8.replace("  drive \"main\" = spin(t)\n", ""));
    let r = e.run_motion("spinup").unwrap();
    let main = joint(&e, "main");
    let spin = r.study.drivers.first();
    assert!(spin.is_none_or(|d| d.joint != main));
    for k in (0..r.frames.len()).step_by(50).chain([r.frames.len() - 1]) {
        let f = &r.frames[k];
        let w = if k > 0 { (f.joint_values[main] - r.frames[k - 1].joint_values[main]).to_degrees() * r.study.fps / 6.0 } else { 0.0 };
        eprintln!("t {:.2} s: crank {:8.1} deg, {:7.1} rpm (the motor's ramp would be at {:.0} deg)", f.time, f.joint_values[main].to_degrees(), w, 3000.0 * f.time * f.time / 0.8 * 6.0);
    }
    eprintln!("max joint gap {:.3} mm", r.max_residual);
}
