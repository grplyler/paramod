use glam::{DAffine2, DAffine3, DVec2, DVec3};
use serde::{Deserialize, Serialize};

/// Closed 2D region in the XY plane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Profile {
    /// Centered on the origin.
    Rect { half: DVec2, radius: f64 },
    /// Centered on the origin.
    Circle { r: f64 },
    /// Simple polygon, either winding.
    Polygon(Vec<DVec2>),
    /// Closed path of lines and arcs.
    Path(Path2),
    Union(Vec<Profile>),
    Diff(Box<Profile>, Vec<Profile>),
    Inter(Vec<Profile>),
    /// Positive grows, negative shrinks; corners round.
    Offset(Box<Profile>, f64),
    Transform(DAffine2, Box<Profile>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Path2 {
    pub start: DVec2,
    pub segs: Vec<Seg2>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Seg2 {
    Line { to: DVec2 },
    Arc { to: DVec2, center: DVec2, ccw: bool },
}

/// Axial through cutter with an optional seat on the +Z side of the stock.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hole {
    pub radius: f64,
    pub height: f64,
    pub seat: f64,
    pub depth: f64,
    pub tapered: bool,
}

impl Hole {
    /// Extend the tool beyond both faces to avoid coincident caps on general cuts.
    pub fn overrun(self) -> f64 {
        self.height * 0.01
    }

    pub fn tool_wall(self) -> Vec<DVec2> {
        let mut wall = self.wall();
        wall[0].y = -self.overrun();
        if self.tapered {
            wall.push(DVec2::new(self.seat, self.height + self.overrun()));
        } else {
            wall.last_mut().unwrap().y += self.overrun();
        }
        wall
    }

    /// Bottom to top meridian, clipped to the nominal thickness.
    pub fn wall(self) -> Vec<DVec2> {
        let mut p = vec![DVec2::new(self.radius, 0.0)];
        if self.depth > 0.0 {
            p.push(DVec2::new(self.radius, self.height - self.depth));
            if !self.tapered {
                p.push(DVec2::new(self.seat, self.height - self.depth));
            }
        }
        p.push(DVec2::new(self.seat, self.height));
        p
    }
}

/// Solid feature tree: the single geometry IR. Every backend (SDF mesher, B-rep/STEP) consumes this.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Hole(Hole),
    /// Single-start helical V thread, major radius and signed pitch (negative for left hand).
    Thread {
        radius: f64,
        pitch: f64,
        depth: f64,
        h: f64,
    },
    /// Centered on the origin.
    Box { half: DVec3 },
    /// Centered on the origin.
    Sphere { r: f64 },
    /// Axis +Z, from z=0 to z=h. `r1` at the bottom, `r2` at the top (cylinder when equal).
    Cone { r1: f64, r2: f64, h: f64 },
    /// Around the Z axis, centered on the origin. `major` ring radius, `minor` tube radius.
    Torus { major: f64, minor: f64 },
    /// Profile in XY swept from z=0 to z=h. `twist` radians over the height, `scale` at the top.
    Extrude { profile: Profile, h: f64, twist: f64, scale: f64 },
    /// Profile read as (radius, z), x >= 0, swept `angle` radians around Z.
    Revolve { profile: Profile, angle: f64 },
    Union(Vec<Shape>),
    Diff(Box<Shape>, Vec<Shape>),
    Inter(Vec<Shape>),
    Transform(DAffine3, Box<Shape>),
    /// Round every edge by `r` (convex and concave). SDF only.
    Fillet { r: f64, child: Box<Shape> },
    /// Hollow to wall thickness `t`, measured inward. SDF only.
    Shell { t: f64, child: Box<Shape> },
    /// Grow (d > 0) or shrink the solid. SDF only.
    Offset { d: f64, child: Box<Shape> },
    /// Smooth union with blend radius `k`. SDF only.
    Blend { k: f64, children: Vec<Shape> },
}

impl Shape {
    /// True when the tree has an op only the SDF backend can build (fillet, shell, offset, blend,
    /// twisted or tapered extrude).
    pub fn needs_sdf(&self) -> bool {
        match self {
            Shape::Thread { .. } | Shape::Fillet { .. } | Shape::Shell { .. } | Shape::Offset { .. } | Shape::Blend { .. } => true,
            Shape::Extrude { twist, scale, .. } => *twist != 0.0 || *scale != 1.0,
            Shape::Union(c) | Shape::Inter(c) => c.iter().any(Shape::needs_sdf),
            Shape::Diff(a, c) => a.needs_sdf() || c.iter().any(Shape::needs_sdf),
            Shape::Transform(_, c) => c.needs_sdf(),
            _ => false,
        }
    }
}
