//! Per-definition meshing: exact B-rep first, SDF fallback, panic guards, and a cache keyed by the
//! definition (a part's shape with its outer `Transform` peeled off) so an instance costs one mesh
//! transform and an unchanged definition is never rebuilt.
use glam::{DAffine3, DVec3};
use pm_brep::Brep;
use pm_core::{Backend, Mesh, Part, PartMesh, Shape};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

/// A built definition: the untransformed mesh (and exact solid when there is one).
pub struct Def {
    pub mesh: Mesh,
    pub backend: Backend,
    pub brep: Option<Brep>,
    /// Why the exact build was not used or the mesh is empty (raw reason, no part name).
    pub note: Option<String>,
    pub operand: Option<String>,
}

/// One part of the scene: its shared definition and where it sits.
#[derive(Clone)]
pub struct Inst {
    pub def: Arc<Def>,
    pub xf: DAffine3,
}

impl Inst {
    pub fn is_identity(&self) -> bool {
        self.xf == DAffine3::IDENTITY
    }
}

pub struct Entry {
    def: Arc<Def>,
    used: u64,
}

/// Definitions built so far, keyed by `key`. Entries unused for a few builds are dropped.
#[derive(Default)]
pub struct Cache {
    map: HashMap<String, Entry>,
    /// Number of definitions meshed (cache misses) since creation.
    pub builds: usize,
    generation: u64,
}

const KEEP_GENERATIONS: u64 = 8;
const MAX_ENTRIES: usize = 512;

pub struct Built {
    pub pm: PartMesh,
    pub inst: Inst,
    pub warning: Option<String>,
}

/// Peel nested outer transforms: `(placement, definition)`.
pub fn peel(shape: &Shape) -> (DAffine3, &Shape) {
    let (mut xf, mut s) = (DAffine3::IDENTITY, shape);
    while let Shape::Transform(m, c) = s {
        xf *= *m;
        s = c;
    }
    (xf, s)
}

pub fn key(inner: &Shape) -> String {
    format!("{inner:?}")
}

fn panic_msg(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown panic".into())
}

fn sane(m: &Mesh) -> bool {
    !m.is_empty() && m.positions.iter().all(|p| p.iter().all(|c| c.is_finite()))
}

fn build_def(shape: &Shape) -> Def {
    let mut note = None;
    let mut operand = None;
    let mut result: Option<(Mesh, Backend, Option<Brep>)> = None;
    if !shape.needs_sdf() {
        let tol = pm_sdf::bounds(shape).map(|(lo, hi)| ((hi - lo).length() / 2000.0).max(1e-6)).unwrap_or(0.01);
        match pm_brep::build(shape) {
            Ok(b) => {
                let m = catch_unwind(AssertUnwindSafe(|| pm_brep::tessellate(&b, tol))).unwrap_or_default();
                if sane(&m) {
                    result = Some((m, Backend::Brep, Some(b)));
                } else {
                    note = Some("B-rep tessellation was empty; used the SDF mesher".to_string());
                }
            }
            Err(e) => {
                operand = e.downcast_ref::<pm_brep::FailedOperand>().map(|o| o.key.clone());
                note = Some(format!("exact B-rep build failed ({e:#}); used the SDF mesher, STEP will be faceted"));
            }
        }
    }
    let (mesh, backend, brep) = result.unwrap_or_else(|| {
        let m = catch_unwind(AssertUnwindSafe(|| pm_sdf::mesh(shape, &pm_sdf::MeshOptions::default())))
            .map_err(|e| note = Some(format!("SDF mesher panicked: {}", panic_msg(&*e))))
            .unwrap_or_default();
        (m, Backend::Sdf, None)
    });
    // Only an SDF-only shape needs no explanation for using the SDF backend.
    if shape.needs_sdf() && !mesh.is_empty() {
        note = None;
    }
    Def { mesh, backend, brep, note, operand }
}

