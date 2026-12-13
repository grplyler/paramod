//! Sample signed fields of the actual CSG, including voids. A negative value of
//! max(a,b) is an interior witness in both parts. Zero alone is contact.
//! Positive values are estimates only: some fields are conservative bounds.
use crate::{Engine, MotionResult};
use glam::{DAffine3, DVec3};
use pm_sdf::DistanceField;
use serde_json::{Value, json};
use std::collections::BTreeMap;

struct Part {
    field: DistanceField,
    points: Vec<DVec3>,
    center: DVec3,
    half: DVec3,
}

struct Pose {
    xf: DAffine3,
    inv: DAffine3,
    lo: DVec3,
    hi: DVec3,
}

impl Part {
    fn pose(&self, xf: DAffine3) -> Pose {
        let c = xf.transform_point3(self.center);
        let h = xf.matrix3.abs() * self.half;
        Pose { xf, inv: xf.inverse(), lo: c - h, hi: c + h }
    }
}

fn sample(a: &Part, b: &Part, pa: &Pose, pb: &Pose, limit: f64) -> Option<(f64, DVec3)> {
    let lo = pa.lo.max(pb.lo);
    let hi = pa.hi.min(pb.hi);
    if (lo - hi).max(DVec3::ZERO).length() > limit {
        return None;
    }
    let center = (lo + hi) * 0.5;
    let half = (hi - lo).abs() * 0.5;
    let value = |p| a.field.at(pa.inv.transform_point3(p)).max(b.field.at(pb.inv.transform_point3(p)));
    let mut best = (value(center), center);
    let mut probe = |p| {
        let d = value(p);
        if d < best.0 {
            best = (d, p);
        }
    };
    for (part, pose) in [(a, pa), (b, pb)] {
        for &p in &part.points {
            let q = pose.xf.transform_point3(p);
            if (q - center).abs().cmple(half + DVec3::splat(limit)).all() {
                probe(q);
            }
        }
    }
    // Interior grid catches containment and crossing bars with no vertices inside.
    for x in -2..=2 {
        for y in -2..=2 {
            for z in -2..=2 {
                probe(center + half * DVec3::new(x as f64, y as f64, z as f64) * 0.4);
            }
        }
    }
    // Refine a promising point, particularly when only a surface sample lies
    // inside the other part. Keep searching for a strict interior witness.
    let mut step = half.max_element().max(limit) * 0.5;
    for _ in 0..24 {
        let p = best.1;
        for axis in [DVec3::X, DVec3::Y, DVec3::Z] {
            for sign in [-1.0, 1.0] {
                let q = p + axis * (step * sign);
                let d = value(q);
                if d < best.0 {
                    best = (d, q);
                }
            }
        }
        step *= 0.5;
    }
    Some(best)
}

pub(crate) fn check(e: &Engine, motion: Option<&MotionResult>, samples: usize, clearance: f64) -> Value {
    let parts: Vec<_> = e
        .scene()
        .parts
        .iter()
        .zip(e.meshes())
        .map(|(part, mesh)| {
            let (lo, hi) = pm_sdf::bounds(&part.shape)?;
            let vertices = &mesh.mesh.positions;
            if vertices.is_empty() {
                return None;
            }
            let points = vertices.iter().step_by(vertices.len().div_ceil(256)).map(|p| DVec3::from(p.map(f64::from))).collect();
            Some(Part { field: DistanceField::new(&part.shape), points, center: (hi + lo) * 0.5, half: (hi - lo) * 0.5 })
        })
        .collect();
    let n = motion.map_or(1, |r| r.frames.len().min(samples));
    let mut hits = BTreeMap::new();
    let mut checked = 0usize;
    let mut candidates = 0usize;
    let mut truncated = false;
    let mut nonfinite = false;
    let eps = 1e-6 / e.scene().unit.to_mm();
    let mut poses_checked = 0;
    'frames: for k in 0..n {
        let frame = motion.map(|r| &r.frames[k * (r.frames.len() - 1) / (n - 1).max(1)]);
        let poses: Vec<_> = parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let xf =
                    motion.and_then(|r| r.part_body[i]).and_then(|b| frame?.bodies.get(b)).copied().unwrap_or(DAffine3::IDENTITY);
                p.as_ref().map(|p| p.pose(xf))
            })
            .collect();
        for (i, a) in parts.iter().enumerate() {
            let (Some(a), Some(pa)) = (a, &poses[i]) else { continue };
            for j in i + 1..parts.len() {
                let (Some(b), Some(pb)) = (&parts[j], &poses[j]) else { continue };
                if checked >= 2_000_000 || candidates >= 12_000 {
                    truncated = true;
                    break 'frames;
                }
                checked += 1;
                let Some((d, p)) = sample(a, b, pa, pb, clearance + eps) else { continue };
                candidates += 1;
                let gap = 2.0 * d;
                if !gap.is_finite() {
                    nonfinite = true;
                    continue;
                }
                if gap <= eps || gap < clearance {
                    let hit = hits.entry((i, j)).or_insert((f64::INFINITY, p, None));
                    if gap < hit.0 {
                        *hit = (gap, p, frame.map(|f| f.time));
                    }
                }
            }
        }
        poses_checked += 1;
    }
    let path = |i: usize| {
        let part = &e.scene().parts[i];
        part.path.iter().chain([&part.name]).cloned().collect::<Vec<_>>().join("/")
    };
    let overlap = hits.values().filter(|(d, _, _)| *d < -eps).count();
    let short = hits.values().filter(|(d, _, _)| *d >= -eps && clearance > 0.0 && *d < clearance).count();
    let mut pairs: Vec<_> = hits.into_iter().collect();
    pairs.sort_by(|(_, (a, _, _)), (_, (b, _, _))| a.total_cmp(b));
    let reports: Vec<_> = pairs
        .iter()
        .take(100)
        .map(|&((i, j), (gap, p, t))| {
            json!({
                "parts":[path(i),path(j)], "indices":[i,j], "time_s":t, "point":p.to_array(),
                "kind":if gap < -eps {"interference"} else if gap<=eps {"contact"} else {"below_clearance"},
                "estimated_gap":gap
            })
        })
        .collect();
    json!({"method":"Sampled signed distances. Thin overlaps and events between frames can be missed. Gaps are estimates in model units.",
        "sampled_poses":poses_checked,"planned_poses":n,"requested_clearance":clearance,"pairs_checked":checked,
        "interferences":overlap,"clearance_violations":short,"pairs":reports,
        "omitted_pairs":pairs.len().saturating_sub(100),"incomplete":truncated || nonfinite || n==0 || parts.iter().any(Option::is_none)})
}
