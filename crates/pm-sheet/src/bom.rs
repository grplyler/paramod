//! Parts list table (above the title block) and item balloons on the pictorial view.
use crate::BomRow;
use crate::canvas::{Align, Canvas, P, Rect, SOLID};
use crate::font::{CAP, text_w};

/// A planned table: size is known before the views are packed so the area can be kept clear.
pub struct Table {
    pub w: f64,
    pub h: f64,
    cols: Vec<f64>,
    rows: Vec<[String; 5]>,
    fs: f64,
    pitch: f64,
    pub truncated: bool,
}

const HEAD: [&str; 5] = ["ITEM", "PART", "QTY", "MATERIAL", "SIZE (MM)"];

/// Plan the table for `bom` within `max_w` x `max_h` mm; `None` for fewer than two rows.
pub fn plan(bom: &[BomRow], scale: f64, max_w: f64, max_h: f64) -> Option<Table> {
    if bom.len() < 2 {
        return None;
    }
    let fs = 2.6 * scale;
    let mut pitch = 5.0 * scale;
    let mut rows: Vec<[String; 5]> = bom
        .iter()
        .map(|r| [r.item.to_string(), r.name.clone(), r.qty.to_string(), r.material.clone(), r.size.clone()])
        .collect();
    let mut truncated = false;
    // shrink the pitch, then drop rows, until the table fits the height
    let fits = |n: usize, p: f64| (n as f64 + 1.0) * p + 0.0 <= max_h;
    while !fits(rows.len(), pitch) && pitch > 3.6 {
        pitch -= 0.2;
    }
    while !fits(rows.len(), pitch) && rows.len() > 2 {
        rows.pop();
        truncated = true;
    }
    let pad = 3.0;
    let mut cols: Vec<f64> = (0..5)
        .map(|c| {
            let head = text_w(HEAD[c], fs * 0.85, true);
            rows.iter().map(|r| text_w(&r[c], fs, false)).fold(head, f64::max) + pad * 2.0
        })
        .collect();
    cols[0] = cols[0].max(12.0);
    cols[2] = cols[2].max(11.0);
    let total: f64 = cols.iter().sum();
    if total > max_w {
        // squeeze the name column first
        let over = total - max_w;
        let min_name = 24.0;
        cols[1] = (cols[1] - over).max(min_name);
    }
    let total: f64 = cols.iter().sum();
    let h = (rows.len() as f64 + 1.0) * pitch;
    (total <= max_w + 1e-9).then_some(Table { w: total, h, cols, rows, fs, pitch, truncated })
}

impl Table {
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    pub fn rect(&self, x1: f64, y0: f64) -> Rect {
        Rect { x0: x1 - self.w, y0, x1, y1: y0 + self.h }
    }

    /// Draw with the bottom right corner at (x1, y0).
    pub fn draw(&self, cv: &mut Canvas, x1: f64, y0: f64) {
        let r = self.rect(x1, y0);
        let line = |cv: &mut Canvas, a: P, b: P, w: f64| cv.line(a, b, w, SOLID, 0.0, false);
        for (a, b) in [([r.x0, r.y0], [r.x1, r.y0]), ([r.x1, r.y0], [r.x1, r.y1]), ([r.x1, r.y1], [r.x0, r.y1]), ([r.x0, r.y1], [r.x0, r.y0])] {
            line(cv, a, b, 0.35);
        }
        // header on top, then one line per row
        let mut x = r.x0;
        let n = self.rows.len();
        for k in 1..=n {
            let y = r.y1 - k as f64 * self.pitch;
            line(cv, [r.x0, y], [r.x1, y], if k == 1 { 0.35 } else { 0.15 });
        }
        let base = |row_top: f64| row_top - self.pitch / 2.0 - self.fs * CAP / 2.0;
        for (c, w) in self.cols.iter().enumerate() {
            if c > 0 {
                line(cv, [x, r.y0], [x, r.y1], 0.25);
            }
            let (ax, al) = match c {
                0 | 2 => (x + w / 2.0, Align::C),
                _ => (x + 3.0, Align::L),
            };
            cv.text_raw(ax, base(r.y1), HEAD[c], self.fs * 0.85, true, al);
            for (i, row) in self.rows.iter().enumerate() {
                let top = r.y1 - (i as f64 + 1.0) * self.pitch;
                cv.text_raw(ax, base(top), &row[c], self.fs, false, al);
            }
            x += w;
        }
    }
}

