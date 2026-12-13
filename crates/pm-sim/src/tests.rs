use super::*;
use pm_core::{Body, Driver, Joint, MotionStudy, StudyKind};

fn cuboid(c: [f32; 3], h: [f32; 3]) -> Mesh {
    let mut positions = Vec::new();
    for i in 0..8 {
        positions.push([c[0] + if i & 1 == 0 { -h[0] } else { h[0] }, c[1] + if i & 2 == 0 { -h[1] } else { h[1] }, c[2] + if i & 4 == 0 { -h[2] } else { h[2] }]);
    }
    // Outward-facing triangles.
    let indices = [0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5];
    Mesh { positions, indices: indices.to_vec(), ..Default::default() }
}

fn box_inertia(m: f64, h: DVec3) -> DMat3 {
    let (a, b, c) = (2.0 * h.x, 2.0 * h.y, 2.0 * h.z);
    DMat3::from_diagonal(DVec3::new(m * (b * b + c * c) / 12.0, m * (a * a + c * c) / 12.0, m * (a * a + b * b) / 12.0))
}

fn body(name: &str) -> Body {
    Body { name: name.into(), parts: vec![] }
}

fn study(duration: f64, fps: f64) -> MotionStudy {
    MotionStudy { name: "t".into(), kind: StudyKind::Dynamic, duration, fps, gravity: DVec3::new(0.0, 0.0, -9.81), ..Default::default() }
}

fn rev(name: &str, a: usize, b: usize, at: DVec3, axis: DVec3) -> Joint {
    Joint { name: name.into(), kind: JointKind::Revolute, a, b, origin: at, axis, limits: None }
}

#[test]
fn free_fall_matches_gravity() {
    let mech = Mechanism { bodies: vec![body("ball")], ..Default::default() };
    let masses = [MassProps { mass: 2.0, com: DVec3::new(0.0, 0.0, 5.0), inertia: DMat3::from_diagonal(DVec3::splat(0.01)) }];
    let opts = SimOptions { unit_m: 1.0, ..Default::default() };
    let frames = simulate(&mech, &study(1.0, 60.0), &masses, &[vec![]], &opts).unwrap();
    assert_eq!(frames.len(), 61);
    let z = frames[60].bodies[0].translation.z;
    let want = -9.81 * 0.5;
    assert!((z - want).abs() / want.abs() < 0.01, "fell {z}, expected {want}");
    assert!((frames[30].time - 0.5).abs() < 1e-12);
}

#[test]
fn unit_scaling_keeps_model_units() {
    // Same fall, model in millimetres: the transform comes back in mm.
    let mech = Mechanism { bodies: vec![body("ball")], ..Default::default() };
    let masses = [MassProps { mass: 2.0, com: DVec3::new(0.0, 0.0, 5000.0), inertia: DMat3::from_diagonal(DVec3::splat(0.01)) }];
    let frames = simulate(&mech, &study(1.0, 60.0), &masses, &[vec![]], &SimOptions::default()).unwrap();
    let z = frames[60].bodies[0].translation.z;
    assert!((z + 4905.0).abs() / 4905.0 < 0.01, "fell {z} mm");
}

#[test]
fn pendulum_period() {
    let (l, g) = (0.5, 9.81);
    let th0: f64 = 0.1;
    let com = DVec3::new(l * th0.sin(), 0.0, -l * th0.cos());
    let mech = Mechanism { bodies: vec![body("ground"), body("bob")], ground: Some(0), joints: vec![rev("pivot", 0, 1, DVec3::ZERO, DVec3::Y)], ..Default::default() };
    let masses = [MassProps { mass: 1.0, com: DVec3::ZERO, inertia: DMat3::IDENTITY }, MassProps { mass: 1.0, com: com, inertia: DMat3::from_diagonal(DVec3::splat(1e-6)) }];
    let opts = SimOptions { unit_m: 1.0, contacts: false, ..Default::default() };
    let frames = simulate(&mech, &study(4.0, 120.0), &masses, &[vec![], vec![]], &opts).unwrap();
    // Upward zero crossings of the bob's x position, interpolated.
    let xs: Vec<f64> = frames.iter().map(|f| (f.bodies[1].matrix3 * com + f.bodies[1].translation).x).collect();
    let mut crossings = Vec::new();
    for i in 1..xs.len() {
        if xs[i - 1] < 0.0 && xs[i] >= 0.0 {
            let f = -xs[i - 1] / (xs[i] - xs[i - 1]);
            crossings.push((i as f64 - 1.0 + f) / 120.0);
        }
    }
    assert!(crossings.len() >= 3, "{crossings:?}");
    let period = (crossings.last().unwrap() - crossings[0]) / (crossings.len() - 1) as f64;
    let want = 2.0 * std::f64::consts::PI * (l / g).sqrt() * (1.0 + th0 * th0 / 16.0);
    assert!((period - want).abs() / want < 0.02, "period {period}, expected {want}");
}

