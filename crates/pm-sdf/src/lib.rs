//! SDF evaluation of the Shape IR and meshing. CONTRACT (T0): signatures fixed, bodies owned by
//! the SDF thread.
//!
//! Fillets: inside `Shape::Fillet { r }` primitives are inset by `r` and rounded back out (box,
//! cone, extrude caps, rect profiles) and booleans become smooth booleans with radius `r`, so both
//! convex and concave edges round. Vertical edges of extruded polygons/paths stay sharp unless
//! a boolean meets them.
use pm_core::{Mesh, Shape, glam::DVec3};

mod bounds;
mod dc;
mod linalg;
mod post;
mod sdf;

/// Signed distance (negative inside) in model units. Exact where cheap, a bound otherwise.
pub fn distance(shape: &Shape, p: DVec3) -> f64 {
    sdf::Node::compile(shape).eval(p)
}

/// Compile once when querying many points of the same solid.
pub struct DistanceField(sdf::Node);

impl DistanceField {
    pub fn new(shape: &Shape) -> Self {
        Self(sdf::Node::compile(shape))
    }
    pub fn at(&self, p: DVec3) -> f64 {
        self.0.eval(p)
    }
}

/// Conservative bounds of the solid: (min, max). `None` for an empty solid.
pub fn bounds(shape: &Shape) -> Option<(DVec3, DVec3)> {
    bounds::shape(shape).filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && lo.cmple(*hi).all())
}

#[derive(Clone, Copy, Debug)]
pub struct MeshOptions {
    /// Smallest cell edge as a fraction of the bounding box diagonal (e.g. 1/256).
    pub resolution: f64,
    /// Dihedral angle in degrees above which an edge is a feature edge.
    pub crease_deg: f64,
}

impl Default for MeshOptions {
    fn default() -> Self {
        Self { resolution: 1.0 / 192.0, crease_deg: 30.0 }
    }
}

/// Most cells along one axis (bounds the octree depth).
const MAX_AXIS: f64 = 1024.0;
/// Most leaf cells visited; resolution is coarsened until the surface fits (bounds time/memory).
const MAX_LEAF_CELLS: usize = 24_000_000;

/// Mesh any shape (always works). Sharp features are preserved; `Mesh::edges` holds creases.
pub fn mesh(shape: &Shape, opts: &MeshOptions) -> Mesh {
    let Some((lo, hi)) = bounds(shape) else { return Mesh::default() };
    let ext = hi - lo;
    let diag = ext.length();
    if !(diag > 0.0) || !diag.is_finite() {
        return Mesh::default();
    }
    let node = sdf::Node::compile(shape);
    let res = if opts.resolution.is_finite() && opts.resolution > 0.0 { opts.resolution } else { 1.0 / 192.0 };
    let mut h = (diag * res.clamp(1.0 / 4096.0, 0.25)).max(ext.max_element() / MAX_AXIS);
    let crease = if opts.crease_deg.is_finite() { opts.crease_deg.clamp(1.0, 179.0) } else { 30.0 };
    for _ in 0..8 {
        let origin = lo - DVec3::splat(2.0 * h);
        let dims = [0, 1, 2].map(|a| (ext[a] / h).ceil() as i64 + 4);
        let grid = dc::Grid { node: &node, origin, h, dims };
        let blocks = grid.blocks();
        if blocks.len() * (dc::B * dc::B * dc::B) as usize > MAX_LEAF_CELLS {
            h *= 1.5;
            continue;
        }
        let raw = grid.contour(&blocks);
        return post::finish(raw, h, crease);
    }
    Mesh::default()
}

#[cfg(test)]
mod tests;