const BALLOON_R: f64 = 3.2;

/// Item balloons around the pictorial view: one per item, each with a leader to a visible edge of
/// the view. All or nothing: returns false (drawing nothing) when they do not all fit clear of the
/// linework and text already on the sheet. `edges` are the view's visible segments in sheet mm,
/// `body` its bounding box. Per-part geometry is not available on a sheet, so leaders point at
/// edges spread across the view and are indicative only.
pub fn balloons(cv: &mut Canvas, items: &[usize], body: Rect, edges: &[(P, P)]) -> bool {
    let mut mids: Vec<P> = edges
        .iter()
        .filter(|(a, b)| ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt() >= 3.0)
        .map(|(a, b)| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0])
        .collect();
    if items.is_empty() || mids.len() < items.len() {
        return false;
    }
    mids.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    let centre = [(body.x0 + body.x1) / 2.0, (body.y0 + body.y1) / 2.0];
    let keep_out = body.grow(1.0);
    let mut placed: Vec<(P, P, usize)> = vec![];
    let mut rects: Vec<Rect> = vec![];
    for (i, &item) in items.iter().enumerate() {
        let target = mids[((i as f64 + 0.5) / items.len() as f64 * mids.len() as f64) as usize % mids.len()];
        let (mut dx, mut dy) = (target[0] - centre[0], target[1] - centre[1]);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-6 {
            (dx, dy) = (0.0, 1.0);
        } else {
            (dx, dy) = (dx / len, dy / len);
        }
        let mut found = None;
        'cand: for d in (6..=70).step_by(3) {
            for deg in [0.0f64, 20.0, -20.0, 40.0, -40.0, 65.0, -65.0] {
                let (s, c) = deg.to_radians().sin_cos();
                let dir = [dx * c - dy * s, dx * s + dy * c];
                let p = [target[0] + dir[0] * d as f64, target[1] + dir[1] * d as f64];
                let r = Rect::centered(p, 2.0 * BALLOON_R, 2.0 * BALLOON_R);
                if r.overlaps(&keep_out) || !cv.spot_free(&r, 0.8) || rects.iter().any(|o| o.grow(1.5).overlaps(&r)) {
                    continue;
                }
                if !cv.path_clear(p, target) || placed.iter().any(|(q, t, _)| segs_cross(p, target, *q, *t)) {
                    continue;
                }
                found = Some(p);
                break 'cand;
            }
        }
        let Some(p) = found else { return false };
        rects.push(Rect::centered(p, 2.0 * BALLOON_R, 2.0 * BALLOON_R));
        placed.push((p, target, item));
    }
    for (p, target, item) in placed {
        let segs = 28;
        for k in 0..segs {
            let pt = |k: usize| {
                let a = k as f64 / segs as f64 * std::f64::consts::TAU;
                [p[0] + BALLOON_R * a.cos(), p[1] + BALLOON_R * a.sin()]
            };
            cv.line(pt(k), pt(k + 1), 0.3, SOLID, 0.0, true);
        }
        let (dx, dy) = (target[0] - p[0], target[1] - p[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-9);
        let dir = [dx / len, dy / len];
        cv.line([p[0] + dir[0] * BALLOON_R, p[1] + dir[1] * BALLOON_R], target, 0.18, SOLID, 0.0, true);
        cv.arrow(target, dir);
        let fs = 3.0;
        let s = item.to_string();
        cv.text(p[0], p[1] - fs * CAP / 2.0, &s, fs, false, Align::C);
    }
    true
}

fn segs_cross(a: P, b: P, c: P, d: P) -> bool {
    let o = |p: P, q: P, r: P| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}