#[test]
fn box_rests_on_ground() {
    let mech = Mechanism { bodies: vec![body("ground"), body("box")], ground: Some(0), ..Default::default() };
    let h = DVec3::splat(0.1);
    let masses = [MassProps { mass: 1.0, com: DVec3::ZERO, inertia: DMat3::IDENTITY }, MassProps { mass: 1.0, com: DVec3::new(0.0, 0.0, 0.1), inertia: box_inertia(1.0, h) }];
    let ground = cuboid([0.0, 0.0, -0.5], [2.0, 2.0, 0.5]);
    let bx = cuboid([0.0, 0.0, 0.1], [0.1, 0.1, 0.1]);
    let opts = SimOptions { unit_m: 1.0, ..Default::default() };
    let frames = simulate(&mech, &study(2.0, 60.0), &masses, &[vec![&ground], vec![&bx]], &opts).unwrap();
    let f = frames.last().unwrap();
    assert!(f.bodies[1].translation.length() < 1e-3, "drifted {:?}", f.bodies[1].translation);
    assert!(DQuat::from_mat3(&f.bodies[1].matrix3).angle_between(DQuat::IDENTITY) < 1e-2);
}

#[test]
fn box_dropped_lands_on_ground() {
    let mech = Mechanism { bodies: vec![body("ground"), body("box")], ground: Some(0), ..Default::default() };
    let h = DVec3::splat(0.1);
    let masses = [MassProps { mass: 1.0, com: DVec3::ZERO, inertia: DMat3::IDENTITY }, MassProps { mass: 1.0, com: DVec3::new(0.0, 0.0, 0.5), inertia: box_inertia(1.0, h) }];
    let ground = cuboid([0.0, 0.0, -0.5], [2.0, 2.0, 0.5]);
    let bx = cuboid([0.0, 0.0, 0.5], [0.1, 0.1, 0.1]);
    let opts = SimOptions { unit_m: 1.0, ..Default::default() };
    let frames = simulate(&mech, &study(2.0, 60.0), &masses, &[vec![&ground], vec![&bx]], &opts).unwrap();
    let z = frames.last().unwrap().bodies[1].translation.z;
    assert!((z + 0.4).abs() < 5e-3, "rests at z offset {z}, expected -0.4");
}

/// Crank-slider in the XZ plane, millimetres, motor-driven at 300 rpm.
fn slider_crank(contacts: bool) -> (Mechanism, MotionStudy, Vec<MassProps>) {
    let (r, l) = (50.0, 150.0);
    let mech = Mechanism {
        name: "sc".into(),
        bodies: vec![body("block"), body("crank"), body("rod"), body("piston")],
        ground: Some(0),
        joints: vec![
            rev("main", 0, 1, DVec3::ZERO, DVec3::Y),
            rev("pin", 1, 2, DVec3::new(r, 0.0, 0.0), DVec3::Y),
            rev("wrist", 2, 3, DVec3::new(r + l, 0.0, 0.0), DVec3::Y),
            Joint { name: "bore".into(), kind: JointKind::Slider, a: 0, b: 3, origin: DVec3::new(r + l, 0.0, 0.0), axis: DVec3::X, limits: None },
        ],
        couplings: vec![],
    };
    let m = |x: f64| MassProps { mass: 0.2, com: DVec3::new(x, 0.0, 0.0), inertia: DMat3::from_diagonal(DVec3::new(1e-5, 3e-4, 3e-4)) };
    let masses = vec![MassProps { mass: 1.0, com: DVec3::ZERO, inertia: DMat3::IDENTITY }, m(r / 2.0), m(r + l / 2.0), m(r + l)];
    let n = 61;
    let omega = 2.0 * std::f64::consts::PI * 5.0;
    let samples: Vec<f64> = (0..n).map(|i| omega * i as f64 / 60.0).collect();
    let mut st = study(1.0, 60.0);
    st.drivers = vec![Driver { joint: 0, samples }];
    let _ = contacts;
    (mech, st, masses)
}

