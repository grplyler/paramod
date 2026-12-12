use super::*;
use pm_core::glam::DVec2;
use pm_core::{Backend, DimMode, Material, Mesh, PartMesh};

fn spec(kind: ViewKind) -> ViewSpec {
    ViewSpec { kind, label: None, scale: None, hidden_lines: true, dims: DimMode::Auto }
}

fn part(mesh: Mesh) -> PartMesh {
    PartMesh { part: 0, name: "p".into(), mesh, backend: Backend::Brep, color: [0.7; 4], material: Material::default() }
}

fn f(p: DVec3) -> [f32; 3] {
    [p.x as f32, p.y as f32, p.z as f32]
}

/// Axis-aligned box, CCW outward, 12 feature edges.
fn box_mesh(lo: DVec3, hi: DVec3) -> Mesh {
    let c = |i: usize| DVec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z });
    let mut m = Mesh::default();
    for i in 0..8 {
        m.positions.push(f(c(i)));
        m.normals.push([0.0, 0.0, 1.0]);
    }
    // quads as corner indices, CCW seen from outside
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    for q in quads {
        m.indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]].map(|i| i as u32));
    }
    for a in 0..8usize {
        for bit in [1, 2, 4] {
            if a & bit == 0 {
                m.edges.push([f(c(a)), f(c(a | bit))]);
            }
        }
    }
    m
}

/// 100x100x20 plate (x,y in [-50,50], z in [0,20]) with a 16-gon through hole of radius 10 along Z.
fn plate() -> Mesh {
    const N: usize = 16;
    let mut m = Mesh::default();
    let ring = |z: f64, r: f64, sq: bool, m: &mut Mesh| -> usize {
        let base = m.positions.len();
        for k in 0..N {
            let th = k as f64 * std::f64::consts::TAU / N as f64;
            let (c, s) = (th.cos(), th.sin());
            let rr = if sq { 50.0 / c.abs().max(s.abs()) } else { r };
            m.positions.push([(c * rr) as f32, (s * rr) as f32, z as f32]);
            m.normals.push([0.0, 0.0, 1.0]);
        }
        base
    };
    let it = ring(20.0, 10.0, false, &mut m);
    let ot = ring(20.0, 0.0, true, &mut m);
    let ib = ring(0.0, 10.0, false, &mut m);
    let ob = ring(0.0, 0.0, true, &mut m);
    for k in 0..N {
        let j = (k + 1) % N;
        let (a, b, c, d) = (|r: usize, i: usize| (r + i) as u32, 0, 0, 0);
        let _ = (b, c, d);
        // top (+Z): outer k, outer j, inner j, inner k
        m.indices.extend([a(ot, k), a(ot, j), a(it, j), a(ot, k), a(it, j), a(it, k)]);
        // bottom (-Z): reversed
        m.indices.extend([a(ob, k), a(ib, j), a(ob, j), a(ob, k), a(ib, k), a(ib, j)]);
        // outer wall (outward)
        m.indices.extend([a(ob, k), a(ob, j), a(ot, j), a(ob, k), a(ot, j), a(ot, k)]);
        // hole wall (normal toward the axis)
        m.indices.extend([a(ib, k), a(it, j), a(ib, j), a(ib, k), a(it, k), a(it, j)]);
        let p = |r: usize, i: usize| m.positions[r + i];
        let seg = |r: usize, i: usize, j: usize| [p(r, i), p(r, j)];
        let es = [seg(ot, k, j), seg(ob, k, j), seg(it, k, j), seg(ib, k, j)];
        m.edges.extend(es);
    }
    // four vertical corner edges (outer ring corners at k = 2, 6, 10, 14)
    for k in [2usize, 6, 10, 14] {
        m.edges.push([m.positions[ob + k], m.positions[ot + k]]);
    }
    m
}

#[test]
fn frames_are_third_angle() {
    let fr = Frame::of(&ViewKind::Front);
    assert_eq!((fr.u, fr.v), (DVec3::X, DVec3::Z));
    let fr = Frame::of(&ViewKind::Top);
    assert_eq!((fr.u, fr.v), (DVec3::X, DVec3::Y));
    let fr = Frame::of(&ViewKind::Right);
    assert_eq!((fr.u, fr.v), (DVec3::Y, DVec3::Z));
    let fr = Frame::of(&ViewKind::Left);
    assert_eq!((fr.u, fr.v), (-DVec3::Y, DVec3::Z));
    let fr = Frame::of(&ViewKind::Bottom);
    assert_eq!((fr.u, fr.v), (DVec3::X, -DVec3::Y));
    let fr = Frame::of(&ViewKind::Iso);
    assert!((fr.u.length() - 1.0).abs() < 1e-9 && fr.u.dot(fr.v).abs() < 1e-9 && fr.d.dot(fr.v).abs() < 1e-9);
}

#[test]
fn box_front_view() {
    let g = project(&[part(box_mesh(DVec3::ZERO, DVec3::new(10.0, 20.0, 5.0)))], &spec(ViewKind::Front));
    assert_eq!(g.visible.len(), 4, "{:?}", g.visible);
    assert!(g.hidden.is_empty(), "{:?}", g.hidden);
    assert_eq!((g.min, g.max), (DVec2::ZERO, DVec2::new(10.0, 5.0)));
}

