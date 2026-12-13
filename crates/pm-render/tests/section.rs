//! Section view: clipping, stencil caps, hatch, outline, and per-part transforms.
use pm_core::{Backend, Material, Mesh, PartMesh, glam::{Mat4, Vec3}};
use pm_render::*;
use std::f32::consts::TAU;

fn quad(m: &mut Mesh, p: [[f32; 3]; 4], n: [f32; 3]) {
    let b = m.positions.len() as u32;
    for v in p {
        m.positions.push(v);
        m.normals.push(n);
    }
    m.indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
}

/// Z-axis tube (r_in = 0 gives a solid cylinder), closed ends, outward-facing triangles.
fn tube(c: [f32; 2], r_out: f32, r_in: f32, z0: f32, z1: f32) -> Mesh {
    let n = 72;
    let mut m = Mesh::default();
    let pt = |r: f32, i: usize| {
        let a = TAU * i as f32 / n as f32;
        ([c[0] + r * a.cos(), c[1] + r * a.sin()], a)
    };
    for i in 0..n {
        let (p0, a0) = pt(r_out, i);
        let (p1, a1) = pt(r_out, i + 1);
        let b = m.positions.len() as u32;
        for (p, a, z) in [(p0, a0, z0), (p1, a1, z0), (p1, a1, z1), (p0, a0, z1)] {
            m.positions.push([p[0], p[1], z]);
            m.normals.push([a.cos(), a.sin(), 0.0]);
        }
        m.indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
        if r_in > 0.0 {
            let (q0, b0) = pt(r_in, i);
            let (q1, b1) = pt(r_in, i + 1);
            let b = m.positions.len() as u32;
            for (p, a, z) in [(q0, b0, z0), (q1, b1, z0), (q1, b1, z1), (q0, b0, z1)] {
                m.positions.push([p[0], p[1], z]);
                m.normals.push([-a.cos(), -a.sin(), 0.0]);
            }
            m.indices.extend_from_slice(&[b, b + 2, b + 1, b, b + 3, b + 2]);
            for (z, nz) in [(z0, -1.0f32), (z1, 1.0)] {
                let b = m.positions.len() as u32;
                for p in [p0, p1, q1, q0] {
                    m.positions.push([p[0], p[1], z]);
                    m.normals.push([0.0, 0.0, nz]);
                }
                if nz > 0.0 {
                    m.indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
                } else {
                    m.indices.extend_from_slice(&[b, b + 2, b + 1, b, b + 3, b + 2]);
                }
                m.edges.push([[p0[0], p0[1], z], [p1[0], p1[1], z]]);
                m.edges.push([[q0[0], q0[1], z], [q1[0], q1[1], z]]);
            }
        } else {
            for (z, nz) in [(z0, -1.0f32), (z1, 1.0)] {
                let b = m.positions.len() as u32;
                for p in [[c[0], c[1]], p0, p1] {
                    m.positions.push([p[0], p[1], z]);
                    m.normals.push([0.0, 0.0, nz]);
                }
                if nz > 0.0 {
                    m.indices.extend_from_slice(&[b, b + 1, b + 2]);
                } else {
                    m.indices.extend_from_slice(&[b, b + 2, b + 1]);
                }
                m.edges.push([[p0[0], p0[1], z], [p1[0], p1[1], z]]);
            }
        }
    }
    m
}

fn cuboid(a: [f32; 3], b: [f32; 3]) -> Mesh {
    let mut m = Mesh::default();
    let c = |x: f32, y: f32, z: f32| [x, y, z];
    quad(&mut m, [c(a[0], a[1], a[2]), c(a[0], b[1], a[2]), c(b[0], b[1], a[2]), c(b[0], a[1], a[2])], [0., 0., -1.]);
    quad(&mut m, [c(a[0], a[1], b[2]), c(b[0], a[1], b[2]), c(b[0], b[1], b[2]), c(a[0], b[1], b[2])], [0., 0., 1.]);
    quad(&mut m, [c(a[0], a[1], a[2]), c(b[0], a[1], a[2]), c(b[0], a[1], b[2]), c(a[0], a[1], b[2])], [0., -1., 0.]);
    quad(&mut m, [c(b[0], b[1], a[2]), c(a[0], b[1], a[2]), c(a[0], b[1], b[2]), c(b[0], b[1], b[2])], [0., 1., 0.]);
    quad(&mut m, [c(a[0], b[1], a[2]), c(a[0], a[1], a[2]), c(a[0], a[1], b[2]), c(a[0], b[1], b[2])], [-1., 0., 0.]);
    quad(&mut m, [c(b[0], a[1], a[2]), c(b[0], b[1], a[2]), c(b[0], b[1], b[2]), c(b[0], a[1], b[2])], [1., 0., 0.]);
    let corners: Vec<[f32; 3]> =
        (0..8).map(|i| c(if i & 1 == 0 { a[0] } else { b[0] }, if i & 2 == 0 { a[1] } else { b[1] }, if i & 4 == 0 { a[2] } else { b[2] })).collect();
    for i in 0..8usize {
        for bit in [1usize, 2, 4] {
            if i & bit == 0 {
                m.edges.push([corners[i], corners[i | bit]]);
            }
        }
    }
    m
}

