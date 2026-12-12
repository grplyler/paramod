use glam::DVec2;
use serde::{Deserialize, Serialize};

/// 2D constraint problem. Points are the unknowns (initial guesses); entities index into `points`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sketch {
    pub points: Vec<DVec2>,
    pub entities: Vec<Entity>,
    pub constraints: Vec<Constraint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Entity {
    Line { a: usize, b: usize },
    /// CCW from `start` to `end` around `center`.
    Arc { center: usize, start: usize, end: usize },
    /// Radius is an unknown too; `r` is the initial guess.
    Circle { center: usize, r: f64 },
}

/// `p*` index points, `l*`/`e*` index entities. Angles in radians.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Constraint {
    Fix { p: usize, at: DVec2 },
    Coincident { p1: usize, p2: usize },
    Horizontal { l: usize },
    Vertical { l: usize },
    Distance { p1: usize, p2: usize, d: f64 },
    DistanceX { p1: usize, p2: usize, d: f64 },
    DistanceY { p1: usize, p2: usize, d: f64 },
    PointLineDistance { p: usize, l: usize, d: f64 },
    PointOn { p: usize, e: usize },
    Midpoint { p: usize, l: usize },
    Parallel { l1: usize, l2: usize },
    Perpendicular { l1: usize, l2: usize },
    Angle { l1: usize, l2: usize, a: f64 },
    EqualLength { l1: usize, l2: usize },
    Length { l: usize, d: f64 },
    Radius { e: usize, r: f64 },
    Tangent { l: usize, e: usize },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Solution {
    pub points: Vec<DVec2>,
    /// Solved radius per entity (0 for lines).
    pub radii: Vec<f64>,
    /// Remaining degrees of freedom (0 = fully constrained).
    pub dof: usize,
    pub residual: f64,
    pub converged: bool,
}