#[test]
fn partial_occlusion_splits_segments() {
    // A (front) covers x 0..10, z 0..10. B behind: x 5..15, z 0..8 -> its top edge z=8 is hidden for x 5..10.
    let a = part(box_mesh(DVec3::ZERO, DVec3::new(10.0, 10.0, 10.0)));
    let b = part(box_mesh(DVec3::new(5.0, 20.0, 0.0), DVec3::new(15.0, 30.0, 8.0)));
    let g = project(&[a, b], &spec(ViewKind::Front));
    let on = |s: &[DVec2; 2], z: f64| (s[0].y - z).abs() < 1e-6 && (s[1].y - z).abs() < 1e-6;
    let hid = g.hidden.iter().find(|s| on(s, 8.0)).expect("hidden top edge");
    let (x0, x1) = (hid[0].x.min(hid[1].x), hid[0].x.max(hid[1].x));
    assert!((x0 - 5.0).abs() < 1e-3 && (x1 - 10.0).abs() < 1e-3, "{hid:?}");
    let vis = g.visible.iter().find(|s| on(s, 8.0)).expect("visible top edge");
    let (x0, x1) = (vis[0].x.min(vis[1].x), vis[0].x.max(vis[1].x));
    assert!((x0 - 10.0).abs() < 1e-3 && (x1 - 15.0).abs() < 1e-3, "{vis:?}");
}

#[test]
fn plate_top_view_has_circle() {
    let g = project(&[part(plate())], &spec(ViewKind::Top));
    assert_eq!(g.visible.len(), 4 + 16, "{}", g.visible.len());
    assert!(g.hidden.is_empty());
    assert_eq!(g.circles.len(), 1, "{:?}", g.circles);
    let (c, r) = g.circles[0];
    assert!(c.length() < 1e-4 && (r - 10.0).abs() < 1e-3);
    assert_eq!((g.min, g.max), (DVec2::splat(-50.0), DVec2::splat(50.0)));
}

#[test]
fn plate_front_view_shows_hidden_hole() {
    let g = project(&[part(plate())], &spec(ViewKind::Front));
    assert_eq!(g.visible.len(), 4, "{:?}", g.visible);
    assert_eq!(g.hidden.len(), 2, "{:?}", g.hidden);
    for h in &g.hidden {
        assert!((h[0].x.abs() - 10.0).abs() < 1e-3 && (h[0].x - h[1].x).abs() < 1e-6);
        assert!(((h[0].y - h[1].y).abs() - 20.0).abs() < 1e-3);
    }
    let mut spec = spec(ViewKind::Front);
    spec.hidden_lines = false;
    assert!(project(&[part(plate())], &spec).hidden.is_empty());
}

#[test]
fn plate_sections() {
    let z = ViewKind::Section { label: "A".into(), axis: SectionAxis::Z, offset: 10.0 };
    let g = project(&[part(plate())], &spec(z));
    let mut sizes: Vec<usize> = g.cut_loops.iter().map(|l| l.len()).collect();
    sizes.sort();
    assert_eq!(sizes, vec![4, 16], "{sizes:?}");
    assert!(g.hidden.is_empty(), "{:?}", g.hidden);
    assert_eq!(g.circles.len(), 1);
    assert!((g.circles[0].1 - 10.0).abs() < 1e-3);

    let x = ViewKind::Section { label: "B".into(), axis: SectionAxis::X, offset: 5.0 };
    let g = project(&[part(plate())], &spec(x));
    assert_eq!(g.cut_loops.len(), 2, "{:?}", g.cut_loops.iter().map(|l| l.len()).collect::<Vec<_>>());
    // looking down -X: u = +Y. Material at y in [-50, -8.66] and [8.66, 50], z 0..20.
    for l in &g.cut_loops {
        let (mn, mx) = l.iter().fold((DVec2::splat(1e9), DVec2::splat(-1e9)), |a, p| (a.0.min(*p), a.1.max(*p)));
        assert!((mn.y - 0.0).abs() < 1e-6 && (mx.y - 20.0).abs() < 1e-6);
        assert!((mn.x.abs() - 50.0).abs() < 1e-3 || (mx.x.abs() - 50.0).abs() < 1e-3);
    }
}

#[test]
fn dense_sphere_is_fast() {
    // 64x32 UV sphere: silhouette only, no feature edges; must finish quickly and not hang.
    let (nu, nv) = (96usize, 48usize);
    let mut m = Mesh::default();
    for j in 0..=nv {
        let ph = std::f64::consts::PI * j as f64 / nv as f64;
        for i in 0..nu {
            let th = std::f64::consts::TAU * i as f64 / nu as f64;
            m.positions.push([(20.0 * ph.sin() * th.cos()) as f32, (20.0 * ph.sin() * th.sin()) as f32, (20.0 * ph.cos()) as f32]);
            m.normals.push([0.0, 0.0, 1.0]);
        }
    }
    for j in 0..nv {
        for i in 0..nu {
            let (a, b) = ((j * nu + i) as u32, (j * nu + (i + 1) % nu) as u32);
            let (c, d) = (a + nu as u32, b + nu as u32);
            m.indices.extend([a, c, b, b, c, d]);
        }
    }
    let t = std::time::Instant::now();
    let g = project(&[part(m)], &spec(ViewKind::Front));
    assert!(!g.visible.is_empty());
    assert!(t.elapsed().as_secs_f64() < 10.0);
}
