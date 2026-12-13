//! V8 exterior check: renders from four quarters and counts moving-part vertices inside the static
//! exterior parts over the `show` cycle. `cargo run --release -p pm-engine --example v8_views [out_dir]`
use glam::Vec3;
use pm_engine::Engine;
use pm_render::{Backdrop, Camera, RenderOptions, Renderer, ViewPreset};

const V8: &str = include_str!("../../../examples/v8.pmod");
const EXTERIOR: [&str; 6] = ["valve cover", "exhaust manifold", "intake manifold", "plenum", "timing cover", "oil pan"];

/// Inside a closed triangle mesh: parity of crossings along +X, agreed by two slightly different rays.
fn inside(p: Vec3, pos: &[Vec3], idx: &[u32]) -> bool {
    let cast = |d: Vec3| {
        let mut n = 0;
        for t in idx.chunks_exact(3) {
            let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
            let (e1, e2) = (b - a, c - a);
            let h = d.cross(e2);
            let det = e1.dot(h);
            if det.abs() < 1e-9 {
                continue;
            }
            let s = p - a;
            let u = s.dot(h) / det;
            let q = s.cross(e1);
            let v = d.dot(q) / det;
            if u < 0.0 || v < 0.0 || u + v > 1.0 {
                continue;
            }
            if e2.dot(q) / det > 0.0 {
                n += 1;
            }
        }
        n % 2 == 1
    };
    cast(Vec3::new(1.0, 0.0123, 0.0071).normalize()) && cast(Vec3::new(1.0, -0.0091, 0.0157).normalize())
}

fn main() -> anyhow::Result<()> {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "out/T41".into()));
    std::fs::create_dir_all(&dir)?;
    let mut e = Engine::new();
    let t = std::time::Instant::now();
    e.set_source(V8);
    eprintln!("build {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    for d in e.diagnostics() {
        eprintln!("{:?}: {}", d.severity, d.message);
    }
    let meshes = e.meshes();
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for b in meshes.iter().filter_map(|m| m.mesh.aabb()) {
        for i in 0..3 {
            lo[i] = lo[i].min(b.min[i]);
            hi[i] = hi[i].max(b.max[i]);
        }
    }
    let mut r = Renderer::new()?;
    r.set_meshes(meshes);
    let opts = RenderOptions { backdrop: Backdrop::Light, ..Default::default() };
    for (name, yaw) in [("rear-right", 0.75f32), ("front-right", 0.75 - std::f32::consts::PI / 2.0 - 0.3), ("front-left", 0.75 + std::f32::consts::PI), ("rear-left", 0.75 + std::f32::consts::PI / 2.0)] {
        let mut cam = Camera::preset(ViewPreset::Iso, pm_core::Aabb { min: lo, max: hi });
        cam.yaw = yaw;
        std::fs::write(dir.join(format!("v8-{name}.png")), pm_render::encode_png(&r.render(&cam, &opts, 1200, 900))?)?;
    }

    // Interference: every vertex of every moving part, at 24 crank angles of `show` (30 degree
    // steps over the 720 degree cycle), tested against each static exterior part.
    let res = e.run_motion("show")?;
    let body = &res.part_body;
    let ground = e.mechanisms()[0].ground;
    let ext: Vec<usize> = (0..meshes.len()).filter(|&i| EXTERIOR.iter().any(|n| meshes[i].name.starts_with(n))).collect();
    let mut total = 0;
    for k in 0..24 {
        let fi = (k * (res.frames.len() - 1)) / 24;
        let xf = res.part_transforms(fi);
        for &x in &ext {
            let m = &meshes[x].mesh;
            let pos: Vec<Vec3> = m.positions.iter().map(|p| Vec3::from(*p)).collect();
            let Some(bb) = m.aabb() else { continue };
            for (pi, pm) in meshes.iter().enumerate() {
                if body[pi].is_none() || body[pi] == ground || pm.mesh.is_empty() {
                    continue;
                }
                let mut hits = 0;
                for p in &pm.mesh.positions {
                    let q = xf[pi].transform_point3(Vec3::from(*p));
                    if (0..3).all(|i| q[i] >= bb.min[i] && q[i] <= bb.max[i]) && inside(q, &pos, &m.indices) {
                        hits += 1;
                    }
                }
                if hits > 0 {
                    eprintln!("frame {fi}: {} has {hits} vertices inside {}", pm.name, meshes[x].name);
                    total += hits;
                }
            }
        }
    }
    // The other way: exterior vertices inside a moving part (in that part's own frame).
    for k in 0..24 {
        let fi = (k * (res.frames.len() - 1)) / 24;
        let xf = res.part_transforms(fi);
        for (pi, pm) in meshes.iter().enumerate() {
            if body[pi].is_none() || body[pi] == ground || pm.mesh.is_empty() {
                continue;
            }
            let Some(bb) = pm.mesh.aabb() else { continue };
            let pos: Vec<Vec3> = pm.mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
            let inv = xf[pi].inverse();
            for &x in &ext {
                let hits = meshes[x].mesh.positions.iter().map(|p| inv.transform_point3(Vec3::from(*p))).filter(|q| (0..3).all(|i| q[i] >= bb.min[i] && q[i] <= bb.max[i]) && inside(*q, &pos, &pm.mesh.indices)).count();
                if hits > 0 {
                    eprintln!("frame {fi}: {} has {hits} vertices inside {}", meshes[x].name, pm.name);
                    total += hits;
                }
            }
        }
    }
    // Control: the test does see overlap (the pulley hub is sunk 0.5 mm over the crank snout's nose).
    let find = |n: &str| meshes.iter().position(|m| m.name == n).unwrap();
    let (sn, pu) = (find("crank snout"), find("crank pulley"));
    let ppos: Vec<Vec3> = meshes[pu].mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    let control = meshes[sn].mesh.positions.iter().filter(|p| inside(Vec3::from(**p), &ppos, &meshes[pu].mesh.indices)).count();
    eprintln!("control: {control} crank snout vertices inside the crank pulley (expected > 0)");
    eprintln!("interference check: {} exterior parts x moving parts at 24 crank angles: {total} vertices inside", ext.len());
    Ok(())
}
