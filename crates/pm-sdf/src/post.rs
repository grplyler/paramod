//! Mesh finishing: weld, drop degenerate triangles, split vertices on creases (hard shading), and
//! extract crease edges chained into clean straight runs.
use crate::dc::{FxMap, Raw};
use pm_core::Mesh;
use pm_core::glam::DVec3;

fn find(p: &mut [u32], mut x: u32) -> u32 {
    while p[x as usize] != x {
        p[x as usize] = p[p[x as usize] as usize];
        x = p[x as usize];
    }
    x
}

fn union(p: &mut [u32], a: u32, b: u32) {
    let (a, b) = (find(p, a), find(p, b));
    if a != b {
        p[a.max(b) as usize] = a.min(b);
    }
}

#[inline]
fn ekey(a: u32, b: u32) -> u64 {
    ((a.min(b) as u64) << 32) | a.max(b) as u64
}

pub(crate) fn finish(raw: Raw, h: f64, crease_deg: f64) -> Mesh {
    // Weld identical positions (QEF clamping can land two cells on one grid corner).
    let mut remap = vec![0u32; raw.positions.len()];
    let mut pos: Vec<DVec3> = Vec::with_capacity(raw.positions.len());
    let mut seen: FxMap<[u64; 3], u32> = FxMap::default();
    for (i, p) in raw.positions.iter().enumerate() {
        let k = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        remap[i] = *seen.entry(k).or_insert_with(|| {
            pos.push(*p);
            (pos.len() - 1) as u32
        });
    }
    let min_area2 = (1e-9 * h * h).powi(2);
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(raw.tris.len());
    let mut fnorm: Vec<DVec3> = Vec::with_capacity(raw.tris.len());
    for t in &raw.tris {
        let t = t.map(|i| remap[i as usize]);
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            continue;
        }
        let c = (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]);
        if c.length_squared() <= min_area2 * 4.0 {
            continue;
        }
        tris.push(t);
        fnorm.push(c.normalize());
    }

    // Edge -> faces.
    let mut emap: FxMap<u64, (u32, u32, u32)> = FxMap::default(); // (f0, f1, count)
    for (f, t) in tris.iter().enumerate() {
        for s in 0..3 {
            let e = emap.entry(ekey(t[s], t[(s + 1) % 3])).or_insert((f as u32, u32::MAX, 0));
            if e.2 == 1 {
                e.1 = f as u32;
            }
            e.2 += 1;
        }
    }
    let cos_c = crease_deg.to_radians().cos();
    let mut parent: Vec<u32> = (0..tris.len() as u32 * 3).collect();
    let slot = |f: u32, v: u32| -> u32 {
        let t = tris[f as usize];
        f * 3 + if t[0] == v { 0 } else if t[1] == v { 1 } else { 2 }
    };
    let mut crease: Vec<(u32, u32)> = Vec::new();
    for (&k, &(f0, f1, n)) in &emap {
        let (a, b) = ((k >> 32) as u32, k as u32);
        if n == 2 && fnorm[f0 as usize].dot(fnorm[f1 as usize]) >= cos_c {
            union(&mut parent, slot(f0, a), slot(f1, a));
            union(&mut parent, slot(f0, b), slot(f1, b));
        } else {
            crease.push((a, b));
        }
    }

    // One output vertex per corner group; angle-weighted normals.
    let mut out = Mesh::default();
    let mut group: FxMap<u32, u32> = FxMap::default();
    let mut acc: Vec<DVec3> = Vec::new();
    out.indices.reserve(tris.len() * 3);
    for (f, t) in tris.iter().enumerate() {
        for s in 0..3 {
            let root = find(&mut parent, f as u32 * 3 + s as u32);
            let v = t[s] as usize;
            let id = *group.entry(root).or_insert_with(|| {
                let p = pos[v];
                out.positions.push([p.x as f32, p.y as f32, p.z as f32]);
                acc.push(DVec3::ZERO);
                (acc.len() - 1) as u32
            });
            let (p, a, b) = (pos[v], pos[t[(s + 1) % 3] as usize], pos[t[(s + 2) % 3] as usize]);
            let ang = (a - p).normalize_or_zero().dot((b - p).normalize_or_zero()).clamp(-1.0, 1.0).acos();
            acc[id as usize] += fnorm[f] * ang;
            out.indices.push(id);
        }
    }
    out.normals = acc
        .iter()
        .map(|n| {
            let n = n.normalize_or_zero();
            [n.x as f32, n.y as f32, n.z as f32]
        })
        .collect();
    out.edges = chain(&crease, &pos, 0.2 * h);
    out
}

/// Chain crease edges into polylines and merge nearly collinear runs (within `tol`).
fn chain(edges: &[(u32, u32)], pos: &[DVec3], tol: f64) -> Vec<[[f32; 3]; 2]> {
    let mut adj: FxMap<u32, Vec<(u32, usize)>> = FxMap::default();
    for (i, &(a, b)) in edges.iter().enumerate() {
        adj.entry(a).or_default().push((b, i));
        adj.entry(b).or_default().push((a, i));
    }
    let mut used = vec![false; edges.len()];
    let mut lines: Vec<Vec<u32>> = Vec::new();
    let walk = |start: u32, first: usize, used: &mut Vec<bool>| {
        let mut line = vec![start];
        let mut cur = start;
        let mut e = first;
        loop {
            used[e] = true;
            let (a, b) = edges[e];
            let nxt = if a == cur { b } else { a };
            line.push(nxt);
            cur = nxt;
            let nb = &adj[&cur];
            if nb.len() != 2 {
                break;
            }
            match nb.iter().find(|&&(_, i)| !used[i]) {
                Some(&(_, i)) => e = i,
                None => break,
            }
        }
        line
    };
    let mut starts: Vec<u32> = adj.iter().filter(|(_, v)| v.len() != 2).map(|(&k, _)| k).collect();
    starts.sort_unstable();
    for s in starts {
        for &(_, i) in adj[&s].clone().iter() {
            if !used[i] {
                lines.push(walk(s, i, &mut used));
            }
        }
    }
    for i in 0..edges.len() {
        if !used[i] {
            lines.push(walk(edges[i].0, i, &mut used));
        }
    }
    let mut out = Vec::new();
    let f = |p: DVec3| [p.x as f32, p.y as f32, p.z as f32];
    for line in lines {
        let pts: Vec<DVec3> = line.iter().map(|&v| pos[v as usize]).collect();
        let mut s = 0;
        while s + 1 < pts.len() {
            let mut e = s + 1;
            while e + 1 < pts.len() {
                let (a, b) = (pts[s], pts[e + 1]);
                let ab = b - a;
                let l2 = ab.length_squared();
                let fits = (s + 1..=e).all(|m| {
                    let t = if l2 > 0.0 { ((pts[m] - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    (pts[m] - (a + ab * t)).length() <= tol
                });
                if !fits {
                    break;
                }
                e += 1;
            }
            out.push([f(pts[s]), f(pts[e])]);
            s = e;
        }
    }
    out
}
