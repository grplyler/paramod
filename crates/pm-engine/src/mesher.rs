//! Per-part meshing: exact B-rep first, SDF fallback, panic guards.
use pm_core::{Backend, Mesh, Part, PartMesh};
use pm_brep::Brep;
use std::panic::{AssertUnwindSafe, catch_unwind};

pub struct Built {
    pub pm: PartMesh,
    pub brep: Option<Brep>,
    pub warning: Option<String>,
}

fn panic_msg(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown panic".into())
}

fn sane(m: &Mesh) -> bool {
    !m.is_empty() && m.positions.iter().all(|p| p.iter().all(|c| c.is_finite()))
}

fn one(index: usize, part: &Part) -> Built {
    let mut warning = None;
    let mut result: Option<(Mesh, Backend, Option<Brep>)> = None;
    if !part.shape.needs_sdf() {
        let tol = pm_sdf::bounds(&part.shape).map(|(lo, hi)| ((hi - lo).length() / 2000.0).max(1e-6)).unwrap_or(0.01);
        match pm_brep::build(&part.shape) {
            Ok(b) => {
                let m = catch_unwind(AssertUnwindSafe(|| pm_brep::tessellate(&b, tol))).unwrap_or_default();
                if sane(&m) {
                    result = Some((m, Backend::Brep, Some(b)));
                } else {
                    warning = Some("B-rep tessellation was empty; used the SDF mesher".to_string());
                }
            }
            Err(e) => warning = Some(format!("exact B-rep build failed ({e}); used the SDF mesher, STEP will be faceted")),
        }
    }
    let (mesh, backend, brep) = result.unwrap_or_else(|| {
        let m = catch_unwind(AssertUnwindSafe(|| pm_sdf::mesh(&part.shape, &pm_sdf::MeshOptions::default())))
            .map_err(|e| warning = Some(format!("SDF mesher panicked: {}", panic_msg(&*e))))
            .unwrap_or_default();
        (m, Backend::Sdf, None)
    });
    // Only an SDF-only shape needs no explanation for using the SDF backend.
    if part.shape.needs_sdf() {
        warning = None;
    }
    let warning = if mesh.is_empty() {
        Some(format!("part `{}` produced no geometry{}", part.name, warning.map(|w| format!(" ({w})")).unwrap_or_default()))
    } else {
        warning.map(|w| format!("part `{}`: {w}", part.name))
    };
    Built { pm: PartMesh { part: index, name: part.name.clone(), mesh, backend, color: part.color, material: part.material }, brep, warning }
}

/// Mesh every part, in parallel, never panicking.
pub fn build_all(parts: &[Part]) -> Vec<Built> {
    std::thread::scope(|s| {
        let handles: Vec<_> = parts
            .iter()
            .enumerate()
            .map(|(i, p)| std::thread::Builder::new().name("pm-mesh".into()).stack_size(64 << 20).spawn_scoped(s, move || one(i, p)))
            .collect();
        handles
            .into_iter()
            .zip(parts)
            .enumerate()
            .map(|(i, (h, p))| {
                let r = h.map_err(|e| e.to_string()).and_then(|h| h.join().map_err(|e| panic_msg(&*e)));
                r.unwrap_or_else(|e| Built {
                    pm: PartMesh { part: i, name: p.name.clone(), mesh: Mesh::default(), backend: Backend::Sdf, color: p.color, material: p.material },
                    brep: None,
                    warning: Some(format!("part `{}` failed to build: {e}", p.name)),
                })
            })
            .collect()
    })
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
