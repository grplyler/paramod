//! Drawing items plus the collision bookkeeping that places dimension text and notes where
//! they touch no linework and no other text. All coordinates are sheet millimetres, y up.
use crate::font::{CAP, text_w};
use std::collections::HashMap;

pub type P = [f64; 2];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    L,
    C,
    R,
}

#[derive(Clone, Debug)]
pub enum Item {
    Line { a: P, b: P, w: f64, dash: &'static [f64], gray: f32 },
    /// Filled polygon, no stroke (arrow heads).
    Poly { pts: Vec<P>, fill: f32 },
    /// Text with the baseline at `y`.
    Text { x: f64, y: f64, s: String, size: f64, bold: bool, align: Align },
}

pub const SOLID: &[f64] = &[];
pub const HIDDEN: &[f64] = &[2.2, 1.0];
pub const CENTRE: &[f64] = &[7.0, 1.0, 1.2, 1.0];

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn centered(c: P, w: f64, h: f64) -> Rect {
        Rect { x0: c[0] - w / 2.0, y0: c[1] - h / 2.0, x1: c[0] + w / 2.0, y1: c[1] + h / 2.0 }
    }
    pub fn grow(self, d: f64) -> Rect {
        Rect { x0: self.x0 - d, y0: self.y0 - d, x1: self.x1 + d, y1: self.y1 + d }
    }
    pub fn overlaps(&self, o: &Rect) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }
    pub fn inside(&self, o: &Rect) -> bool {
        self.x0 >= o.x0 && self.x1 <= o.x1 && self.y0 >= o.y0 && self.y1 <= o.y1
    }
}

/// Parameter interval (t0, t1) of segment a-b inside the rect, if it enters it.
pub fn seg_rect_interval(a: P, b: P, r: &Rect) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for (p, d, min, max) in [(a[0], b[0] - a[0], r.x0, r.x1), (a[1], b[1] - a[1], r.y0, r.y1)] {
        if d.abs() < 1e-12 {
            if p <= min || p >= max {
                return None;
            }
        } else {
            let (t0, t1) = ((min - p) / d, (max - p) / d);
            lo = lo.max(t0.min(t1));
            hi = hi.min(t0.max(t1));
        }
    }
    (lo < hi - 1e-9).then_some((lo, hi))
}

pub fn seg_hits_rect(a: P, b: P, r: &Rect) -> bool {
    if a[0].max(b[0]) <= r.x0 || a[0].min(b[0]) >= r.x1 || a[1].max(b[1]) <= r.y0 || a[1].min(b[1]) >= r.y1 {
        return false;
    }
    seg_rect_interval(a, b, r).is_some()
}

struct Seg {
    a: P,
    b: P,
    owner: u32,
    alive: bool,
}

/// Bucket size of the segment index, sheet mm.
const CELL: f64 = 6.0;

fn cell_of(v: f64) -> i32 {
    (v / CELL).floor() as i32
}

struct TextBox {
    r: Rect,
    label: String,
}

#[derive(Clone, Debug)]
pub struct Cand {
    pub c: P,
    pub lead: Option<P>,
}

#[derive(Clone, Debug)]
pub enum LabelKind {
    /// Leader note; draw an arrow head at the lead point when `arrow`.
    Note { arrow: bool },
    /// Text on a dimension line a-b: the line is broken around the text.
    Dim { a: P, b: P },
}

struct Label {
    s: String,
    size: f64,
    bold: bool,
    owner: u32,
    cands: Vec<Cand>,
    kind: LabelKind,
}

pub struct Canvas {
    pub items: Vec<Item>,
    segs: Vec<Seg>,
    boxes: Vec<TextBox>,
    labels: Vec<Label>,
    /// Spatial index: bucket -> indices into `segs`.
    index: HashMap<(i32, i32), Vec<u32>>,
    pub problems: Vec<String>,
    /// Where deferred labels may go.
    pub area: Rect,
    next_id: u32,
}

pub const DIM_W: f64 = 0.18;

impl Canvas {
    pub fn new(area: Rect) -> Self {
        Canvas { items: vec![], segs: vec![], boxes: vec![], labels: vec![], index: HashMap::new(), problems: vec![], area, next_id: 0 }
    }

