//! Silhouette and boundary edges of a triangle soup for a view direction.
use crate::weld::Welder;
use pm_core::glam::DVec3;
use std::collections::HashMap;

pub fn silhouette_edges(tris: &[[DVec3; 3]], d: DVec3, tol: f64, skip: Option<(usize, f64)>) -> Vec<[DVec3; 2]> {
    let mut w = Welder::new(tol);
    let mut map: HashMap<(u32, u32), Vec<f64>> = HashMap::new();
    for t in tris {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let l = n.length();
        if l < 1e-300 {
            continue;
        }
        let s = n.dot(d) / l;
        let id = [w.id(t[0]), w.id(t[1]), w.id(t[2])];
        for i in 0..3 {
            let (a, b) = (id[i], id[(i + 1) % 3]);
            if a == b {
                continue;
            }
            map.entry((a.min(b), a.max(b))).or_default().push(s);
        }
    }
    const T: f64 = 1e-6;
    let mut out = Vec::new();
    for ((a, b), ss) in map {
        let sil = if ss.len() == 1 {
            true
        } else {
            let mn = ss.iter().cloned().fold(f64::MAX, f64::min);
            let mx = ss.iter().cloned().fold(f64::MIN, f64::max);
            // front = s < 0, back = s > 0; edge-on counts as both
            mn <= T && mx >= -T && !(mn.abs() < T && mx.abs() < T)
        };
        if !sil {
            continue;
        }
        let (pa, pb) = (w.pts[a as usize], w.pts[b as usize]);
        if let Some((axis, off)) = skip
            && pa[axis] == off
            && pb[axis] == off
        {
            continue;
        }
        out.push([pa, pb]);
    }
    out.sort_by(|a, b| a[0].x.total_cmp(&b[0].x).then(a[0].y.total_cmp(&b[0].y)).then(a[0].z.total_cmp(&b[0].z)));
    out
}
