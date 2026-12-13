//! Kinematic mechanism solver: exact joint constraints, closed loops, drivers. CONTRACT (T32):
//! signatures fixed, bodies owned by the motion thread. Spec: docs/motion.md.
//!
//! Unknowns are the rigid-body poses of every moving body (see `model`); joints, couplings and
//! drivers are residual rows with analytic Jacobians, solved by Levenberg-Marquardt on block-sparse
//! normal equations (`sparse`). Each frame starts from the one before and large driver moves are
//! substepped, so the solution stays on the branch it started on.
use pm_core::{MassProps, Mechanism, MotionFrame, MotionStudy};

mod dynamics;
mod model;
mod sparse;
#[cfg(test)]
mod tests;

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
    let Ok(m) = model::Model::new(mech) else { return 0 };
    let st = m.identity_state();
    let mut rows = Vec::new();
    m.rows(&st, &vec![0.0; m.joints.len()], &[], &mut rows);
    m.nvar * 6 - model::rank(&rows, m.nvar).min(m.nvar * 6)
}

/// Solve one position: `driven` fixes joint values (joint index, value); the rest follow. `guess`
/// (usually the previous frame) keeps the solution on the same branch.
pub fn solve(mech: &Mechanism, driven: &[(usize, f64)], guess: Option<&MotionFrame>) -> Result<MotionFrame, MotionError> {
    model::Model::new(mech)?.solve(driven, guess)
}

/// Every frame of a kinematic study, each solved from the one before.
pub fn run(mech: &Mechanism, study: &MotionStudy) -> Result<Vec<MotionFrame>, MotionError> {
    let m = model::Model::new(mech)?;
    let n = study.frames();
    let fps = study.fps.max(1e-9);
    for d in &study.drivers {
        if d.samples.is_empty() {
            return Err(MotionError::BadIndex(format!("driver on joint {} has no samples", d.joint)));
        }
    }
    let mut frames: Vec<MotionFrame> = Vec::with_capacity(n);
    for i in 0..n {
        let time = i as f64 / fps;
        let driven: Vec<(usize, f64)> = study.drivers.iter().map(|d| (d.joint, d.samples[i.min(d.samples.len() - 1)])).collect();
        let mut f = m.solve(&driven, frames.last()).map_err(|e| match e {
            MotionError::Unreachable { residual, .. } => MotionError::Unreachable { time, residual },
            e => e,
        })?;
        f.time = time;
        frames.push(f);
    }
    Ok(frames)
}

/// Inverse dynamics on solved frames: the effort (N·m or N) each driver must supply per frame to
/// produce that motion against inertia, gravity and the study's loads. Negative = the mechanism
/// drives the driver (an engine making torque). `unit_m` = metres per model unit.
pub fn driver_efforts(mech: &Mechanism, study: &MotionStudy, frames: &[MotionFrame], masses: &[MassProps], unit_m: f64) -> Vec<Vec<f64>> {
    match model::Model::new(mech) {
        Ok(m) => dynamics::efforts(&m, study, frames, masses, unit_m),
        Err(_) => study.drivers.iter().map(|_| vec![0.0; frames.len()]).collect(),
    }
}

/// A speed-proportional load (a brake or damper) travels in `MotionStudy::state_loads` as a
/// `StateLoad` on its own joint (`by == joint`) with `period == 0` and a one-entry table holding
/// the coefficient `c` (N·s per model unit, or N·m·s/rad): the load is `-c * rate`. Readers that do
/// not know the convention see `StateLoad::at` return 0 for it. Returns `c` for such an entry.
pub fn damper(sl: &pm_core::StateLoad) -> Option<f64> {
    (sl.period == 0.0 && sl.by == sl.joint && sl.table.len() == 1).then(|| sl.table[0])
}
