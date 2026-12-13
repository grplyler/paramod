//! Kinematic mechanism solver: exact joint constraints, closed loops, drivers. CONTRACT (T32):
//! signatures fixed, bodies owned by the motion thread. Spec: docs/motion.md.
use pm_core::{MassProps, Mechanism, MotionFrame, MotionStudy};

#[derive(Debug, thiserror::Error)]
pub enum MotionError {
    #[error("mechanism refers to a missing body or joint: {0}")]
    BadIndex(String),
    #[error("the mechanism cannot reach this position (residual {residual:.3e} at t = {time:.3})")]
    Unreachable { time: f64, residual: f64 },
    #[error("the mechanism locks up: the drivers over-constrain it ({0})")]
    Overconstrained(String),
}

/// Degrees of freedom left after joints and couplings (from the constraint Jacobian's rank at the
/// as-built pose). 1 for a single-crank engine.
pub fn mobility(mech: &Mechanism) -> usize {
    let _ = mech;
    0
}

/// Solve one position: `driven` fixes joint values (joint index, value); the rest follow. `guess`
/// (usually the previous frame) keeps the solution on the same branch.
pub fn solve(mech: &Mechanism, driven: &[(usize, f64)], guess: Option<&MotionFrame>) -> Result<MotionFrame, MotionError> {
    let _ = (driven, guess);
    Ok(MotionFrame { time: 0.0, bodies: vec![pm_core::glam::DAffine3::IDENTITY; mech.bodies.len()], joint_values: vec![0.0; mech.joints.len()], residual: 0.0 })
}

/// Every frame of a kinematic study, each solved from the one before.
pub fn run(mech: &Mechanism, study: &MotionStudy) -> Result<Vec<MotionFrame>, MotionError> {
    (0..study.frames()).map(|i| solve(mech, &[], None).map(|mut f| { f.time = i as f64 / study.fps.max(1e-9); f })).collect()
}

/// Inverse dynamics on solved frames: the effort (N·m or N) each driver must supply per frame to
/// produce that motion against inertia, gravity and the study's loads. Negative = the mechanism
/// drives the driver (an engine making torque). `unit_m` = metres per model unit.
pub fn driver_efforts(mech: &Mechanism, study: &MotionStudy, frames: &[MotionFrame], masses: &[MassProps], unit_m: f64) -> Vec<Vec<f64>> {
    let _ = (mech, frames, masses, unit_m);
    study.drivers.iter().map(|d| vec![0.0; d.samples.len()]).collect()
}
