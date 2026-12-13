//! A one-cylinder engine that runs by itself: gas loads follow the simulated crank angle
//! (`load .. by "main" over 720`), a short starter torque, a speed-proportional brake.
use pm_engine::Engine;

const SRC: &str = include_str!("one_cylinder.pmod");

/// Mean crank speed (rpm) over frames `[a, b)` from the crank angle.
fn rpm(v: &[f64], fps: f64, a: usize, b: usize) -> f64 {
    (v[b - 1] - v[a]) / ((b - 1 - a) as f64 / fps) * 60.0 / std::f64::consts::TAU
}

#[test]
fn one_cylinder_runs_by_itself() {
    let mut e = Engine::new();
    e.set_source(SRC);
    assert_eq!(e.summary().errors, 0, "{:?}", e.diagnostics());
    let r = e.run_motion("selfrun").unwrap();
    let fps = r.study.fps;
    let main: Vec<f64> = r.frames.iter().map(|f| f.joint_values[0]).collect();
    let n = main.len();
    let w = (fps * 0.25) as usize;
    let speeds: Vec<f64> = (0..n / w).map(|k| rpm(&main, fps, k * w, (k + 1) * w)).collect();
    eprintln!("one cylinder: mean rpm per 0.25 s {:?}; joint gap {:.3e} mm; {:.0} ms", speeds.iter().map(|s| s.round()).collect::<Vec<_>>(), r.max_residual, r.solve_ms);
    // Turns forward, never backwards by more than a few degrees.
    let lowest = main.iter().cloned().fold(f64::MAX, f64::min);
    assert!(lowest > -5f64.to_radians(), "ran backwards to {:.1} deg", lowest.to_degrees());
    assert!(main[n - 1] > 20.0 * std::f64::consts::TAU, "only {:.0} deg", main[n - 1].to_degrees());
    // Settles: the last two windows agree within 3 %, well above the starter's speed.
    let (a, b) = (speeds[speeds.len() - 2], speeds[speeds.len() - 1]);
    assert!(b > 300.0, "settled at {b:.0} rpm");
    assert!((a - b).abs() / b < 0.03, "not settled: {a:.0} then {b:.0} rpm");
    assert!(r.max_residual < 1.0, "joint gap {} mm", r.max_residual);
}
