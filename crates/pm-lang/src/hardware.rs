//! Axial tools and hardware. Dimensions are explicit, in the document's own unit.
use crate::value::{Args, R, err};
use glam::DVec2;
use pm_core::{Profile, Shape, shape::Hole};
use std::f64::consts::TAU;

// Existing Pmod files can import components with these names. Explicit imports win.
pub const NAMES: &[&str] = &["hole", "thread", "bearing", "washer", "bolt", "nut"];

pub fn call(name: &str, args: Args) -> R<Shape> {
    let span = args.span;
    let slots: &[&str] = match name {
        "hole" => &["d", "h", "countersink", "angle", "counterbore", "depth"],
        "thread" => &["d", "h", "pitch", "depth", "left"],
        "bolt" => &["d", "h", "head_d", "head_h", "pitch"],
        "nut" => &["d", "h", "across"],
        _ => &["d", "h", "outer"],
    };
    let mut b = args.bind(slots, &[])?;
    let r = b.req_pos("d")? / 2.0;
    let h = b.req_pos("h")?;
    match name {
        "hole" => {
            let tapered = b.has("countersink");
            if tapered && b.has("counterbore") {
                return err(span, "choose either countersink or counterbore");
            }
            if b.has("angle") && !tapered || b.has("depth") && !b.has("counterbore") {
                return err(span, "angle requires countersink, depth requires counterbore");
            }
            let (seat, depth) = if tapered {
                let seat = b.req_pos("countersink")? / 2.0;
                let a = b.num_or("angle", 90.0)?;
                if !(a > 0.0 && a < 180.0) {
                    return err(span, "included countersink angle must be between 0 and 180 degrees");
                }
                (seat, (seat - r) / (a.to_radians() * 0.5).tan())
            } else if b.has("counterbore") {
                (b.req_pos("counterbore")? / 2.0, b.req_pos("depth")?)
            } else {
                (r, 0.0)
            };
            if (depth != 0.0 || tapered) && seat <= r {
                return err(span, "seat diameter must exceed hole diameter d");
            }
            if depth >= h {
                return err(span, "seat depth must be smaller than h. Increase thickness or reduce the seat");
            }
            Ok(Shape::Hole(Hole { radius: r, height: h, seat, depth, tapered }))
        }
        "thread" => {
            let pitch = b.req_pos("pitch")?;
            let depth = b.num_or("depth", 0.6 * pitch)?;
            let left = b.bool_or("left", false)?;
            thread(r, h, pitch, depth, left, span)
        }
        "nut" => {
            let across = b.req_pos("across")?;
            if across <= 2.0 * r {
                return err(span, "nut width across flats must exceed d");
            }
            let hex = (0..6).map(|i| DVec2::from_angle(TAU * i as f64 / 6.0) * (across / 3f64.sqrt())).collect();
            let profile = Profile::Diff(Box::new(Profile::Polygon(hex)), vec![Profile::Circle { r }]);
            Ok(Shape::Extrude { profile, h, twist: 0.0, scale: 1.0 })
        }
        "bolt" => {
            let head = b.req_pos("head_d")? / 2.0;
            let cap = b.req_pos("head_h")?;
            if head <= r {
                return err(span, "bolt head_d must exceed d");
            }
            if b.has("pitch") {
                let pitch = b.req_pos("pitch")?;
                let shaft = thread(r, h, pitch, 0.6 * pitch, false, span)?;
                let top = axial(&[
                    (0.0, h - cap.min(h) * 0.01),
                    (r, h - cap.min(h) * 0.01),
                    (r, h),
                    (head, h),
                    (head, h + cap),
                    (0.0, h + cap),
                ]);
                Ok(Shape::Union(vec![shaft, top]))
            } else {
                Ok(axial(&[(0.0, 0.0), (r, 0.0), (r, h), (head, h), (head, h + cap), (0.0, h + cap)]))
            }
        }
        _ => {
            let outer = b.req_pos("outer")? / 2.0;
            if outer <= r {
                return err(span, "outer diameter must exceed bore diameter d");
            }
            Ok(axial(&[(r, 0.0), (outer, 0.0), (outer, h), (r, h)]))
        }
    }
}

fn axial(points: &[(f64, f64)]) -> Shape {
    let p = points.iter().map(|&(r, z)| DVec2::new(r, z)).collect();
    Shape::Revolve { profile: Profile::Polygon(p), angle: TAU }
}

fn thread(radius: f64, h: f64, pitch: f64, depth: f64, left: bool, span: pm_core::Span) -> R<Shape> {
    if !(depth > 0.0 && depth < radius) {
        return err(span, "thread depth must be positive and less than d/2. Reduce pitch or supply depth");
    }
    Ok(Shape::Thread { radius, h, pitch: if left { -pitch } else { pitch }, depth })
}
