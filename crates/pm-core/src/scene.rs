use crate::{Diagnostic, DrawingSpec, Param, Shape};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    #[default]
    Mm,
    Cm,
    M,
    In,
    Ft,
}

impl Unit {
    pub fn to_mm(self) -> f64 {
        match self {
            Unit::Mm => 1.0,
            Unit::Cm => 10.0,
            Unit::M => 1000.0,
            Unit::In => 25.4,
            Unit::Ft => 304.8,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Unit::Mm => "mm",
            Unit::Cm => "cm",
            Unit::M => "m",
            Unit::In => "in",
            Unit::Ft => "ft",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Material {
    #[default]
    Plastic,
    Matte,
    Metal,
    Glass,
    Wood,
}

/// One named output solid. Geometry is in the scene's unit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    pub shape: Shape,
    /// Linear RGBA, 0..1.
    pub color: [f32; 4],
    pub material: Material,
}

/// Result of evaluating a model source. Always returned, even with errors (then `parts` may be
/// partial or empty and `diagnostics` says why).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub unit: Unit,
    pub params: Vec<Param>,
    pub parts: Vec<Part>,
    pub drawings: Vec<DrawingSpec>,
    pub diagnostics: Vec<Diagnostic>,
}
