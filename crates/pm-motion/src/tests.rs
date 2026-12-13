use super::*;
use pm_core::glam::{DMat3, DVec3};
use pm_core::{Body, Coupling, Driver, Joint, JointKind, Load, MotionStudy, StudyKind};
use std::f64::consts::PI;

fn body(name: &str) -> Body {
    Body { name: name.into(), parts: vec![] }
}

fn joint(name: &str, kind: JointKind, a: usize, b: usize, origin: DVec3, axis: DVec3) -> Joint {
    Joint { name: name.into(), kind, a, b, origin, axis, limits: None }
}

fn study(drivers: Vec<Driver>, fps: f64, duration: f64) -> MotionStudy {
    MotionStudy { name: "s".into(), kind: StudyKind::Kinematic, duration, fps, drivers, loads: vec![], state_loads: vec![], gravity: DVec3::ZERO }
}

fn constant_speed(joint: usize, omega: f64, fps: f64, duration: f64) -> Driver {
    let n = (duration * fps).round() as usize + 1;
    Driver { joint, samples: (0..n).map(|i| omega * i as f64 / fps).collect() }
}

const R: f64 = 40.0;
const L: f64 = 130.0;

/// Block (ground) 0, crank 1, rod 2, piston 3. Crank about X, bore along Z, as built at TDC.
fn slider_crank() -> Mechanism {
    Mechanism {
        name: "sc".into(),
        bodies: vec![body("block"), body("crank"), body("rod"), body("piston")],
        ground: Some(0),
        joints: vec![
            joint("main", JointKind::Revolute, 0, 1, DVec3::ZERO, DVec3::X),
            joint("pin", JointKind::Revolute, 1, 2, DVec3::new(0.0, 0.0, R), DVec3::X),
            joint("wrist", JointKind::Revolute, 2, 3, DVec3::new(0.0, 0.0, R + L), DVec3::X),
            joint("bore", JointKind::Slider, 0, 3, DVec3::new(0.0, 0.0, R + L), DVec3::Z),
        ],
        couplings: vec![],
    }
}

fn piston_z(theta: f64) -> f64 {
    R * theta.cos() + (L * L - R * R * theta.sin().powi(2)).sqrt()
}

#[test]
fn slider_crank_matches_closed_form_over_a_turn() {
    let m = slider_crank();
    assert_eq!(mobility(&m), 1);
    let s = study(vec![constant_speed(0, 2.0 * PI, 120.0, 1.0)], 120.0, 1.0);
    let frames = run(&m, &s).unwrap();
    assert_eq!(frames.len(), 121);
    for f in &frames {
        let theta = 2.0 * PI * f.time;
        let expect = piston_z(theta) - (R + L);
        assert!((f.joint_values[3] - expect).abs() < 1e-9, "t {} slider {} vs {}", f.time, f.joint_values[3], expect);
        let wrist = f.bodies[3].transform_point3(DVec3::new(0.0, 0.0, R + L));
        assert!((wrist.z - piston_z(theta)).abs() < 1e-9 && wrist.y.abs() < 1e-9);
        assert!((f.joint_values[0] - theta).abs() < 1e-9, "unwrapped crank angle");
        assert!(f.residual < 1e-9, "residual {}", f.residual);
    }
}

