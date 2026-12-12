use glam::{DVec2, DVec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DraftStyle {
    /// ISO-like: filled arrows, mm decimals, third-angle projection, centerlines.
    #[default]
    Mechanical,
    /// Tick terminators, feet-inches fractions, elevation/plan naming, like ~/code/backdrop sheets.
    Architectural,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SheetSize {
    A4,
    A3,
    A2,
    A1,
    /// 8.5 x 11 in landscape: the default sheet.
    #[default]
    Letter,
    Tabloid,
    ArchC,
    ArchD,
}

impl SheetSize {
    pub const ALL: [SheetSize; 8] =
        [SheetSize::A4, SheetSize::A3, SheetSize::A2, SheetSize::A1, SheetSize::Letter, SheetSize::Tabloid, SheetSize::ArchC, SheetSize::ArchD];

    /// The name used in `sheet` lines and on the command line ("Letter", "A3", "ArchD").
    pub fn name(self) -> &'static str {
        match self {
            SheetSize::A4 => "A4",
            SheetSize::A3 => "A3",
            SheetSize::A2 => "A2",
            SheetSize::A1 => "A1",
            SheetSize::Letter => "Letter",
            SheetSize::Tabloid => "Tabloid",
            SheetSize::ArchC => "ArchC",
            SheetSize::ArchD => "ArchD",
        }
    }

    /// Parse a sheet name, ignoring case ("letter", "a3", "archd").
    pub fn parse(s: &str) -> Option<SheetSize> {
        Self::ALL.into_iter().find(|z| z.name().eq_ignore_ascii_case(s.trim()))
    }

    /// Landscape size in millimetres.
    pub fn mm(self) -> (f64, f64) {
        match self {
            SheetSize::A4 => (297.0, 210.0),
            SheetSize::A3 => (420.0, 297.0),
            SheetSize::A2 => (594.0, 420.0),
            SheetSize::A1 => (841.0, 594.0),
            SheetSize::Letter => (279.4, 215.9),
            SheetSize::Tabloid => (431.8, 279.4),
            SheetSize::ArchC => (609.6, 457.2),
            SheetSize::ArchD => (914.4, 609.6),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SectionAxis {
    X,
    Y,
    Z,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ViewKind {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    Iso,
    /// Cut by the plane `axis = offset`, looking down the negative axis.
    Section { label: String, axis: SectionAxis, offset: f64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DimMode {
    /// Overall and feature dimensions placed automatically, collision-aware.
    #[default]
    Auto,
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewSpec {
    pub kind: ViewKind,
    pub label: Option<String>,
    /// Overrides the sheet scale for this view (detail views).
    pub scale: Option<f64>,
    pub hidden_lines: bool,
    pub dims: DimMode,
}

/// A `drawing` block from the model source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrawingSpec {
    pub name: String,
    pub title: String,
    pub sheet: SheetSize,
    /// The source has a `sheet` line (so a user-set default sheet does not override it).
    #[serde(default)]
    pub sheet_set: bool,
    /// Paper/model, e.g. 0.5 for 1:2. `None` = pick a standard scale that fits.
    pub scale: Option<f64>,
    pub style: DraftStyle,
    pub views: Vec<ViewSpec>,
    pub notes: Vec<String>,
}

/// One projected view in model units: pm-draft produces it, pm-sheet lays it out and annotates it.
/// 2D point = (dot(p - origin, u), dot(p - origin, v)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewGeom {
    pub spec: ViewSpec,
    pub origin: DVec3,
    pub u: DVec3,
    pub v: DVec3,
    pub visible: Vec<[DVec2; 2]>,
    pub hidden: Vec<[DVec2; 2]>,
    /// Closed loops of cut material in section views (to hatch); empty otherwise.
    pub cut_loops: Vec<Vec<DVec2>>,
    /// Circles/arcs seen face-on: (center, radius), for centre marks and diameter dimensions.
    pub circles: Vec<(DVec2, f64)>,
    pub min: DVec2,
    pub max: DVec2,
}
