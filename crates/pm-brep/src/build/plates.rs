//! Stitch axial bores directly to the end faces of rectangular stock. The circular
//! wires are shared with the wall, so no surface intersection or tolerance search
//! is required, even at the sharp shoulder of a counterbore.
use super::*;
use pm_core::shape::Hole;

fn translated(mut s: &Shape) -> Option<(DVec3, &Shape)> {
    let mut offset = DVec3::ZERO;
    while let Shape::Transform(m, child) = s {
        if m.matrix3 != glam::DMat3::IDENTITY {
            return None;
        }
        offset += m.translation;
        s = child;
    }
    Some((offset, s))
}

fn stock(s: &Shape) -> Option<(DVec3, DVec3, f64)> {
    let (mut center, s) = translated(s)?;
    match s {
        Shape::Box { half } => Some((center, *half, 0.0)),
        Shape::Extrude { profile, h, twist, scale } if *twist == 0.0 && *scale == 1.0 => {
            let mut p = profile;
            while let Profile::Transform(m, child) = p {
                if m.matrix2 != glam::DMat2::IDENTITY {
                    return None;
                }
                center += m.translation.extend(0.0);
                p = child;
            }
            let Profile::Rect { half, radius } = p else { return None };
            center.z += h / 2.0;
            Some((center, half.extend(h / 2.0), *radius))
        }
        _ => None,
    }
}

fn tools(s: &Shape, shift: DVec3, out: &mut Vec<(DVec3, Hole)>) -> bool {
    let Some((d, s)) = translated(s) else { return false };
    match s {
        Shape::Hole(t) => {
            out.push((d + shift, *t));
            true
        }
        Shape::Union(items) => items.iter().all(|i| tools(i, d + shift, out)),
        _ => false,
    }
}

pub(super) fn drill(base: &Shape, cuts: &[Shape], ops: &mut usize) -> Result<Option<Body>> {
    let Some((center, half, corner)) = stock(base) else { return Ok(None) };
    let mut holes = Vec::new();
    if !cuts.iter().all(|c| tools(c, DVec3::ZERO, &mut holes)) || holes.is_empty() || holes.len() > 1024 {
        return Ok(None);
    }
    // Reject edge breakouts and intersecting seats. The ordinary CSG path handles those.
    for (i, (p, t)) in holes.iter().enumerate() {
        let q = (*p - center).truncate().abs() - half.truncate() + DVec2::splat(corner);
        let edge = q.max(DVec2::ZERO).length() + q.max_element().min(0.0) - corner;
        if (p.z - (center.z - half.z)).abs() > EPS
            || (t.height - 2.0 * half.z).abs() > EPS
            || edge + t.seat >= -EPS
            || holes[..i].iter().any(|(a, b)| (*a - *p).truncate().length() <= t.seat + b.seat + EPS)
        {
            return Ok(None);
        }
    }
    let mut body = shape_bodies(base, ops)?.remove(0);
    let mut shell = body.solid.into_boundaries().remove(0);
    let caps = [center.z - half.z, center.z + half.z]
        .map(|z| shell.iter().position(|f| f.vertex_iter().all(|v| (v.point().z - z).abs() < EPS)));
    let [Some(bottom), Some(top)] = caps else { return Ok(None) };
    for (p, t) in holes {
        let vertices: Vec<_> = t.wall().iter().map(|q| builder::vertex(p3(p + DVec3::new(q.x, 0.0, q.y)))).collect();
        let path: Wire = vertices.windows(2).map(|v| builder::line(&v[0], &v[1])).collect();
        // A bottom-to-top meridian swept about +Z has inward normals.
        let mut wall: Shell = builder::rsweep(&path, p3(p), Vector3::unit_z(), Rad(TAU));
        for rim in wall.extract_boundaries() {
            let upper = rim.front_vertex().unwrap().point().z > center.z;
            shell[if upper { top } else { bottom }].try_add_boundary(rim.inverse()).map_err(|e| anyhow!("hole rim: {e:?}"))?;
        }
        shell.append(&mut wall);
    }
    body.solid = Solid::try_new(vec![shell]).map_err(|e| anyhow!("drilled plate: {e:?}"))?;
    Ok(Some(body))
}

// Two boxes with the same extent on one axis form a constant section. Cancel
// interior grid edges and sweep the remaining outline (including L and T shapes).
pub(super) fn box_union(items: &[Shape], ops: &mut usize) -> Result<Option<Vec<Body>>> {
    let [a, b] = items else { return Ok(None) };
    let (Some((p, Shape::Box { half: u })), Some((q, Shape::Box { half: v }))) = (translated(a), translated(b)) else {
        return Ok(None);
    };
    let (a0, a1, b0, b1) = (p - *u, p + *u, q - *v, q + *v);
    let Some(z) = (0..3).find(|&k| a0[k] == b0[k] && a1[k] == b1[k]) else { return Ok(None) };
    let (x, y) = ((z + 1) % 3, (z + 2) % 3);
    let overlap = a1.min(b1) - a0.max(b0);
    if overlap.min_element() < 0.0 || overlap[x].max(overlap[y]) <= EPS {
        return Ok(None);
    }
    let grid = |k: usize| {
        let mut t = vec![a0[k], a1[k], b0[k], b1[k]];
        t.sort_by(f64::total_cmp);
        t.dedup();
        t
    };
    let (xs, ys) = (grid(x), grid(y));
    let mut edges = Vec::new();
    for i in 0..xs.len() - 1 {
        for j in 0..ys.len() - 1 {
            if ![(a0, a1), (b0, b1)].iter().any(|(l, h)| xs[i] >= l[x] && xs[i + 1] <= h[x] && ys[j] >= l[y] && ys[j + 1] <= h[y])
            {
                continue;
            }
            let corners = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1), (i, j)];
            for pair in corners.windows(2) {
                if let Some(k) = edges.iter().position(|e| *e == (pair[1], pair[0])) {
                    edges.swap_remove(k);
                } else {
                    edges.push((pair[0], pair[1]));
                }
            }
        }
    }
    let mut outline = Vec::new();
    let start = edges[0].0;
    let mut at = start;
    loop {
        let Some(k) = edges.iter().position(|e| e.0 == at) else { return Ok(None) };
        outline.push(DVec2::new(xs[at.0], ys[at.1]));
        at = edges.swap_remove(k).1;
        if at == start {
            break;
        }
    }
    if !edges.is_empty() {
        return Ok(None);
    }
    let n = outline.len();
    let points = (0..n)
        .filter_map(|i| {
            let p = outline[i];
            ((p - outline[(i + n - 1) % n]).perp_dot(outline[(i + 1) % n] - p) != 0.0).then_some(p)
        })
        .collect();
    let axes = [DVec3::X, DVec3::Y, DVec3::Z];
    let m = DAffine3::from_cols(axes[x], axes[y], axes[z], axes[z] * a0[z]);
    let plate = extrude(&Profile::Polygon(points), 0.0, a1[z] - a0[z], ops)?;
    Ok(Some(plate.iter().map(|b| transform(b, &m)).collect::<Result<_>>()?))
}