fn part(i: usize, name: &str, mesh: Mesh, color: [f32; 4], material: Material) -> PartMesh {
    PartMesh { part: i, name: name.into(), mesh, backend: Backend::Brep, color, material }
}

/// plate, housing (tube with a bore), shaft inside the bore, a side block, and a glass pane.
fn scene() -> Vec<PartMesh> {
    vec![
        part(0, "plate", cuboid([-70., -45., 0.], [70., 45., 6.]), [0.55, 0.57, 0.60, 1.0], Material::Metal),
        part(1, "housing", tube([0., 0.], 26., 14., 6., 64.), [0.75, 0.30, 0.12, 1.0], Material::Plastic),
        part(2, "shaft", tube([0., 0.], 11., 0., 2., 80.), [0.25, 0.45, 0.80, 1.0], Material::Plastic),
        part(3, "block", cuboid([40., -20., 6.], [62., 20., 36.]), [0.80, 0.80, 0.78, 1.0], Material::Matte),
        part(4, "pane", cuboid([-66., -40., 6.], [-60., 40., 30.]), [0.55, 0.78, 0.90, 1.0], Material::Glass),
    ]
}

fn bounds(ms: &[PartMesh]) -> pm_core::Aabb {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for m in ms {
        let b = m.mesh.aabb().unwrap();
        for i in 0..3 {
            lo[i] = lo[i].min(b.min[i]);
            hi[i] = hi[i].max(b.max[i]);
        }
    }
    pm_core::Aabb { min: lo, max: hi }
}