    pub fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    /// Line; `reg` adds it to the collision set.
    pub fn line(&mut self, a: P, b: P, w: f64, dash: &'static [f64], gray: f32, reg: bool) {
        self.items.push(Item::Line { a, b, w, dash, gray });
        if reg {
            self.add_seg(a, b, 0);
        }
    }

    fn add_seg(&mut self, a: P, b: P, owner: u32) {
        let id = self.segs.len() as u32;
        self.segs.push(Seg { a, b, owner, alive: true });
        // every bucket the segment passes through (sampled at half a bucket)
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let n = ((len / (CELL * 0.5)).ceil() as usize).clamp(1, 4096);
        let mut last = None;
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let c = (cell_of(a[0] + (b[0] - a[0]) * t), cell_of(a[1] + (b[1] - a[1]) * t));
            if last != Some(c) {
                self.index.entry(c).or_default().push(id);
                last = Some(c);
            }
        }
    }

    /// Live segments that may touch `r` (superset; callers still test exactly).
    fn near(&self, r: &Rect) -> Vec<&Seg> {
        let mut ids: Vec<u32> = vec![];
        for cx in cell_of(r.x0) - 1..=cell_of(r.x1) + 1 {
            for cy in cell_of(r.y0) - 1..=cell_of(r.y1) + 1 {
                if let Some(v) = self.index.get(&(cx, cy)) {
                    ids.extend_from_slice(v);
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter().map(|i| &self.segs[i as usize]).filter(|s| s.alive).collect()
    }

    pub fn reg_seg(&mut self, a: P, b: P, owner: u32) {
        self.add_seg(a, b, owner);
    }

    /// Unregistered text (title block).
    pub fn text_raw(&mut self, x: f64, y: f64, s: &str, size: f64, bold: bool, align: Align) {
        self.items.push(Item::Text { x, y, s: s.to_string(), size, bold, align });
    }

    /// Registered text: later labels avoid it. (x, y) is the baseline anchor.
    pub fn text(&mut self, x: f64, y: f64, s: &str, size: f64, bold: bool, align: Align) -> Rect {
        let w = text_w(s, size, bold);
        let x0 = match align {
            Align::L => x,
            Align::C => x - w / 2.0,
            Align::R => x - w,
        };
        let r = Rect { x0, y0: y, x1: x0 + w, y1: y + size * CAP };
        self.items.push(Item::Text { x, y, s: s.to_string(), size, bold, align });
        self.boxes.push(TextBox { r, label: s.to_string() });
        r
    }

    pub fn label(&mut self, s: &str, cands: Vec<Cand>, size: f64, bold: bool, owner: u32, kind: LabelKind) {
        self.labels.push(Label { s: s.to_string(), size, bold, owner, cands, kind });
    }

    fn free(&self, r: &Rect, owner: u32, pad: f64) -> bool {
        if !r.inside(&self.area) {
            return false;
        }
        let g = r.grow(pad);
        if self.boxes.iter().any(|b| b.r.overlaps(&g)) {
            return false;
        }
        !self.near(&g).iter().any(|s| (owner == 0 || s.owner != owner) && seg_hits_rect(s.a, s.b, &g))
    }

    fn clear_path(&self, a: P, b: P) -> bool {
        !self.boxes.iter().any(|bx| seg_hits_rect(a, b, &bx.r.grow(0.4)))
    }

    /// Place every deferred label: first candidate that touches nothing wins.
    pub fn finish(&mut self) {
        let labels = std::mem::take(&mut self.labels);
        for l in labels {
            let w = text_w(&l.s, l.size, l.bold);
            let h = l.size * CAP;
            let mut pick = None;
            for (i, c) in l.cands.iter().enumerate() {
                let r = Rect::centered(c.c, w, h);
                if self.free(&r, l.owner, 0.6) && c.lead.is_none_or(|ld| self.clear_path(ld, c.c)) {
                    pick = Some(i);
                    break;
                }
            }
            let Some(&ref c) = l.cands.get(pick.unwrap_or(0)) else { continue };
            if pick.is_none() {
                self.problems.push(format!("no clear position for '{}'", l.s));
            }
            let r = Rect::centered(c.c, w, h);
            // leader
            if let Some(ld) = c.lead {
                let (dx, dy) = (ld[0] - c.c[0], ld[1] - c.c[1]);
                let kx = if dx.abs() > 1e-9 { (w / 2.0 + 1.2) / dx.abs() } else { f64::MAX };
                let ky = if dy.abs() > 1e-9 { (h / 2.0 + 1.2) / dy.abs() } else { f64::MAX };
                let k = kx.min(ky);
                if k < 1.0 {
                    let a = [c.c[0] + dx * k, c.c[1] + dy * k];
                    self.line(a, ld, 0.18, SOLID, 0.0, true);
                    if let LabelKind::Note { arrow: true } = l.kind {
                        let len = (dx * dx + dy * dy).sqrt().max(1e-9);
                        // arrow tip at the lead point, pointing away from the text
                        self.arrow(ld, [dx / len, dy / len]);
                    }
                }
            }
            // dimension line, broken around the text
            if let LabelKind::Dim { a, b } = l.kind {
                for sg in self.segs.iter_mut().filter(|s| s.owner == l.owner) {
                    sg.alive = false;
                }
                let pieces = match seg_rect_interval(a, b, &r.grow(1.0)) {
                    Some((t0, t1)) => {
                        let p = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                        let mut v = vec![];
                        if t0 > 1e-6 {
                            v.push((a, p(t0)));
                        }
                        if t1 < 1.0 - 1e-6 {
                            v.push((p(t1), b));
                        }
                        v
                    }
                    None => vec![(a, b)],
                };
                for (p, q) in pieces {
                    self.items.push(Item::Line { a: p, b: q, w: DIM_W, dash: SOLID, gray: 0.0 });
                    self.add_seg(p, q, l.owner);
                }
            }
            let x = c.c[0] - w / 2.0;
            let y = c.c[1] - h / 2.0;
            self.items.push(Item::Text { x, y, s: l.s.clone(), size: l.size, bold: l.bold, align: Align::L });
            self.boxes.push(TextBox { r, label: l.s });
        }
    }

    /// True when text in `r` (with `pad` around it) would touch no linework and no registered text.
    pub fn spot_free(&self, r: &Rect, pad: f64) -> bool {
        self.free(r, 0, pad)
    }

    /// True when the straight path a-b crosses no registered text.
    pub fn path_clear(&self, a: P, b: P) -> bool {
        self.clear_path(a, b)
    }

    /// Reserve a rectangle (the notes box): labels keep out of it and linework through it is linted.
    pub fn block(&mut self, r: Rect, label: &str) {
        self.boxes.push(TextBox { r, label: label.to_string() });
    }

    /// Filled arrow head, tip at `tip`, pointing along unit `dir`.
    pub fn arrow(&mut self, tip: P, dir: P) {
        let (len, half) = (2.8, 0.5);
        let back = [tip[0] - dir[0] * len, tip[1] - dir[1] * len];
        let n = [-dir[1], dir[0]];
        self.items.push(Item::Poly {
            pts: vec![tip, [back[0] + n[0] * half, back[1] + n[1] * half], [back[0] - n[0] * half, back[1] - n[1] * half]],
            fill: 0.0,
        });
    }

    /// 45 degree architectural tick across the dimension line at `p`.
    pub fn tick(&mut self, p: P) {
        let d = 1.7;
        self.items.push(Item::Line { a: [p[0] - d, p[1] - d], b: [p[0] + d, p[1] + d], w: 0.5, dash: SOLID, gray: 0.0 });
    }

    /// Problems found by a final pass over the placed text.
    pub fn lint(&self) -> Vec<String> {
        let mut out = self.problems.clone();
        for (i, b) in self.boxes.iter().enumerate() {
            let g = b.r.grow(-0.25);
            if self.near(&g).iter().any(|s| seg_hits_rect(s.a, s.b, &g)) {
                out.push(format!("line through text: '{}'", b.label));
            }
            for o in &self.boxes[i + 1..] {
                if g.overlaps(&o.r.grow(-0.25)) {
                    out.push(format!("text overlap: '{}' / '{}'", b.label, o.label));
                }
            }
        }
        out
    }
}
