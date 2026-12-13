//! Conservative axis-aligned bounds of the IR.
use pm_core::glam::{DAffine2, DAffine3, DVec2, DVec3};
use pm_core::{Profile, Seg2, Shape};

type B2 = (DVec2, DVec2);
type B3 = (DVec3, DVec3);

fn u2(a: Option<B2>, b: Option<B2>) -> Option<B2> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
        (a, None) => a,
        (None, b) => b,
    }
}

fn u3(a: Option<B3>, b: Option<B3>) -> Option<B3> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
        (a, None) => a,
        (None, b) => b,
    }
}

fn i3(a: B3, b: B3) -> Option<B3> {
    let lo = a.0.max(b.0);
    let hi = a.1.min(b.1);
    (lo.cmple(hi).all()).then_some((lo, hi))
}

pub(crate) fn profile(p: &Profile) -> Option<B2> {
    match p {
        Profile::Rect { half, .. } => {
            let h = half.abs();
            (h.min_element() > 0.0).then_some((-h, h))
        }
        Profile::Circle { r } => (*r > 0.0).then_some((DVec2::splat(-r), DVec2::splat(*r))),
        Profile::Polygon(pts) => {
            if pts.len() < 3 {
                return None;
            }
            pts.iter().fold(None, |b, &q| u2(b, Some((q, q))))
        }
        Profile::Path(path) => {
            let mut b = Some((path.start, path.start));
            for s in &path.segs {
                match *s {
                    Seg2::Line { to } => b = u2(b, Some((to, to))),
                    Seg2::Arc { to, center, .. } => {
                        let r = (to - center).length();
                        b = u2(b, Some((center - DVec2::splat(r), center + DVec2::splat(r))));
                    }
                }
            }
            b
        }
        Profile::Union(c) => c.iter().fold(None, |b, p| u2(b, profile(p))),
        Profile::Diff(a, _) => profile(a),
        Profile::Inter(c) => {
            let mut it = c.iter();
            let mut b = profile(it.next()?)?;
            for p in it {
                let o = profile(p)?;
                b = (b.0.max(o.0), b.1.min(o.1));
                if !b.0.cmple(b.1).all() {
                    return None;
                }
            }
            Some(b)
        }
        Profile::Offset(c, d) => {
            let b = profile(c)?;
            let d = d.max(0.0);
            Some((b.0 - DVec2::splat(d), b.1 + DVec2::splat(d)))
        }
        Profile::Transform(t, c) => profile(c).map(|b| xf2(t, b)),
    }
}

fn xf2(t: &DAffine2, b: B2) -> B2 {
    let mut lo = DVec2::splat(f64::INFINITY);
    let mut hi = -lo;
    for k in 0..4 {
        let q = DVec2::new(if k & 1 == 0 { b.0.x } else { b.1.x }, if k & 2 == 0 { b.0.y } else { b.1.y });
        let w = t.transform_point2(q);
        lo = lo.min(w);
        hi = hi.max(w);
    }
    (lo, hi)
}

fn xf3(t: &DAffine3, b: B3) -> B3 {
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = -lo;
    for k in 0..8 {
        let q = DVec3::new(
            if k & 1 == 0 { b.0.x } else { b.1.x },
            if k & 2 == 0 { b.0.y } else { b.1.y },
            if k & 4 == 0 { b.0.z } else { b.1.z },
        );
        let w = t.transform_point3(q);
        lo = lo.min(w);
        hi = hi.max(w);
    }
    (lo, hi)
}

pub(crate) fn shape(s: &Shape) -> Option<B3> {
    match s {
        Shape::Hole(tool) => {
            let r = tool.seat;
            Some((DVec3::new(-r, -r, -tool.overrun()), DVec3::new(r, r, tool.height + tool.overrun())))
        }
        Shape::Thread { radius, h, .. } => Some((DVec3::new(-*radius, -*radius, 0.0), DVec3::new(*radius, *radius, *h))),
        Shape::Box { half } => {
            let h = half.abs();
            (h.min_element() > 0.0).then_some((-h, h))
        }
        Shape::Sphere { r } => (*r > 0.0).then_some((DVec3::splat(-r), DVec3::splat(*r))),
        Shape::Cone { r1, r2, h } => {
            let r = r1.max(*r2);
            (*h > 0.0 && r > 0.0).then_some((DVec3::new(-r, -r, 0.0), DVec3::new(r, r, *h)))
        }
        Shape::Torus { major, minor } => {
            if *minor <= 0.0 {
                return None;
            }
            let r = major.abs() + minor;
            Some((DVec3::new(-r, -r, -minor), DVec3::new(r, r, *minor)))
        }
        Shape::Extrude { profile: p, h, twist, scale } => {
            if *h <= 0.0 {
                return None;
            }
            let (lo, hi) = profile(p)?;
            let (lo, hi) = if *twist != 0.0 {
                let r = [lo, hi, DVec2::new(lo.x, hi.y), DVec2::new(hi.x, lo.y)]
                    .iter()
                    .fold(0.0f64, |m, q| m.max(q.length()))
                    * scale.max(1.0);
                (DVec2::splat(-r), DVec2::splat(r))
            } else if *scale != 1.0 {
                let s = scale.max(0.0);
                (lo.min(lo * s), hi.max(hi * s))
            } else {
                (lo, hi)
            };
            Some((lo.extend(0.0), hi.extend(*h)))
        }
        Shape::Revolve { profile: p, .. } => {
            let (lo, hi) = profile(p)?;
            let r = lo.x.abs().max(hi.x.abs());
            Some((DVec3::new(-r, -r, lo.y), DVec3::new(r, r, hi.y)))
        }
        Shape::Union(c) | Shape::Blend { children: c, .. } => {
            let b = c.iter().fold(None, |b, s| u3(b, shape(s)))?;
            let k = if let Shape::Blend { k, .. } = s { k.max(0.0) * 0.25 } else { 0.0 };
            Some((b.0 - DVec3::splat(k), b.1 + DVec3::splat(k)))
        }
        Shape::Diff(a, _) => shape(a),
        Shape::Inter(c) => {
            let mut it = c.iter();
            let mut b = shape(it.next()?)?;
            for s in it {
                b = i3(b, shape(s)?)?;
            }
            Some(b)
        }
        Shape::Transform(t, c) => shape(c).map(|b| xf3(t, b)),
        Shape::Fillet { child, .. } | Shape::Shell { child, .. } => shape(child),
        Shape::Offset { d, child } => {
            let b = shape(child)?;
            let d = d.max(0.0);
            Some((b.0 - DVec3::splat(d), b.1 + DVec3::splat(d)))
        }
    }
}