#[test]
fn four_bar_follows_its_branch() {
    let (a, b, c, d) = (40.0, 120.0, 80.0, 100.0);
    let o4 = DVec3::new(d, 0.0, 0.0);
    let t0 = PI / 3.0;
    let crank_pin = |t: f64| DVec3::new(a * t.cos(), a * t.sin(), 0.0);
    // Circle intersection |B - A| = b, |B - O4| = c, on the side `side` of A->O4.
    let coupler_pin = |aa: DVec3, side: f64| {
        let e = o4 - aa;
        let dist = e.length();
        let x = (b * b - c * c + dist * dist) / (2.0 * dist);
        let h = (b * b - x * x).sqrt();
        let n = DVec3::new(-e.y, e.x, 0.0) / dist;
        aa + e / dist * x + n * h * side
    };
    let b0 = coupler_pin(crank_pin(t0), 1.0);
    let m = Mechanism {
        name: "4bar".into(),
        bodies: vec![body("ground"), body("crank"), body("coupler"), body("rocker")],
        ground: Some(0),
        joints: vec![
            joint("crank", JointKind::Revolute, 0, 1, DVec3::ZERO, DVec3::Z),
            joint("a", JointKind::Revolute, 1, 2, crank_pin(t0), DVec3::Z),
            joint("b", JointKind::Revolute, 2, 3, b0, DVec3::Z),
            joint("rocker", JointKind::Revolute, 0, 3, o4, DVec3::Z),
        ],
        couplings: vec![],
    };
    assert_eq!(mobility(&m), 1);
    let s = study(vec![constant_speed(0, 2.0 * PI, 90.0, 1.0)], 90.0, 1.0);
    let frames = run(&m, &s).unwrap();
    for f in &frames {
        let t = t0 + 2.0 * PI * f.time;
        let expect = coupler_pin(crank_pin(t), 1.0);
        let got = f.bodies[3].transform_point3(b0);
        assert!((got - expect).length() < 1e-9, "t {}: {got} vs {expect}", f.time);
        assert!(f.residual < 1e-9);
    }
    // Driving the rocker far past its swing cannot be reached.
    match solve(&m, &[(3, 1.5)], None) {
        Err(MotionError::Unreachable { .. }) => {}
        other => panic!("expected Unreachable, got {other:?}"),
    }
    // Driving crank and rocker together over-constrains it.
    match solve(&m, &[(0, 0.5), (3, 0.5)], None) {
        Err(MotionError::Overconstrained(_)) => {}
        other => panic!("expected Overconstrained, got {other:?}"),
    }
}

/// 90-degree cross-plane V8: block 0, crank 1, rods 2..10, pistons 10..18.
fn v8(stroke_r: f64, rod: f64) -> (Mechanism, Vec<(DVec3, DVec3, f64)>) {
    let mut bodies = vec![body("block"), body("crank")];
    bodies.extend((0..8).map(|i| body(&format!("rod {}", i + 1))));
    bodies.extend((0..8).map(|i| body(&format!("piston {}", i + 1))));
    let mut joints = vec![joint("main", JointKind::Revolute, 0, 1, DVec3::ZERO, DVec3::X)];
    let throws = [0.0f64, 90.0, 270.0, 180.0];
    let mut cyl = Vec::new();
    for i in 0..8 {
        let k = i / 2;
        let phi = throws[k].to_radians();
        let beta = if i % 2 == 0 { PI / 4.0 } else { -PI / 4.0 };
        let x = 100.0 * k as f64 + if i % 2 == 0 { -10.0 } else { 10.0 };
        let pin = DVec3::new(x, -stroke_r * phi.sin(), stroke_r * phi.cos());
        let dir = DVec3::new(0.0, beta.sin(), beta.cos());
        let t0 = wrist_t(pin, dir, rod);
        let wrist = DVec3::new(x, 0.0, 0.0) + dir * t0;
        joints.push(joint(&format!("pin {}", i + 1), JointKind::Revolute, 1, 2 + i, pin, DVec3::X));
        joints.push(joint(&format!("wrist {}", i + 1), JointKind::Revolute, 2 + i, 10 + i, wrist, DVec3::X));
        joints.push(joint(&format!("bore {}", i + 1), JointKind::Slider, 0, 10 + i, wrist, dir));
        cyl.push((pin, dir, t0));
    }
    (Mechanism { name: "v8".into(), bodies, ground: Some(0), joints, couplings: vec![] }, cyl)
}

/// Distance along the bore line (through the crank axis) to the wrist for a pin position.
fn wrist_t(pin: DVec3, dir: DVec3, rod: f64) -> f64 {
    let p = DVec3::new(0.0, pin.y, pin.z);
    let pd = p.dot(dir);
    pd + (rod * rod - p.length_squared() + pd * pd).sqrt()
}

