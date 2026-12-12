use super::*;
use pm_core::glam::{DAffine3, DVec2};
use pm_core::{Path2, Profile, Seg2};
use std::collections::HashMap;
use std::f64::consts::PI;

fn volume(m: &Mesh) -> f64 {
    let p = |i: u32| {
        let v = m.positions[i as usize];
        DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64)
    };
    m.indices.chunks(3).map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum()
}

/// Every directed edge (by position) has a matching reverse edge: closed and consistently wound.
fn assert_closed(m: &Mesh) {
    let k = |i: u32| m.positions[i as usize].map(f32::to_bits);
    let mut c: HashMap<([u32; 3], [u32; 3]), i32> = HashMap::new();
    for t in m.indices.chunks(3) {
        for s in 0..3 {
            let (a, b) = (k(t[s]), k(t[(s + 1) % 3]));
            *c.entry((a, b)).or_default() += 1;
            *c.entry((b, a)).or_default() -= 1;
        }
    }
    let open = c.values().filter(|v| **v != 0).count();
    assert_eq!(open, 0, "mesh not closed: {open} unmatched directed edges");
}

fn assert_no_degenerate(m: &Mesh) {
    for t in m.indices.chunks(3) {
        let p: Vec<DVec3> = t.iter().map(|&i| DVec3::from(m.positions[i as usize].map(|x| x as f64))).collect();
        let a = (p[1] - p[0]).cross(p[2] - p[0]).length();
        assert!(a > 1e-12, "degenerate triangle {p:?}");
    }
    assert_eq!(m.positions.len(), m.normals.len());
}

fn check(shape: &Shape, expect: f64) -> Mesh {
    let m = mesh(shape, &MeshOptions::default());
    assert!(!m.is_empty());
    assert_closed(&m);
    assert_no_degenerate(&m);
    let v = volume(&m);
    assert!((v - expect).abs() / expect < 0.01, "volume {v} vs {expect}");
    m
}

fn cyl(r: f64, h: f64) -> Shape {
    Shape::Cone { r1: r, r2: r, h }
}

fn at(x: f64, y: f64, z: f64, s: Shape) -> Shape {
    Shape::Transform(DAffine3::from_translation(DVec3::new(x, y, z)), Box::new(s))
}

#[test]
fn distances() {
    let b = Shape::Box { half: DVec3::new(1.0, 2.0, 3.0) };
    assert!((distance(&b, DVec3::new(3.0, 0.0, 0.0)) - 2.0).abs() < 1e-12);
    assert!((distance(&b, DVec3::ZERO) + 1.0).abs() < 1e-12);
    let c = cyl(2.0, 4.0);
    assert!((distance(&c, DVec3::new(5.0, 0.0, 2.0)) - 3.0).abs() < 1e-12);
    assert!((distance(&c, DVec3::new(0.0, 0.0, 5.0)) - 1.0).abs() < 1e-12);
    // Path with an arc: half disc of radius 1 (flat side on the x axis).
    let half_disc = Profile::Path(Path2 {
        start: DVec2::new(1.0, 0.0),
        segs: vec![Seg2::Arc { to: DVec2::new(-1.0, 0.0), center: DVec2::ZERO, ccw: true }, Seg2::Line { to: DVec2::new(1.0, 0.0) }],
    });
    let e = Shape::Extrude { profile: half_disc, h: 1.0, twist: 0.0, scale: 1.0 };
    assert!((distance(&e, DVec3::new(0.0, 2.0, 0.5)) - 1.0).abs() < 1e-9);
    assert!((distance(&e, DVec3::new(0.0, -0.5, 0.5)) - 0.5).abs() < 1e-9);
    assert!((distance(&e, DVec3::new(0.0, 0.5, 0.5)) + 0.5).abs() < 1e-9);
    assert!(distance(&Shape::Union(vec![]), DVec3::ZERO) > 1e20);
    assert!(bounds(&Shape::Union(vec![])).is_none());
    let (lo, hi) = bounds(&at(1.0, 0.0, 0.0, b)).unwrap();
    assert_eq!((lo, hi), (DVec3::new(0.0, -2.0, -3.0), DVec3::new(2.0, 2.0, 3.0)));
}

#[test]
fn box_volume_and_sharp() {
    let m = check(&Shape::Box { half: DVec3::new(10.0, 20.0, 30.0) }, 48000.0);
    // Flat faces stay flat: every vertex lies on the box surface.
    for p in &m.positions {
        let q = DVec3::from(p.map(|x| x as f64)).abs() - DVec3::new(10.0, 20.0, 30.0);
        assert!(q.max_element().abs() < 1e-3, "{p:?}");
    }
    // 12 box edges, merged into long runs.
    let len: f64 = m.edges.iter().map(|e| (DVec3::from(e[0].map(|x| x as f64)) - DVec3::from(e[1].map(|x| x as f64))).length()).sum();
    assert!((len - 4.0 * (20.0 + 40.0 + 60.0)).abs() < 1.0, "edge length {len}");
    assert!(m.edges.len() <= 24, "{} edge segments", m.edges.len());
}