/// The mesh moved by `xf` (normals by the inverse transpose, winding flipped under a mirror).
pub fn place(m: &Mesh, xf: &DAffine3) -> Mesh {
    if *xf == DAffine3::IDENTITY {
        return m.clone();
    }
    let p = |v: &[f32; 3]| {
        let r = xf.transform_point3(DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64));
        [r.x as f32, r.y as f32, r.z as f32]
    };
    let nm = xf.matrix3.inverse().transpose();
    let n = |v: &[f32; 3]| {
        let r = (nm * DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64)).normalize_or_zero();
        [r.x as f32, r.y as f32, r.z as f32]
    };
    let mut indices = m.indices.clone();
    if xf.matrix3.determinant() < 0.0 {
        for t in indices.chunks_exact_mut(3) {
            t.swap(1, 2);
        }
    }
    Mesh {
        positions: m.positions.iter().map(p).collect(),
        normals: m.normals.iter().map(n).collect(),
        indices,
        edges: m.edges.iter().map(|e| [p(&e[0]), p(&e[1])]).collect(),
    }
}

fn warn_text(part: &Part, def: &Def) -> Option<String> {
    if def.mesh.is_empty() {
        Some(format!("part `{}` produced no geometry{}", part.name, def.note.as_ref().map(|w| format!(" ({w})")).unwrap_or_default()))
    } else {
        def.note.as_ref().map(|w| format!("part `{}`: {w}", part.name))
    }
}

/// Mesh every part: each distinct definition once (in parallel, never panicking), then place it.
pub fn build_all(parts: &[Part], cache: &mut Cache, previous: &[Inst], meshes: &mut [PartMesh]) -> Vec<Built> {
    cache.generation += 1;
    let gen_now = cache.generation;
    let peeled: Vec<(DAffine3, &Shape, String)> = parts
        .iter()
        .map(|p| {
            let (xf, inner) = peel(&p.shape);
            (xf, inner, key(inner))
        })
        .collect();
    // distinct missing definitions
    let mut missing: Vec<(&str, &Shape)> = vec![];
    for (_, inner, k) in &peeled {
        if !cache.map.contains_key(k) && !missing.iter().any(|(mk, _)| mk == k) {
            missing.push((k, inner));
        }
    }
    cache.builds += missing.len();
    let built: Vec<(String, Def)> = std::thread::scope(|s| {
        let handles: Vec<_> = missing
            .iter()
            .map(|(k, shape)| {
                let shape: &Shape = shape;
                (k.to_string(), std::thread::Builder::new().name("pm-mesh".into()).stack_size(64 << 20).spawn_scoped(s, move || build_def(shape)))
            })
            .collect();
        handles
            .into_iter()
            .map(|(k, h)| {
                let r = h.map_err(|e| e.to_string()).and_then(|h| h.join().map_err(|e| panic_msg(&*e)));
                let def = r.unwrap_or_else(|e| Def {
                    mesh: Mesh::default(),
                    backend: Backend::Sdf,
                    brep: None,
                    operand: None,
                    note: Some(format!("failed to build: {e}")),
                });
                (k, def)
            })
            .collect()
    });
    for (k, def) in built {
        cache.map.insert(k, Entry { def: Arc::new(def), used: gen_now });
    }
    let mut seen: std::collections::HashSet<*const Def> = Default::default();
    let out = parts
        .iter()
        .enumerate()
        .zip(peeled)
        .map(|((i, p), (xf, _, k))| {
            let e = cache.map.get_mut(&k).expect("definition was just built");
            e.used = gen_now;
            let def = e.def.clone();
            // one warning per definition, on its first instance
            let warning = if seen.insert(Arc::as_ptr(&def)) { warn_text(p, &def) } else { None };
            let inst = Inst { def: def.clone(), xf };
            let mesh = match (previous.get(i), meshes.get_mut(i)) {
                (Some(old), Some(pm)) if Arc::ptr_eq(&def, &old.def) && old.xf == xf => std::mem::take(&mut pm.mesh),
                _ => place(&def.mesh, &xf),
            };
            let pm = PartMesh { part: i, name: p.name.clone(), mesh, backend: def.backend, color: p.color, material: p.material };
            Built { pm, inst, warning }
        })
        .collect();
    cache.map.retain(|_, e| gen_now - e.used < KEEP_GENERATIONS);
    if cache.map.len() > MAX_ENTRIES {
        cache.map.retain(|_, e| e.used == gen_now);
    }
    out
}

/// Signed volume of a closed triangle mesh.
pub fn volume(m: &Mesh) -> f64 {
    let p = |i: u32| m.positions.get(i as usize).map(|v| [v[0] as f64, v[1] as f64, v[2] as f64]).unwrap_or([0.0; 3]);
    let mut v = 0.0;
    for t in m.indices.chunks_exact(3) {
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        v += a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    }
    v / 6.0
}