#[test]
fn v8_crank_closes_every_loop_fast() {
    let (m, cyl) = v8(43.0, 152.0);
    assert_eq!(mobility(&m), 1);
    let rpm = 3000.0;
    let omega = rpm / 60.0 * 2.0 * PI;
    let s = study(vec![constant_speed(0, omega, 60.0, 2.0)], 60.0, 2.0);
    let t = std::time::Instant::now();
    let frames = run(&m, &s).unwrap();
    let ms = t.elapsed().as_secs_f64() * 1e3;
    eprintln!("v8: {} frames at {rpm} rpm in {ms:.1} ms", frames.len());
    assert_eq!(frames.len(), 121);
    for f in &frames {
        assert!(f.residual < 1e-9, "residual {}", f.residual);
        let th = omega * f.time;
        for (i, &(pin, dir, t0)) in cyl.iter().enumerate() {
            let rot = DMat3::from_rotation_x(th);
            let expect = wrist_t(rot * pin, dir, 152.0) - t0;
            assert!((f.joint_values[3 + 3 * i] - expect).abs() < 1e-9, "cyl {i} t {}", f.time);
        }
    }
    #[cfg(not(debug_assertions))]
    assert!(ms < 100.0, "v8 solve took {ms:.1} ms");
}

#[test]
fn camshaft_turns_at_half_speed() {
    let mut m = slider_crank();
    m.bodies.push(body("cam"));
    m.joints.push(joint("cam", JointKind::Revolute, 0, 4, DVec3::new(0.0, 60.0, 200.0), DVec3::X));
    m.couplings.push(Coupling { name: "cam drive".into(), driver: 0, driven: 4, ratio: 0.5, offset: 0.0 });
    assert_eq!(mobility(&m), 1);
    let s = study(vec![constant_speed(0, 2.0 * PI, 30.0, 2.0)], 30.0, 2.0);
    let frames = run(&m, &s).unwrap();
    let lobe = DVec3::new(0.0, 60.0, 230.0);
    for f in &frames {
        let crank = 2.0 * PI * f.time;
        assert!((f.joint_values[4] - 0.5 * crank).abs() < 1e-9, "cam {} vs {}", f.joint_values[4], 0.5 * crank);
        let expect = DVec3::new(0.0, 60.0, 200.0) + DMat3::from_rotation_x(0.5 * crank) * DVec3::new(0.0, 0.0, 30.0);
        assert!((f.bodies[4].transform_point3(lobe) - expect).length() < 1e-9);
    }
}

fn pendulum() -> Mechanism {
    Mechanism {
        name: "pendulum".into(),
        bodies: vec![body("frame"), body("bob")],
        ground: Some(0),
        joints: vec![joint("pivot", JointKind::Revolute, 0, 1, DVec3::ZERO, DVec3::X)],
        couplings: vec![],
    }
}

#[test]
fn pendulum_driver_effort_is_textbook() {
    let m = pendulum();
    let (mass, len, icom, alpha, g) = (2.0, 0.5, 0.01, 3.0, 9.81);
    let fps = 100.0;
    let n = 101;
    let mut s = study(vec![Driver { joint: 0, samples: (0..n).map(|i| 0.5 * alpha * (i as f64 / fps).powi(2)).collect() }], fps, 1.0);
    s.gravity = DVec3::new(0.0, 0.0, -g);
    let masses = [
        MassProps { mass: 0.0, com: DVec3::ZERO, inertia: DMat3::ZERO },
        MassProps { mass, com: DVec3::new(0.0, 0.0, -len * 1000.0), inertia: DMat3::from_diagonal(DVec3::splat(icom)) },
    ];
    let frames = run(&m, &s).unwrap();
    let eff = driver_efforts(&m, &s, &frames, &masses, 0.001);
    for i in 1..n - 1 {
        let th = s.drivers[0].samples[i];
        let expect = (icom + mass * len * len) * alpha + mass * g * len * th.sin();
        assert!((eff[0][i] - expect).abs() < 1e-6 * expect.abs().max(1.0), "frame {i}: {} vs {expect}", eff[0][i]);
    }
    // Held still at 0.3 rad against a 1 N·m load on the joint: effort = m g L sin(0.3) - 1.
    let mut s2 = study(vec![Driver { joint: 0, samples: vec![0.3; 5] }], fps, 0.04);
    s2.gravity = DVec3::new(0.0, 0.0, -g);
    s2.loads.push(Load { joint: 0, samples: vec![1.0; 5] });
    let frames = run(&m, &s2).unwrap();
    let eff = driver_efforts(&m, &s2, &frames, &masses, 0.001);
    let expect = mass * g * len * 0.3f64.sin() - 1.0;
    assert!((eff[0][2] - expect).abs() < 1e-6, "{} vs {expect}", eff[0][2]);
}

