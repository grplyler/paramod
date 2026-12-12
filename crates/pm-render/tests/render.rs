use pm_core::{Backend, Material, Mesh, PartMesh};
use pm_render::*;
use std::f32::consts::TAU;

fn add_quad(m: &mut Mesh, p: [[f32; 3]; 4], n: [f32; 3]) {
    let b = m.positions.len() as u32;
    for v in p {
        m.positions.push(v);
        m.normals.push(n);
    }
    m.indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
}

fn make_box(min: [f32; 3], max: [f32; 3]) -> Mesh {
    let (a, b) = (min, max);
    let mut m = Mesh::default();
    let c = |x: f32, y: f32, z: f32| [x, y, z];
    add_quad(&mut m, [c(a[0], a[1], a[2]), c(a[0], b[1], a[2]), c(b[0], b[1], a[2]), c(b[0], a[1], a[2])], [0., 0., -1.]);
    add_quad(&mut m, [c(a[0], a[1], b[2]), c(b[0], a[1], b[2]), c(b[0], b[1], b[2]), c(a[0], b[1], b[2])], [0., 0., 1.]);
    add_quad(&mut m, [c(a[0], a[1], a[2]), c(b[0], a[1], a[2]), c(b[0], a[1], b[2]), c(a[0], a[1], b[2])], [0., -1., 0.]);
    add_quad(&mut m, [c(b[0], b[1], a[2]), c(a[0], b[1], a[2]), c(a[0], b[1], b[2]), c(b[0], b[1], b[2])], [0., 1., 0.]);
    add_quad(&mut m, [c(a[0], b[1], a[2]), c(a[0], a[1], a[2]), c(a[0], a[1], b[2]), c(a[0], b[1], b[2])], [-1., 0., 0.]);
    add_quad(&mut m, [c(b[0], a[1], a[2]), c(b[0], b[1], a[2]), c(b[0], b[1], b[2]), c(b[0], a[1], b[2])], [1., 0., 0.]);
    let corners: Vec<[f32; 3]> = (0..8).map(|i| c(if i & 1 == 0 { a[0] } else { b[0] }, if i & 2 == 0 { a[1] } else { b[1] }, if i & 4 == 0 { a[2] } else { b[2] })).collect();
    for i in 0..8usize {
        for bit in [1usize, 2, 4] {
            if i & bit == 0 {
                m.edges.push([corners[i], corners[i | bit]]);
            }
        }
    }
    m
}

/// Z-axis cylinder, smooth sides, flat caps, rim edges.
fn make_cyl(center: [f32; 3], r: f32, z0: f32, z1: f32) -> Mesh {
    let n = 64;
    let mut m = Mesh::default();
    for i in 0..n {
        let (a0, a1) = (TAU * i as f32 / n as f32, TAU * (i + 1) as f32 / n as f32);
        let (p0, p1) = ([center[0] + r * a0.cos(), center[1] + r * a0.sin()], [center[0] + r * a1.cos(), center[1] + r * a1.sin()]);
        let b = m.positions.len() as u32;
        for (p, a, z) in [(p0, a0, z0), (p1, a1, z0), (p1, a1, z1), (p0, a0, z1)] {
            m.positions.push([p[0], p[1], z]);
            m.normals.push([a.cos(), a.sin(), 0.0]);
        }
        m.indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
        for (z, nz) in [(z0, -1.0f32), (z1, 1.0)] {
            let b = m.positions.len() as u32;
            m.positions.push([center[0], center[1], z]);
            m.positions.push([p0[0], p0[1], z]);
            m.positions.push([p1[0], p1[1], z]);
            m.normals.extend([[0., 0., nz]; 3]);
            if nz > 0.0 {
                m.indices.extend_from_slice(&[b, b + 1, b + 2]);
            } else {
                m.indices.extend_from_slice(&[b, b + 2, b + 1]);
            }
            m.edges.push([[p0[0], p0[1], z], [p1[0], p1[1], z]]);
        }
    }
    m
}