#[test]
fn sphere_volume() {
    check(&Shape::Sphere { r: 10.0 }, 4.0 / 3.0 * PI * 1000.0);
}

#[test]
fn cylinder_volume() {
    check(&cyl(5.0, 20.0), PI * 25.0 * 20.0);
}

#[test]
fn diff_volume() {
    let s = Shape::Diff(Box::new(Shape::Box { half: DVec3::splat(10.0) }), vec![at(0.0, 0.0, -15.0, cyl(4.0, 30.0))]);
    check(&s, 8000.0 - PI * 16.0 * 20.0);
}

#[test]
fn soft_ops() {
    let b = Shape::Box { half: DVec3::splat(10.0) };
    // Fillet shrinks volume a little but stays closed.
    let f = mesh(&Shape::Fillet { r: 2.0, child: Box::new(b.clone()) }, &MeshOptions::default());
    assert_closed(&f);
    let v = volume(&f);
    assert!(v < 8000.0 && v > 7700.0, "{v}");
    // Shell: wall 1 inward.
    let s = check(&Shape::Shell { t: 1.0, child: Box::new(b.clone()) }, 8000.0 - 18f64.powi(3));
    assert!(!s.edges.is_empty());
    // Twisted extrude of a square keeps its area per slice.
    let tw = Shape::Extrude { profile: Profile::Rect { half: DVec2::splat(5.0), radius: 0.0 }, h: 20.0, twist: PI / 2.0, scale: 1.0 };
    check(&tw, 2000.0);
    // Revolve a rect into a tube.
    let rv = Shape::Revolve { profile: Profile::Transform(pm_core::glam::DAffine2::from_translation(DVec2::new(7.0, 0.0)), Box::new(Profile::Rect { half: DVec2::new(2.0, 5.0), radius: 0.0 })), angle: 2.0 * PI };
    check(&rv, PI * (81.0 - 25.0) * 10.0);
}

#[test]
fn bracket_fast() {
    let plate = at(0.0, 0.0, 4.0, Shape::Box { half: DVec3::new(50.0, 30.0, 4.0) });
    let wall = at(0.0, 26.0, 34.0, Shape::Box { half: DVec3::new(50.0, 4.0, 30.0) });
    let rib = Shape::Transform(
        DAffine3::from_translation(DVec3::new(0.0, 22.0, 8.0)) * DAffine3::from_rotation_y(PI / 2.0),
        Box::new(Shape::Extrude { profile: Profile::Polygon(vec![DVec2::new(0.0, 0.0), DVec2::new(-30.0, 0.0), DVec2::new(0.0, -30.0)]), h: 6.0, twist: 0.0, scale: 1.0 }),
    );
    let holes: Vec<Shape> = [-35.0, 35.0].iter().map(|&x| at(x, -10.0, -1.0, cyl(4.0, 10.0))).collect();
    let s = Shape::Diff(Box::new(Shape::Union(vec![plate, wall, rib])), holes);
    let t = std::time::Instant::now();
    let m = mesh(&s, &MeshOptions::default());
    let dt = t.elapsed();
    assert_closed(&m);
    assert_no_degenerate(&m);
    assert!(!m.edges.is_empty());
    eprintln!("bracket: {} tris, {} edges, {:?}", m.indices.len() / 3, m.edges.len(), dt);
    assert!(dt.as_secs_f64() < 1.0, "bracket took {dt:?}");
}

