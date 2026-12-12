use crate::Material;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Indexed triangle mesh, CCW outward, with per-vertex normals (vertices are split along sharp
/// edges so creases shade hard) and the feature edges to stroke in the viewport and in drawings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    /// Sharp/boundary edges as segments (B-rep edges, or creases over ~30 degrees on SDF meshes).
    pub edges: Vec<[[f32; 3]; 2]>,
}

impl Mesh {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
    pub fn aabb(&self) -> Option<Aabb> {
        let mut it = self.positions.iter();
        let first = *it.next()?;
        let (mut min, mut max) = (first, first);
        for p in it {
            for i in 0..3 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        Some(Aabb { min, max })
    }
}

/// Which kernel produced a part's geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backend {
    Brep,
    Sdf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartMesh {
    /// Index into `Scene::parts`.
    pub part: usize,
    pub name: String,
    pub mesh: Mesh,
    pub backend: Backend,
    pub color: [f32; 4],
    pub material: Material,
}
