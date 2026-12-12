//! View frames: third-angle projection. `d` is the viewing direction, `u` points right on paper,
//! `v` points up, `u = d x v`. Depth = dot(p, d), larger is farther from the viewer.
use pm_core::glam::{DVec2, DVec3};
use pm_core::{SectionAxis, ViewKind};

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub d: DVec3,
    pub u: DVec3,
    pub v: DVec3,
}

impl Frame {
    fn from_dv(d: DVec3, v: DVec3) -> Frame {
        Frame { d, u: d.cross(v), v }
    }
    pub fn of(kind: &ViewKind) -> Frame {
        let (x, y, z) = (DVec3::X, DVec3::Y, DVec3::Z);
        match kind {
            ViewKind::Front => Self::from_dv(y, z),
            ViewKind::Back => Self::from_dv(-y, z),
            ViewKind::Left => Self::from_dv(x, z),
            ViewKind::Right => Self::from_dv(-x, z),
            ViewKind::Top => Self::from_dv(-z, y),
            ViewKind::Bottom => Self::from_dv(z, -y),
            ViewKind::Iso => {
                let d = DVec3::new(-1.0, 1.0, -1.0).normalize();
                let v = (z - d * z.dot(d)).normalize();
                Self::from_dv(d, v)
            }
            ViewKind::Section { axis, .. } => match axis {
                SectionAxis::X => Self::from_dv(-x, z),
                SectionAxis::Y => Self::from_dv(-y, z),
                SectionAxis::Z => Self::from_dv(-z, y),
            },
        }
    }
    #[inline]
    pub fn p2(&self, p: DVec3) -> DVec2 {
        DVec2::new(p.dot(self.u), p.dot(self.v))
    }
    #[inline]
    pub fn depth(&self, p: DVec3) -> f64 {
        p.dot(self.d)
    }
}