fn make_sphere(c: [f32; 3], r: f32) -> Mesh {
    let (nu, nv) = (64usize, 32usize);
    let mut m = Mesh::default();
    for j in 0..=nv {
        let th = std::f32::consts::PI * j as f32 / nv as f32;
        for i in 0..=nu {
            let ph = TAU * i as f32 / nu as f32;
            let n = [th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos()];
            m.positions.push([c[0] + r * n[0], c[1] + r * n[1], c[2] + r * n[2]]);
            m.normals.push(n);
        }
    }
    for j in 0..nv {
        for i in 0..nu {
            let a = (j * (nu + 1) + i) as u32;
            let b = a + (nu + 1) as u32;
            m.indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    m
}

fn part(i: usize, name: &str, mesh: Mesh, color: [f32; 4], material: Material) -> PartMesh {
    PartMesh { part: i, name: name.into(), mesh, backend: Backend::Brep, color, material }
}

fn scene() -> Vec<PartMesh> {
    vec![
        part(0, "base", make_box([-60., -40., 0.], [60., 40., 6.]), [0.55, 0.57, 0.60, 1.0], Material::Metal),
        part(1, "post", make_cyl([-30., 0., 6.], 12., 6., 50.), [0.75, 0.12, 0.08, 1.0], Material::Plastic),
        part(2, "ball", make_sphere([20., -10., 20.], 14.), [0.60, 0.38, 0.20, 1.0], Material::Wood),
        part(3, "block", make_box([38., 8., 6.], [56., 30., 34.]), [0.80, 0.80, 0.78, 1.0], Material::Matte),
        part(4, "pane", make_box([-58., -38., 6.], [-52., 38., 40.]), [0.55, 0.78, 0.90, 1.0], Material::Glass),
    ]
}

fn out_dir() -> std::path::PathBuf {
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn bounds(ms: &[PartMesh]) -> pm_core::Aabb {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for m in ms {
        let b = m.mesh.aabb().unwrap();
        for i in 0..3 {
            lo[i] = lo[i].min(b.min[i]);
            hi[i] = hi[i].max(b.max[i]);
        }
    }
    pm_core::Aabb { min: lo, max: hi }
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

#[test]
fn renders_scene_both_backdrops() {
    let Some(mut r) = renderer() else { return };
    let ms = scene();
    r.set_meshes(&ms);
    let cam = Camera::preset(ViewPreset::Iso, bounds(&ms));
    let dir = out_dir();
    for (name, bd, sel) in [("dark", Backdrop::Dark, None), ("light", Backdrop::Light, Some(1)), ("transparent", Backdrop::Transparent, None)] {
        let opts = RenderOptions { backdrop: bd, selected: sel, hovered: if sel.is_some() { Some(3) } else { None }, ..Default::default() };
        let f = r.render(&cam, &opts, 1100, 760);
        assert_eq!(f.rgba.len(), 1100 * 760 * 4);
        let center = &f.rgba[((380 * 1100 + 550) * 4) as usize..][..4];
        assert!(center[3] > 0, "{name}: centre transparent");
        std::fs::write(dir.join(format!("T5-{name}.png")), encode_png(&f).unwrap()).unwrap();
        if bd == Backdrop::Transparent {
            assert_eq!(f.rgba[3], 0, "corner must be transparent");
        } else {
            assert_eq!(f.rgba[3], 255);
        }
    }
    // ortho top + front, options off
    for (name, p) in [("top", ViewPreset::Top), ("front", ViewPreset::Front)] {
        let mut c = Camera::preset(p, bounds(&ms));
        c.ortho = true;
        let f = r.render(&c, &RenderOptions { backdrop: Backdrop::Light, ..Default::default() }, 900, 600);
        std::fs::write(dir.join(format!("T5-ortho-{name}.png")), encode_png(&f).unwrap()).unwrap();
    }
    let f = r.render(&cam, &RenderOptions { shadows: false, ao: false, edges: false, grid: false, ..Default::default() }, 640, 400);
    std::fs::write(dir.join("T5-plain.png"), encode_png(&f).unwrap()).unwrap();
}

#[test]
fn pick_returns_part_under_pixel() {
    let Some(mut r) = renderer() else { return };
    let ms = scene();
    r.set_meshes(&ms);
    assert_eq!(r.pick(5, 5), None, "nothing rendered yet");
    let cam = Camera::preset(ViewPreset::Top, bounds(&ms));
    let f = r.render(&cam, &RenderOptions::default(), 800, 600);
    assert_eq!(f.width, 800);
    // Top view: base spans x -60..60 (centre of screen is x=0,y=0). The post is at x=-30.
    let h = cam.view_height();
    let px = |x: f32, y: f32| ((400.0 + x / h * 600.0) as u32, (300.0 - y / h * 600.0) as u32);
    let (x, y) = px(-30.0, 0.0);
    assert_eq!(r.pick(x, y), Some(1), "post");
    let (x, y) = px(0.0, -30.0);
    assert_eq!(r.pick(x, y), Some(0), "base");
    let (x, y) = px(47.0, 19.0);
    assert_eq!(r.pick(x, y), Some(3), "block");
    assert_eq!(r.pick(2, 2), None, "background");
    assert_eq!(r.pick(5000, 5000), None);
}

#[test]
fn empty_scene_and_png() {
    let Some(mut r) = renderer() else { return };
    r.set_meshes(&[]);
    let cam = Camera::preset(ViewPreset::Iso, pm_core::Aabb { min: [-1.0; 3], max: [1.0; 3] });
    let f = r.render(&cam, &RenderOptions::default(), 64, 48);
    assert_eq!(f.rgba.len(), 64 * 48 * 4);
    let png = encode_png(&f).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    assert!(encode_png(&Frame { width: 4, height: 4, rgba: vec![0; 3] }).is_err());
}

#[test]
fn camera_math() {
    let b = pm_core::Aabb { min: [-10.0, -5.0, 0.0], max: [10.0, 5.0, 4.0] };
    let c = Camera::preset(ViewPreset::Front, b);
    let p = c.position();
    assert!(p.y < 0.0 && p.x.abs() < 1e-3, "front camera sits on -Y: {p:?}");
    let (right, up, fwd) = c.basis();
    assert!((right - pm_core::glam::Vec3::X).length() < 1e-5 && (up - pm_core::glam::Vec3::Z).length() < 1e-5);
    assert!((fwd - pm_core::glam::Vec3::Y).length() < 1e-5);
    let t = Camera::preset(ViewPreset::Top, b);
    assert!((t.basis().1 - pm_core::glam::Vec3::Y).length() < 1e-5, "top view has front at the bottom");
    // fit puts the bounding sphere inside the view
    let r = ((20.0f32).powi(2) + 100.0 + 16.0).sqrt() * 0.5;
    assert!(c.distance * (c.fov_y * 0.5).sin() >= r);
    // pan: dragging right moves the target left in world space
    let mut p = c;
    p.pan(0.1, 0.0);
    assert!(p.target.x < c.target.x);
    let mut p = c;
    p.pan(0.0, 0.1);
    assert!(p.target.z > c.target.z);
    let mut z = c;
    z.zoom(0.5);
    assert!((z.distance - c.distance * 0.5).abs() < 1e-5);
    let mut o = c;
    o.orbit(0.0, 10.0);
    assert!(o.pitch <= 1.553 + 1e-6);
}

#[test]
fn t15_plates_all_materials_both_backdrops() {
    let Some(mut r) = renderer() else { return };
    let mats = [
        (Material::Metal, [0.72, 0.75, 0.79, 1.0]),
        (Material::Plastic, [0.2, 0.45, 0.8, 1.0]),
        (Material::Matte, [0.8, 0.8, 0.78, 1.0]),
        (Material::Wood, [0.6, 0.4, 0.22, 1.0]),
    ];
    let ms: Vec<PartMesh> = mats
        .iter()
        .enumerate()
        .map(|(i, (m, c))| {
            let x = i as f32 * 100.0;
            part(i, "plate", make_box([x, 0., 0.], [x + 80., 50., 6.]), *c, *m)
        })
        .collect();
    r.set_meshes(&ms);
    let cam = Camera::preset(ViewPreset::Iso, bounds(&ms));
    let dir = out_dir();
    for (name, bd) in [("dark", Backdrop::Dark), ("light", Backdrop::Light)] {
        let f = r.render(&cam, &RenderOptions { backdrop: bd, ..Default::default() }, 1400, 700);
        std::fs::write(dir.join(format!("T15-plates-{name}.png")), encode_png(&f).unwrap()).unwrap();
    }
}