#[test]
fn slider_crank_effort_balances_power() {
    // With a constant gas force on the piston and no masses, crank torque * omega = -F * piston speed.
    let m = slider_crank();
    let fps = 360.0;
    let mut s = study(vec![constant_speed(0, 2.0 * PI, fps, 1.0)], fps, 1.0);
    s.loads.push(Load { joint: 3, samples: vec![-1000.0; s.frames()] });
    let frames = run(&m, &s).unwrap();
    let masses = [MassProps { mass: 0.0, com: DVec3::ZERO, inertia: DMat3::ZERO }; 4];
    let eff = driver_efforts(&m, &s, &frames, &masses, 0.001);
    for i in [30usize, 90, 200, 300] {
        let th = 2.0 * PI * i as f64 / fps;
        let dz = -R * th.sin() - R * R * th.sin() * th.cos() / (L * L - R * R * th.sin().powi(2)).sqrt(); // mm per rad
        let expect = 1000.0 * dz * 0.001; // tau = -F * ds/dθ with F = -1000 N
        assert!((eff[0][i] - expect).abs() < 1e-6, "frame {i}: {} vs {expect}", eff[0][i]);
    }
}

#[test]
fn bad_indices_are_errors() {
    let mut m = slider_crank();
    m.joints[1].b = 9;
    assert!(matches!(solve(&m, &[], None), Err(MotionError::BadIndex(_))));
    let m = slider_crank();
    assert!(matches!(solve(&m, &[(7, 0.0)], None), Err(MotionError::BadIndex(_))));
}

#[test]
fn state_loads_match_time_loads_and_brake_opposes_speed() {
    // Two turns at 1 rev/s: a gas force that depends on crank angle over 720 degrees, given once as a
    // time load and once as a state load, gives the same effort at every frame (angles unwrapped).
    let m = slider_crank();
    let fps = 360.0;
    let gas = |a: f64| if a.rem_euclid(4.0 * PI) < PI / 2.0 { -1000.0 } else { 0.0 };
    let mut s = study(vec![constant_speed(0, 2.0 * PI, fps, 2.0)], fps, 2.0);
    let n = s.frames();
    s.loads.push(Load { joint: 3, samples: (0..n).map(|i| gas(2.0 * PI * i as f64 / fps)).collect() });
    let frames = run(&m, &s).unwrap();
    assert!((frames[n - 1].joint_values[0] - 4.0 * PI).abs() < 1e-9, "crank angle is unwrapped");
    let masses = [MassProps { mass: 0.0, com: DVec3::ZERO, inertia: DMat3::ZERO }; 4];
    let by_time = driver_efforts(&m, &s, &frames, &masses, 0.001);
    let table: Vec<f64> = (0..1440).map(|k| gas(k as f64 * 4.0 * PI / 1440.0)).collect();
    let mut s2 = s.clone();
    s2.loads.clear();
    s2.state_loads.push(pm_core::StateLoad { joint: 3, by: 0, period: 4.0 * PI, table });
    let by_state = driver_efforts(&m, &s2, &frames, &masses, 0.001);
    for i in [10usize, 80, 300, 400, 600] {
        assert!((by_time[0][i] - by_state[0][i]).abs() < 1e-6, "frame {i}: {} vs {}", by_time[0][i], by_state[0][i]);
    }
    // A brake of 0.5 N·m per rad/s at 2 pi rad/s: the driver supplies +pi N·m.
    let mut s3 = s.clone();
    s3.loads.clear();
    s3.state_loads.push(pm_core::StateLoad { joint: 0, by: 0, period: 0.0, table: vec![0.5] });
    assert_eq!(crate::damper(&s3.state_loads[0]), Some(0.5));
    let eff = driver_efforts(&m, &s3, &frames, &masses, 0.001);
    assert!((eff[0][100] - PI).abs() < 1e-6, "{}", eff[0][100]);
}
