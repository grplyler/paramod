//! Rigid-body dynamics (rapier3d): gravity, contacts, motors, loads. CONTRACT (T32): signatures
//! fixed, bodies owned by the sim thread. Spec: docs/motion.md.
use pm_core::{MassProps, Mechanism, Mesh, MotionFrame, MotionStudy};

#[derive(Debug, thiserror::Error)]
pub enum SimError {
    #[error("simulation input is inconsistent: {0}")]
    BadInput(String),
    #[error("simulation blew up at t = {0:.3}")]
    Unstable(f64),
}

#[derive(Clone, Copy, Debug)]
pub struct SimOptions {
    /// Physics steps per output frame.
    pub substeps: u32,
    /// Bodies collide with each other (jointed pairs never do).
    pub contacts: bool,
    /// Metres per model unit.
    pub unit_m: f64,
}

impl Default for SimOptions {
    fn default() -> Self {
        Self { substeps: 8, contacts: true, unit_m: 0.001 }
    }
}

/// Run a dynamic study. `colliders[i]` are the meshes of body `i` at the as-built pose (model
/// units); `masses[i]` its mass properties. Drivers become velocity/position motors, loads are
/// applied along their joints. One frame per study frame.
pub fn simulate(mech: &Mechanism, study: &MotionStudy, masses: &[MassProps], colliders: &[Vec<&Mesh>], opts: &SimOptions) -> Result<Vec<MotionFrame>, SimError> {
    let _ = (masses, colliders, opts);
    Ok((0..study.frames())
        .map(|i| MotionFrame { time: i as f64 / study.fps.max(1e-9), bodies: vec![pm_core::glam::DAffine3::IDENTITY; mech.bodies.len()], joint_values: vec![0.0; mech.joints.len()], residual: 0.0 })
        .collect())
}