/// Tiny z-buffer preview (BMP) for eyeballing meshes: `cargo test -p pm-sdf preview -- --ignored`.
#[test]
#[ignore]
fn preview() {
    let plate = at(0.0, 0.0, 4.0, Shape::Box { half: DVec3::new(50.0, 30.0, 4.0) });
    let wall = at(0.0, 26.0, 34.0, Shape::Box { half: DVec3::new(50.0, 4.0, 30.0) });
    let holes: Vec<Shape> = [-35.0, 35.0].iter().map(|&x| at(x, -10.0, -1.0, cyl(4.0, 10.0))).collect();
    let bracket = Shape::Diff(Box::new(Shape::Union(vec![plate, wall])), holes);
    let enclosure = at(0.0, -90.0, 20.0, Shape::Fillet { r: 4.0, child: Box::new(Shape::Shell { t: 2.0, child: Box::new(Shape::Diff(
        Box::new(Shape::Box { half: DVec3::new(40.0, 25.0, 20.0) }),
        vec![at(0.0, 0.0, 15.0, Shape::Box { half: DVec3::new(30.0, 18.0, 10.0) })],
    )) }) });
    let twist = at(90.0, -40.0, 0.0, Shape::Extrude { profile: Profile::Rect { half: DVec2::splat(12.0), radius: 2.0 }, h: 50.0, twist: PI / 2.0, scale: 0.6 });
    let blend = at(-90.0, -40.0, 15.0, Shape::Blend { k: 8.0, children: vec![Shape::Sphere { r: 14.0 }, at(0.0, 0.0, 12.0, Shape::Sphere { r: 9.0 })] });
    let scene = Shape::Union(vec![bracket, enclosure, twist, blend]);
    let m = mesh(&scene, &MeshOptions { resolution: 1.0 / 400.0, ..Default::default() });
    let (w, h) = (1200usize, 800usize);
    let eye = DVec3::new(1.0, -1.2, 0.9).normalize();
    let right = DVec3::Z.cross(eye).normalize();
    let up = eye.cross(right);
    let (lo, hi) = bounds(&scene).unwrap();
    let c = (lo + hi) / 2.0;
    let s = w as f64 / (hi - lo).length() * 0.95;
    let proj = |p: [f32; 3]| {
        let q = DVec3::from(p.map(|x| x as f64)) - c;
        DVec3::new(w as f64 / 2.0 + q.dot(right) * s, h as f64 / 2.0 - q.dot(up) * s, q.dot(eye))
    };
    let mut z = vec![f64::NEG_INFINITY; w * h];
    let mut img = vec![[235u8, 237, 240]; w * h];
    let light = DVec3::new(0.4, -0.6, 0.8).normalize();
    for t in m.indices.chunks(3) {
        let p: Vec<DVec3> = t.iter().map(|&i| proj(m.positions[i as usize])).collect();
        let ns: Vec<DVec3> = t.iter().map(|&i| DVec3::from(m.normals[i as usize].map(|x| x as f64))).collect();
        let (x0, x1) = (p.iter().map(|q| q.x).fold(f64::MAX, f64::min).max(0.0) as usize, p.iter().map(|q| q.x).fold(f64::MIN, f64::max).min(w as f64 - 1.0) as usize);
        let (y0, y1) = (p.iter().map(|q| q.y).fold(f64::MAX, f64::min).max(0.0) as usize, p.iter().map(|q| q.y).fold(f64::MIN, f64::max).min(h as f64 - 1.0) as usize);
        let area = (p[1].x - p[0].x) * (p[2].y - p[0].y) - (p[2].x - p[0].x) * (p[1].y - p[0].y);
        if area.abs() < 1e-12 { continue; }
        for y in y0..=y1 { for x in x0..=x1 {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let e = |a: DVec3, b: DVec3| (b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x);
            let (w0, w1, w2) = (e(p[1], p[2]) / area, e(p[2], p[0]) / area, e(p[0], p[1]) / area);
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 { continue; }
            let d = w0 * p[0].z + w1 * p[1].z + w2 * p[2].z;
            let i = y * w + x;
            if d > z[i] {
                z[i] = d;
                let n = (ns[0] * w0 + ns[1] * w1 + ns[2] * w2).normalize_or_zero();
                let l = (0.35 + 0.65 * n.dot(light).max(0.0)) * 220.0;
                img[i] = [(l * 0.85) as u8, (l * 0.9) as u8, l as u8];
            }
        }}
    }
    for e in &m.edges {
        let (a, b) = (proj(e[0]), proj(e[1]));
        let n = ((b - a).truncate().length() * 2.0).ceil() as usize + 1;
        for k in 0..=n {
            let q = a + (b - a) * (k as f64 / n as f64);
            let (x, y) = (q.x as usize, q.y as usize);
            if x < w && y < h && q.z >= z[y * w + x] - 0.5 { img[y * w + x] = [20, 20, 30]; }
        }
    }
    let mut bmp = Vec::new();
    let row = (w * 3 + 3) & !3;
    let size = 54 + row * h;
    bmp.extend_from_slice(b"BM");
    for v in [size as u32, 0, 54, 40, w as u32, h as u32] { bmp.extend_from_slice(&v.to_le_bytes()); }
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&24u16.to_le_bytes());
    for v in [0u32, (row * h) as u32, 2835, 2835, 0, 0] { bmp.extend_from_slice(&v.to_le_bytes()); }
    for y in (0..h).rev() {
        for x in 0..w { let c = img[y * w + x]; bmp.extend_from_slice(&[c[2], c[1], c[0]]); }
        bmp.resize(bmp.len() + row - w * 3, 0);
    }
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/T2-sdf.bmp");
    std::fs::write(out, bmp).unwrap();
    eprintln!("preview: {} tris, {} edges", m.indices.len() / 3, m.edges.len());
}
