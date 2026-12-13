//! Mechanisms and motion studies. CONTRACT (T32): pm-lang produces these, pm-motion (kinematics)
//! and pm-sim (dynamics) consume them, pm-engine ties them to the built parts. Spec: docs/motion.md.
//! Lengths are in the scene's unit, angles in radians, time in seconds.
use glam::{DAffine3, DMat3, DVec3};
use serde::{Deserialize, Serialize};

/// Parts that move as one rigid piece.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub name: String,
    /// Indices into `Scene::parts`.
    pub parts: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JointKind {
    /// No relative motion.
    Fixed,
    /// Rotation about the axis. Value: angle.
    Revolute,
    /// Translation along the axis. Value: distance.
    Slider,
    /// Rotation about and translation along the axis. Value: the angle (translation is free).
    Cylindrical,
    /// Rotation about the point. No value.
    Ball,
}

/// A joint between bodies `a` and `b`. `origin` and `axis` are in world space at the as-built
/// pose; both bodies carry the frame with them. The joint value is `b` relative to `a`, zero as built.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    pub name: String,
    pub kind: JointKind,
    pub a: usize,
    pub b: usize,
    pub origin: DVec3,
    /// Unit vector.
    pub axis: DVec3,
    /// Lower and upper value, if limited.
    pub limits: Option<(f64, f64)>,
}

/// `value(driven) = ratio * value(driver) + offset`: gears, belts, cam timing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Coupling {
    pub name: String,
    pub driver: usize,
    pub driven: usize,
    pub ratio: f64,
    pub offset: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mechanism {
    pub name: String,
    pub bodies: Vec<Body>,
    /// The body that does not move. Parts in no body are part of the ground.
    pub ground: Option<usize>,
    pub joints: Vec<Joint>,
    pub couplings: Vec<Coupling>,
}

/// A joint value prescribed over time, one sample per frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Driver {
    pub joint: usize,
    pub samples: Vec<f64>,
}

/// A force (N, sliders) or torque (N·m, revolutes) along a joint axis, one sample per frame,
/// acting on body `b` with the reaction on `a`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub joint: usize,
    pub samples: Vec<f64>,
}

/// A force or torque along `joint` that depends on the mechanism's state instead of on time:
/// the value is looked up from the current value of joint `by` (CONTRACT T41). This is what lets
/// a dynamic study run under its own loads, e.g. gas pressure as a function of crank angle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StateLoad {
    pub joint: usize,
    /// The joint whose value selects the load.
    pub by: usize,
    /// The table covers `by` values in `[0, period)` and repeats (radians or model units).
    pub period: f64,
    /// Evenly spaced samples over one period, linearly interpolated, wrapping at the end.
    pub table: Vec<f64>,
}

impl StateLoad {
    /// The load at joint value `v` (any real number; wraps by `period`).
    pub fn at(&self, v: f64) -> f64 {
        let n = self.table.len();
        if n == 0 || !(self.period > 0.0) {
            return 0.0;
        }
        let x = v.rem_euclid(self.period) / self.period * n as f64;
        let i = (x.floor() as usize).min(n - 1);
        let f = x - i as f64;
        self.table[i] * (1.0 - f) + self.table[(i + 1) % n] * f
    }
}

/// A speed-proportional load on a joint: `-coefficient * rate` along the joint (CONTRACT T42), with
/// the reaction on the other body. `coefficient` is N·m·s/rad for a revolute, N·s per model unit
/// for a slider; it is never negative. Used for brakes and viscous friction.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Damper {
    pub joint: usize,
    pub coefficient: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StudyKind {
    /// Positions from the drivers alone (exact, no inertia).
    #[default]
    Kinematic,
    /// Rigid-body simulation: masses, gravity, loads, contacts; drivers act as motors.
    Dynamic,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MotionStudy {
    pub name: String,
    pub kind: StudyKind,
    pub duration: f64,
    pub fps: f64,
    pub drivers: Vec<Driver>,
    pub loads: Vec<Load>,
    /// Loads that follow a joint's value rather than time.
    #[serde(default)]
    pub state_loads: Vec<StateLoad>,
    /// Speed-proportional loads (brakes) on joints.
    #[serde(default)]
    pub dampers: Vec<Damper>,
    /// m/s^2 in world axes; zero = off.
    pub gravity: DVec3,
}

impl MotionStudy {
    pub fn frames(&self) -> usize {
        (self.duration * self.fps).round().max(0.0) as usize + 1
    }
}

/// One solved instant: where every body is, relative to its as-built pose.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MotionFrame {
    pub time: f64,
    /// World transform to apply to each body's as-built geometry (identity for the ground).
    pub bodies: Vec<DAffine3>,
    /// Value of each joint (0 for ball and fixed).
    pub joint_values: Vec<f64>,
    /// Largest constraint violation left (model units); ~0 when the loops close.
    pub residual: f64,
}

/// Mass properties of one body in SI units, about its centre of mass in world axes as built.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MassProps {
    /// kg
    pub mass: f64,
    /// Centre of mass in model units.
    pub com: DVec3,
    /// kg·m^2
    pub inertia: DMat3,
}