#[test]
fn slider_crank_closes_under_motor() {
    let (mech, st, masses) = slider_crank(false);
    let opts = SimOptions { contacts: false, ..Default::default() };
    let frames = simulate(&mech, &st, &masses, &[vec![], vec![], vec![], vec![]], &opts).unwrap();
    let (r, l) = (50.0f64, 150.0f64);
    let mut worst = 0.0f64;
    for f in &frames {
        let th = f.joint_values[0];
        let want = r * th.cos() + (l * l - (r * th.sin()).powi(2)).sqrt() - (r + l);
        // Independent check from the body transforms: wrist point on the rod vs the piston.
        let wrist = DVec3::new(r + l, 0.0, 0.0);
        let on_rod = f.bodies[2].transform_point3(wrist);
        let on_piston = f.bodies[3].transform_point3(wrist);
        let pin_on_crank = f.bodies[1].transform_point3(DVec3::new(r, 0.0, 0.0));
        let pin_on_rod = f.bodies[2].transform_point3(DVec3::new(r, 0.0, 0.0));
        let errs = [(on_rod - on_piston).length(), (pin_on_crank - pin_on_rod).length(), (f.bodies[3].translation.x - want).abs(), (f.joint_values[3] - want).abs(), f.bodies[3].translation.y.abs(), f.residual];
        if errs.iter().any(|e| *e > worst) { eprintln!("t={:.3} th={:.3} errs={errs:?}", f.time, th); }
        for e in errs { worst = worst.max(e); }
    }
    assert!(worst < 0.5, "loop error {worst} mm");
    // The crank really turned five revolutions under the motor.
    let th = frames.last().unwrap().joint_values[0];
    assert!((th - 2.0 * std::f64::consts::PI * 5.0).abs() < 0.05, "crank angle {th}");
}

#[test]
fn deterministic() {
    let (mech, st, masses) = slider_crank(false);
    let opts = SimOptions { contacts: false, ..Default::default() };
    let a = simulate(&mech, &st, &masses, &[vec![], vec![], vec![], vec![]], &opts).unwrap();
    let b = simulate(&mech, &st, &masses, &[vec![], vec![], vec![], vec![]], &opts).unwrap();
    assert_eq!(a, b);
}

#[test]
fn bad_input_is_an_error() {
    let mech = Mechanism { bodies: vec![body("a")], ..Default::default() };
    let masses = [MassProps { mass: 0.0, com: DVec3::ZERO, inertia: DMat3::IDENTITY }];
    assert!(matches!(simulate(&mech, &study(1.0, 10.0), &masses, &[vec![]], &SimOptions::default()), Err(SimError::BadInput(_))));
    assert!(matches!(simulate(&mech, &study(1.0, 10.0), &[], &[vec![]], &SimOptions::default()), Err(SimError::BadInput(_))));
}

#[test]
fn absurd_load_is_unstable() {
    let mech = Mechanism {
        bodies: vec![body("ground"), body("slide")],
        ground: Some(0),
        joints: vec![Joint { name: "s".into(), kind: JointKind::Slider, a: 0, b: 1, origin: DVec3::ZERO, axis: DVec3::X, limits: None }],
        ..Default::default()
    };
    let masses = [MassProps { mass: 1.0, com: DVec3::ZERO, inertia: DMat3::IDENTITY }, MassProps { mass: 1e-3, com: DVec3::ZERO, inertia: DMat3::from_diagonal(DVec3::splat(1e-9)) }];
    let mut st = study(1200.0, 1.0);
    st.loads = vec![pm_core::Load { joint: 0, samples: vec![1e12; 1201] }];
    let opts = SimOptions { unit_m: 1.0, contacts: false, ..Default::default() };
    let r = simulate(&mech, &st, &masses, &[vec![], vec![]], &opts);
    assert!(matches!(r, Err(SimError::Unstable(_))), "{:?}", r.map(|f| f.len()));
}