fn out_dir() -> std::path::PathBuf {
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn renderer() -> Option<Renderer> {
    match Renderer::new() {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("skipping GPU test: {e}");
            None
        }
    }
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn save(f: &Frame, name: &str) {
    std::fs::write(out_dir().join(name), encode_png(f).unwrap()).unwrap();
}

#[test]
fn sections_on_each_axis_with_and_without_hatch() {
    let Some(mut r) = renderer() else { return };
    let ms = scene();
    r.set_meshes(&ms);
    let mut cam = Camera::preset(ViewPreset::Iso, bounds(&ms));
    cam.yaw = 0.9;
    cam.pitch = 0.45;
    for (axis, name, off) in [(0usize, "x", 0.0f32), (1, "y", 0.0), (2, "z", 40.0)] {
        for hatch in [false, true] {
            let mut sec = SectionPlane::axis(axis, off);
            sec.hatch = hatch;
            if axis == 1 {
                // the camera sits on -Y: keep the +Y half so the cut faces the viewer
                sec.normal = -sec.normal;
            }
            let opts = RenderOptions { backdrop: Backdrop::Light, section: Some(sec), ..Default::default() };
            let f = r.render(&cam, &opts, 1000, 700);
            save(&f, &format!("T35-section-{name}{}.png", if hatch { "-hatch" } else { "" }));
        }
    }
    // caps off
    let mut sec = SectionPlane::axis(0, 0.0);
    sec.caps = false;
    let f = r.render(&cam, &RenderOptions { backdrop: Backdrop::Light, section: Some(sec), ..Default::default() }, 1000, 700);
    save(&f, "T35-section-x-nocaps.png");
    // dark backdrop with flipped normal
    let mut sec = SectionPlane::axis(1, 0.0);
    sec.normal = -sec.normal;
    sec.hatch = true;
    let f = r.render(&cam, &RenderOptions { section: Some(sec), ..Default::default() }, 1000, 700);
    save(&f, "T35-section-y-flipped-dark.png");
}

#[test]
fn caps_are_solid_nested_and_pickable() {
    let Some(mut r) = renderer() else { return };
    let ms = scene();
    r.set_meshes(&ms);
    let mut cam = Camera::preset(ViewPreset::Top, bounds(&ms));
    cam.ortho = true;
    let (w, h) = (800u32, 600u32);
    let mut sec = SectionPlane::axis(2, 40.0);
    sec.hatch = false;
    let opts = RenderOptions { backdrop: Backdrop::Light, section: Some(sec), shadows: false, ao: false, ..Default::default() };
    let f = r.render(&cam, &opts, w, h);
    save(&f, "T35-cap-top-z.png");
    let vh = cam.view_height();
    let at = |x: f32, y: f32| {
        let s = h as f32 / vh;
        ((w as f32 * 0.5 + (x - cam.target.x) * s) as u32, (h as f32 * 0.5 - (y - cam.target.y) * s) as u32)
    };
    let pick = |r: &mut Renderer, x: f32, y: f32| {
        let (a, b) = at(x, y);
        r.pick(a, b)
    };
    // shaft cap, housing ring cap, and the gap between them (clearance 11..14) shows the plate/inside
    assert_eq!(pick(&mut r, 0.0, 0.0), Some(2), "shaft cap");
    assert_eq!(pick(&mut r, 20.0, 0.0), Some(1), "housing ring cap");
    assert_eq!(pick(&mut r, 51.0, 0.0), Some(3), "block cap");
    let gap = pick(&mut r, 12.5, 0.0);
    assert_eq!(gap, Some(0), "clearance gap shows the plate below");
    // cap colour is the part colour, darkened, not the background or the interior
    let (a, b) = at(0.0, 0.0);
    let c = px(&f, a, b);
    assert!(c[2] > c[0] + 25 && c[2] > 90, "shaft cap should be blue, got {c:?}");
    let (a, b) = at(20.0, 0.0);
    let c = px(&f, a, b);
    assert!(c[0] > c[2] + 40, "housing cap should be orange, got {c:?}");
    // section above everything removes the whole model above it: part 2 (shaft, z 2..80) still cut
    let sec2 = SectionPlane::axis(2, 100.0);
    r.render(&cam, &RenderOptions { section: Some(sec2), ..opts }, w, h);
    assert_eq!(pick(&mut r, 0.0, 0.0), Some(2), "uncut shaft top is visible");
}

#[test]
fn moved_part_cut_and_picked() {
    let Some(mut r) = renderer() else { return };
    let ms = scene();
    r.set_meshes(&ms);
    // shaft slides up 30 and the block swings 25 degrees about Z
    let mut tf = vec![Mat4::IDENTITY; ms.len()];
    tf[2] = Mat4::from_translation(Vec3::new(0.0, 0.0, 30.0));
    tf[3] = Mat4::from_rotation_z(0.45) * Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0));
    r.set_part_transforms(&tf);
    let mut cam = Camera::preset(ViewPreset::Iso, bounds(&ms));
    cam.yaw = 0.9;
    cam.pitch = 0.45;
    for (axis, name, off) in [(0usize, "x", 0.0f32), (2, "z", 80.0)] {
        let mut sec = SectionPlane::axis(axis, off);
        sec.hatch = true;
        let f = r.render(&cam, &RenderOptions { backdrop: Backdrop::Light, section: Some(sec), ..Default::default() }, 1000, 700);
        save(&f, &format!("T35-moved-{name}.png"));
    }
    // no section, moved part: render and check the shaft really is higher (pick on top of it)
    let mut top = Camera::preset(ViewPreset::Front, bounds(&ms));
    top.ortho = true;
    let f = r.render(&top, &RenderOptions { backdrop: Backdrop::Light, ..Default::default() }, 800, 600);
    save(&f, "T35-moved-front.png");
    let vh = top.view_height();
    let s = 600.0 / vh;
    let at = |x: f32, z: f32| ((400.0 + (x - top.target.x) * s) as u32, (300.0 - (z - top.target.z) * s) as u32);
    // shaft top was z=80, now 110; pick at x=0, z=100 hits the shaft only if the transform applies to picking
    let (a, b) = at(0.0, 100.0);
    assert_eq!(r.pick(a, b), Some(2), "moved shaft is pickable at its new place");
    r.set_part_transforms(&[]);
    let f = r.render(&top, &RenderOptions { backdrop: Backdrop::Light, ..Default::default() }, 800, 600);
    let (a, b) = at(0.0, 100.0);
    assert_eq!(r.pick(a, b), None, "identity again: nothing at z=100");
    let _ = f;
}
