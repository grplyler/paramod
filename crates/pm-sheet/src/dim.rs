//! Dimension primitives: horizontal and vertical chains and leader notes, with candidate
//! text positions tried in order (inline first) by `Canvas::finish`.
use crate::canvas::{Canvas, Cand, DIM_W, LabelKind, P, SOLID};
use crate::font::{CAP, text_w};

pub const TEXT: f64 = 3.0;

pub struct DimCtx {
    pub arch: bool,
}

fn marks(c: &mut Canvas, ctx: &DimCtx, a: P, b: P) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = (dx * dx + dy * dy).sqrt();
    if l < 1e-9 {
        return;
    }
    let u = [dx / l, dy / l];
    if ctx.arch {
        c.tick(a);
        c.tick(b);
        // short run-out past the ticks
        c.line([a[0] - u[0] * 1.5, a[1] - u[1] * 1.5], a, DIM_W, SOLID, 0.0, false);
        c.line(b, [b[0] + u[0] * 1.5, b[1] + u[1] * 1.5], DIM_W, SOLID, 0.0, false);
    } else if l >= 8.0 {
        c.arrow(a, [-u[0], -u[1]]);
        c.arrow(b, u);
    } else {
        c.arrow(a, u);
        c.arrow(b, [-u[0], -u[1]]);
        c.line([a[0] - u[0] * 5.0, a[1] - u[1] * 5.0], a, DIM_W, SOLID, 0.0, false);
        c.line(b, [b[0] + u[0] * 5.0, b[1] + u[1] * 5.0], DIM_W, SOLID, 0.0, false);
    }
}

/// Horizontal dimension chain at sheet y. `xs` ascending; `exts[i]` is where point i's feature
/// is (the extension line starts there). `out` (+1/-1) is the side text goes when it does not fit.
pub fn dim_h(c: &mut Canvas, ctx: &DimCtx, xs: &[f64], y: f64, exts: &[f64], texts: &[String], out: f64) {
    for (x, e) in xs.iter().zip(exts) {
        let s = if y > *e { 1.0 } else { -1.0 };
        if (y - e).abs() > 3.0 {
            c.line([*x, e + 1.5 * s], [*x, y + 2.0 * s], DIM_W, SOLID, 0.0, true);
        }
    }
    for i in 0..xs.len().saturating_sub(1) {
        let (a, b) = (xs[i], xs[i + 1]);
        let t = &texts[i];
        let w = text_w(t, TEXT, false);
        let m = (a + b) / 2.0;
        let id = c.new_id();
        c.reg_seg([a, y], [b, y], id);
        marks(c, ctx, [a, y], [b, y]);
        let mut cands = vec![];
        let room = if ctx.arch { 7.0 } else { 8.5 };
        if b - a > w + room {
            for f in [0.5, 0.4, 0.6, 0.3, 0.7, 0.22, 0.78] {
                if ((b - a) * f).min((b - a) * (1.0 - f)) > w / 2.0 + 3.0 {
                    cands.push(Cand { c: [a + (b - a) * f, y], lead: None });
                }
            }
        }
        if i + 1 == xs.len() - 1 {
            cands.push(Cand { c: [b + w / 2.0 + 5.0, y], lead: None });
        }
        if i == 0 {
            cands.push(Cand { c: [a - w / 2.0 - 5.0, y], lead: None });
        }
        for k in [3.6, 7.0, 10.5] {
            for dx in [0.0, 0.5, -0.5, 0.9, -0.9, 1.4, -1.4] {
                cands.push(Cand { c: [m + dx * w, y + out * k], lead: Some([m, y]) });
            }
        }
        for dx in [0.0, 0.6, -0.6, 1.2, -1.2] {
            cands.push(Cand { c: [m + dx * w, y - out * 3.6], lead: Some([m, y]) });
        }
        c.label(t, cands, TEXT, false, id, LabelKind::Dim { a: [a, y], b: [b, y] });
    }
}

/// Vertical dimension chain at sheet x with horizontal text. `ys` ascending.
pub fn dim_v(c: &mut Canvas, ctx: &DimCtx, ys: &[f64], x: f64, exts: &[f64], texts: &[String], out: f64) {
    for (y, e) in ys.iter().zip(exts) {
        let s = if x > *e { 1.0 } else { -1.0 };
        if (x - e).abs() > 3.0 {
            c.line([e + 1.5 * s, *y], [x + 2.0 * s, *y], DIM_W, SOLID, 0.0, true);
        }
    }
    let h = TEXT * CAP;
    for i in 0..ys.len().saturating_sub(1) {
        let (a, b) = (ys[i], ys[i + 1]);
        let t = &texts[i];
        let w = text_w(t, TEXT, false);
        let m = (a + b) / 2.0;
        let id = c.new_id();
        c.reg_seg([x, a], [x, b], id);
        marks(c, ctx, [x, a], [x, b]);
        let mut cands = vec![];
        let room = if ctx.arch { 6.0 } else { 11.0 };
        if b - a > h + room {
            for f in [0.5, 0.4, 0.6, 0.3, 0.7, 0.2, 0.8] {
                if ((b - a) * f).min((b - a) * (1.0 - f)) > h / 2.0 + 3.0 {
                    cands.push(Cand { c: [x, a + (b - a) * f], lead: None });
                }
            }
        }
        for side in [out, -out] {
            for dx in [w / 2.0 + 2.2, w / 2.0 + 4.5, w / 2.0 + 8.0] {
                for dy in [0.0, 2.0, -2.0, 4.0, -4.0, 6.0, -6.0, 9.0, -9.0] {
                    cands.push(Cand { c: [x + side * dx, m + dy], lead: Some([x, m]) });
                }
            }
        }
        c.label(t, cands, TEXT, false, id, LabelKind::Dim { a: [x, a], b: [x, b] });
    }
}

/// Leader note for a circle or arc: text placed around it, arrow at the rim.
///
/// `prefer` is the direction (radians) to try first: for an arc, away from where its rim is drawn.
pub fn circle_note(c: &mut Canvas, center: P, r: f64, text: &str, prefer: Option<f64>) {
    let w = text_w(text, TEXT, false);
    let mut cands = vec![];
    if let Some(a) = prefer {
        let a = a.to_degrees();
        for dist in [5.0, 9.0, 15.0] {
            for off in [0.0, 25.0, -25.0, 50.0, -50.0] {
                cands.push(note_cand(center, r, a + off, dist, w));
            }
        }
    }
    for dist in [6.0, 11.0, 18.0, 28.0, 40.0] {
        for ang in [45.0f64, 135.0, 315.0, 225.0, 90.0, 0.0, 180.0, 270.0, 20.0, 160.0, 200.0, 340.0] {
            cands.push(note_cand(center, r, ang, dist, w));
        }
    }
    c.label(text, cands, TEXT, false, 0, LabelKind::Note { arrow: true });
}

fn note_cand(center: P, r: f64, ang_deg: f64, dist: f64, w: f64) -> Cand {
    let (s, co) = ang_deg.to_radians().sin_cos();
    let edge = [center[0] + co * r, center[1] + s * r];
    let mut p = [edge[0] + co * dist, edge[1] + s * dist];
    if co > 0.3 {
        p[0] += w / 2.0;
    } else if co < -0.3 {
        p[0] -= w / 2.0;
    }
    Cand { c: p, lead: Some(edge) }
}