#[test]
fn coupling_follows_driver() {
    let mech = Mechanism {
        name: "gears".into(),
        bodies: vec![body("ground"), body("a"), body("b")],
        ground: Some(0),
        joints: vec![rev("a", 0, 1, DVec3::ZERO, DVec3::Z), rev("b", 0, 2, DVec3::new(0.1, 0.0, 0.0), DVec3::Z)],
        couplings: vec![pm_core::Coupling { name: "mesh".into(), driver: 0, driven: 1, ratio: -0.5, offset: 0.0 }],
    };
    let m = |x: f64| MassProps { mass: 0.1, com: DVec3::new(x, 0.0, 0.0), inertia: DMat3::from_diagonal(DVec3::splat(1e-4)) };
    let masses = [MassProps { mass: 1.0, com: DVec3::ZERO, inertia: DMat3::IDENTITY }, m(0.0), m(0.1)];
    let mut st = study(1.0, 60.0);
    st.gravity = DVec3::ZERO;
    st.drivers = vec![Driver { joint: 0, samples: (0..61).map(|i| 2.0 * i as f64 / 60.0).collect() }];
    let opts = SimOptions { unit_m: 1.0, contacts: false, ..Default::default() };
    let f = simulate(&mech, &st, &masses, &[vec![], vec![], vec![]], &opts).unwrap();
    let l = f.last().unwrap();
    assert!((l.joint_values[0] - 2.0).abs() < 0.01, "{:?}", l.joint_values);
    assert!((l.joint_values[1] + 1.0).abs() < 0.02, "{:?}", l.joint_values);
}

#[test]
fn concave_body_is_decomposed_and_rests() {
    // An L-shaped block (two cuboids merged into one mesh) standing on the ground.
    let mech = Mechanism { bodies: vec![body("ground"), body("ell")], ground: Some(0), ..Default::default() };
    let ground = cuboid([0.0, 0.0, -0.5], [2.0, 2.0, 0.5]);
    let a = cuboid([0.0, 0.0, 0.1], [0.3, 0.1, 0.1]);
    let b = cuboid([-0.2, 0.0, 0.3], [0.1, 0.1, 0.1]);
    let mut ell = a.clone();
    let off = ell.positions.len() as u32;
    ell.positions.extend(b.positions.iter().copied());
    ell.indices.extend(b.indices.iter().map(|i| i + off));
    let masses = [MassProps { mass: 1.0, com: DVec3::ZERO, inertia: DMat3::IDENTITY }, MassProps { mass: 2.0, com: DVec3::new(-0.05, 0.0, 0.17), inertia: box_inertia(2.0, DVec3::new(0.3, 0.1, 0.15)) }];
    let opts = SimOptions { unit_m: 1.0, ..Default::default() };
    let f = simulate(&mech, &study(1.5, 60.0), &masses, &[vec![&ground], vec![&ell]], &opts).unwrap();
    assert!(f.last().unwrap().bodies[1].translation.length() < 5e-3, "{:?}", f.last().unwrap().bodies[1].translation);
}

/// A wheel on an axle: a state load that pushes only over the first half turn of every turn, and
/// a brake. The wheel runs forward, and settles where the brake absorbs the mean torque:
/// mean torque T/2 = c * omega, 1 / 0.04 = 25 rad/s.
#[test]
fn state_load_and_brake_settle() {
    use pm_core::StateLoad;
    let mech = Mechanism { bodies: vec![body("ground"), body("wheel")], ground: Some(0), joints: vec![rev("axle", 0, 1, DVec3::ZERO, DVec3::Y)], ..Default::default() };
    let inertia = DMat3::from_diagonal(DVec3::new(0.01, 0.02, 0.01));
    let masses = [MassProps { mass: 1.0, com: DVec3::ZERO, inertia: DMat3::IDENTITY }, MassProps { mass: 1.0, com: DVec3::ZERO, inertia }];
    let tau = std::f64::consts::TAU;
    let push = StateLoad { joint: 0, by: 0, period: tau, table: (0..360).map(|k| if k < 180 { 2.0 } else { 0.0 }).collect() };
    let brake = pm_core::Damper { joint: 0, coefficient: 0.04 };
    let mut st = study(4.0, 200.0);
    st.gravity = DVec3::ZERO;
    st.state_loads = vec![push];
    st.dampers = vec![brake];
    let opts = SimOptions { unit_m: 1.0, contacts: false, ..Default::default() };
    let f = simulate(&mech, &st, &masses, &[vec![], vec![]], &opts).unwrap();
    let v: Vec<f64> = f.iter().map(|f| f.joint_values[0]).collect();
    assert!(v.windows(2).all(|w| w[1] >= w[0] - 1e-9), "turned backwards");
    let omega = (v[800] - v[600]) / 1.0;
    assert!((omega - 25.0).abs() / 25.0 < 0.03, "settled at {omega} rad/s, expected 25");
}
