//! Editable form of one `sketch { }` block: what the sketch tools in the app read and write.
//! CONTRACT (T20). The source text stays the truth: `pm_lang::sketches` parses the blocks into
//! `SketchDoc`s and `pm_lang::write_sketch` prints one back. Everything refers to points and
//! entities by their names in the source.
use crate::Span;
use serde::{Deserialize, Serialize};

/// Sketch plane through the origin, moved by `offset` along its normal. (u, v, normal):
/// Xy = (X, Y, +Z), Xz = (X, Z, -Y) i.e. drawn as seen from the front, Yz = (Y, Z, +X).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SketchPlane {
    #[default]
    Xy,
    Xz,
    Yz,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SketchDoc {
    /// The `let` name the sketch is bound to.
    pub name: String,
    pub plane: SketchPlane,
    /// Plane offset as expression source ("0" when absent).
    pub offset: String,
    pub points: Vec<SkPoint>,
    pub entities: Vec<SkEntity>,
    pub constraints: Vec<SkConstraint>,
    /// Filled by `pm_lang::sketches` and `pm_lang::solve_doc`; ignored by `write_sketch`.
    pub solved: SketchSolved,
    /// Span of the whole `sketch ... { }` expression; default for a sketch not yet in the source.
    pub span: Span,
}

/// A point with its initial guess (the literal in the source; tools write solved positions back).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SkPoint {
    pub name: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkEntity {
    pub name: String,
    pub kind: SkEntityKind,
    /// Construction geometry takes part in constraints but not in the profile.
    pub construction: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SkEntityKind {
    Line { a: String, b: String },
    /// CCW from `start` to `end`.
    Arc { center: String, start: String, end: String },
    /// `r` is the initial guess.
    Circle { center: String, r: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkConstraintKind {
    Fix,
    Coincident,
    Horizontal,
    Vertical,
    Distance,
    Dx,
    Dy,
    Length,
    Parallel,
    Perpendicular,
    Angle,
    Equal,
    Radius,
    Tangent,
    On,
    Midpoint,
}

impl SkConstraintKind {
    /// True for constraints that carry a value (shown and edited as a dimension).
    pub fn is_dimension(self) -> bool {
        matches!(self, Self::Distance | Self::Dx | Self::Dy | Self::Length | Self::Angle | Self::Radius)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkConstraint {
    pub kind: SkConstraintKind,
    /// Point/entity names, in the order the language writes them.
    pub refs: Vec<String>,
    /// Dimension value as expression source, e.g. "width / 2" (also the `= [x, y]` of a fix).
    pub expr: Option<String>,
    /// `expr` evaluated with the current params (filled by `pm_lang::sketches`). Tools that change
    /// `expr` to a plain number may set this too so `solve_doc` works before the next rebuild.
    pub value: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SketchSolved {
    /// Solved position per point, same order as `SketchDoc::points`.
    pub points: Vec<[f64; 2]>,
    /// Solved radius per entity (0 for lines), same order as `SketchDoc::entities`.
    pub radii: Vec<f64>,
    /// Remaining degrees of freedom; 0 = fully constrained.
    pub dof: usize,
    pub converged: bool,
    /// The non-construction geometry forms at least one closed loop.
    pub closed: bool,
    /// Empty when fine; otherwise why it failed (conflict, bad reference, open profile).
    pub message: String,
}
