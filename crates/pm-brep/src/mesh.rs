//! truck solids -> pm_core::Mesh (hard normals between faces, B-rep edges as feature lines).
use crate::build::Body;
use pm_core::Mesh;
use std::collections::HashMap;
use truck_meshalgo::prelude::*;
use truck_modeling::Point3;

pub(crate) fn tessellate_bodies(bodies: &[Body], tol: f64) -> Mesh {
    let tol = if tol.is_finite() && tol > 0.0 { tol } else { 0.1 };
    let mut out = Mesh::default();
    for b in bodies {
        let meshed = b.solid.robust_triangulation(tol);
        for shell in meshed.boundaries() {
            append_shell(shell, &mut out);
        }
    }
    out
}

type MShell = truck_topology::Shell<Point3, PolylineCurve<Point3>, Option<PolygonMesh>>;

fn append_shell(shell: &MShell, out: &mut Mesh) {
    // Each face is appended with its own vertices, so normals are hard across face boundaries.
    let mut face_polys: Vec<PolygonMesh> = Vec::new();
    let mut edge_faces: HashMap<_, Vec<usize>> = HashMap::new();
    let mut edges = Vec::new();
    for face in shell.face_iter() {
        let Some(mut poly) = face.surface() else { continue };
        if !face.orientation() {
            poly.invert();
        }
        let fi = face_polys.len();
        face_polys.push(poly);
        for e in face.edge_iter() {
            let id = e.id();
            let list = edge_faces.entry(id).or_insert_with(|| {
                edges.push(e.clone());
                Vec::new()
            });
            list.push(fi);
        }
    }
    for poly in &face_polys {
        append_poly(poly, out);
    }
    for e in &edges {
        let pts = e.curve().0;
        if pts.len() < 2 {
            continue;
        }
        let faces = &edge_faces[&e.id()];
        // Seam of a periodic surface, or a smooth joint between faces: not a feature edge.
        if faces.len() >= 2 && faces[0] == faces[1] {
            continue;
        }
        if faces.len() == 2 {
            let mid = pts[pts.len() / 2];
            if let (Some(n0), Some(n1)) = (normal_near(&face_polys[faces[0]], mid), normal_near(&face_polys[faces[1]], mid))
                && n0.dot(n1) > 0.995
            {
                continue;
            }
        }
        for w in pts.windows(2) {
            out.edges.push([f3(w[0]), f3(w[1])]);
        }
    }
}

fn f3(p: Point3) -> [f32; 3] {
    [p.x as f32, p.y as f32, p.z as f32]
}

fn normal_near(poly: &PolygonMesh, p: Point3) -> Option<Vector3> {
    let ns = poly.normals();
    let ps = poly.positions();
    let mut best: Option<(f64, Vector3)> = None;
    for f in poly.faces().triangle_iter() {
        for v in f {
            let d = (ps[v.pos] - p).magnitude2();
            if best.is_none_or(|(bd, _)| d < bd) {
                let n = match v.nor {
                    Some(i) if i < ns.len() => ns[i],
                    _ => tri_normal(ps[f[0].pos], ps[f[1].pos], ps[f[2].pos]),
                };
                best = Some((d, n));
            }
        }
    }
    best.map(|(_, n)| n.normalize())
}

fn tri_normal(a: Point3, b: Point3, c: Point3) -> Vector3 {
    let n = (b - a).cross(c - a);
    if n.magnitude2() > 0.0 { n.normalize() } else { Vector3::unit_z() }
}

fn append_poly(poly: &PolygonMesh, out: &mut Mesh) {
    let ps = poly.positions();
    let ns = poly.normals();
    let mut map: HashMap<(usize, Option<usize>), u32> = HashMap::new();
    for tri in poly.faces().triangle_iter() {
        let (a, b, c) = (ps[tri[0].pos], ps[tri[1].pos], ps[tri[2].pos]);
        let fnrm = (b - a).cross(c - a);
        if fnrm.magnitude2() <= 1e-24 {
            continue;
        }
        let fnrm = fnrm.normalize();
        for v in tri {
            let key = (v.pos, v.nor);
            let idx = *map.entry(key).or_insert_with(|| {
                let mut n = match v.nor {
                    Some(i) if i < ns.len() && ns[i].magnitude2() > 0.0 => ns[i].normalize(),
                    _ => fnrm,
                };
                // Surface normals can come back flipped relative to the oriented face.
                if n.dot(fnrm) < 0.0 {
                    n = -n;
                }
                out.positions.push(f3(ps[v.pos]));
                out.normals.push([n.x as f32, n.y as f32, n.z as f32]);
                (out.positions.len() - 1) as u32
            });
            out.indices.push(idx);
        }
    }
}
