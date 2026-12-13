//! Drawing sheets: view layout, collision-aware dimensions, title block, SVG and PDF output.
//! CONTRACT (T0): signatures fixed, bodies owned by the sheet thread.
use pm_core::{DimMode, DraftStyle, DrawingSpec, SectionAxis, Unit, ViewGeom, ViewKind};
use std::collections::{BTreeMap, HashSet};

mod bom;
mod canvas;
mod dim;
pub mod manual;
mod fmt;
mod font;
mod out;

use canvas::{Align, CENTRE, Canvas, HIDDEN, P, Rect, SOLID};
use dim::{DimCtx, circle_note, dim_h, dim_v};
use font::text_w;

/// What the title block shows besides the spec.
#[derive(Clone, Debug, Default)]
pub struct SheetMeta {
    pub project: String,
    pub date: String,
    pub unit: Unit,
    pub sheet_no: usize,
    pub sheet_count: usize,
    /// The drawn geometry is a mesh (SDF backend): snap mesh noise in dimension text. When false
    /// (exact B-rep) every dimension prints its true value.
    pub approx: bool,
    /// Parts list for assembly drawings (CONTRACT T20: the engine fills it, the sheet draws it as
    /// a table above the title block when it has more than one row). Empty = no table.
    pub bom: Vec<BomRow>,
}

/// One parts-list line: identical instances are grouped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BomRow {
    pub item: usize,
    pub name: String,
    pub qty: usize,
    /// e.g. "metal", and the overall size "80 x 50 x 6".
    pub material: String,
    pub size: String,
}

/// A laid-out, annotated sheet (opaque; render it with `to_svg` / `to_pdf`).
pub struct Sheet {
    pub drawing: manual::Drawing,
    pub width_mm: f64,
    pub height_mm: f64,
    /// Paper millimetres per layout unit. The sheet is laid out on a canvas of
    /// `width_mm / type_scale` x `height_mm / type_scale` units with every size (text, arrows,
    /// line weights, dashes, title block) fixed in those units, then scaled by this one factor:
    /// dimension text is 2.5 mm on Letter and proportionally larger on bigger sheets.
    pub type_scale: f64,
    /// Labels that could not be placed without touching linework or other text.
    pub lint: Vec<String>,
    pub(crate) items: Vec<canvas::Item>,
    pub(crate) title: String,
}

/// Short side of the reference sheet (Letter), mm.
const REF_SHORT_MM: f64 = 215.9;
/// Dimension text height on the reference sheet, mm (comfortable when printed at 100%).
const REF_TEXT_MM: f64 = 2.5;

/// Paper mm per layout unit for a sheet: one factor from the short side, so every size scales
/// together. Layout constants are written in layout units where dimension text is `dim::TEXT`.
pub fn type_scale_for(sheet_mm: (f64, f64)) -> f64 {
    sheet_mm.0.min(sheet_mm.1) / REF_SHORT_MM * REF_TEXT_MM / dim::TEXT
}

const MARGIN: f64 = 8.0;
const TITLE_H: f64 = 24.0;
/// Notes column width as a share of the sheet width, with its floor.
const NOTES_FRAC: f64 = 0.15;
const NOTES_MIN: f64 = 48.0;
const LV1: f64 = 9.0;
const LV2: f64 = 18.0;
const W_VISIBLE: f64 = 0.5;
const W_HIDDEN: f64 = 0.25;
const MAX_CHAIN: usize = 12;

struct VP<'a> {
    g: &'a ViewGeom,
    slot: (i32, i32),
    /// Paper mm per model unit.
    sf: f64,
    ratio: f64,
    w: f64,
    h: f64,
    dims: bool,
    ml: f64,
    mr: f64,
    mt: f64,
    mb: f64,
    cap_off: f64,
}

fn base_slot(k: &ViewKind) -> Option<(i32, i32)> {
    match k {
        ViewKind::Front => Some((0, 0)),
        ViewKind::Top => Some((0, -1)),
        ViewKind::Bottom => Some((0, 1)),
        ViewKind::Right => Some((1, 0)),
        ViewKind::Left => Some((-1, 0)),
        ViewKind::Back => Some((2, 0)),
        _ => None,
    }
}

/// Slots for views that have a standard position; later duplicates and other kinds get `None`.
fn fixed_slots(views: &[&ViewGeom]) -> Vec<Option<(i32, i32)>> {
    let mut slots: Vec<Option<(i32, i32)>> = vec![None; views.len()];
    let mut taken: HashSet<(i32, i32)> = HashSet::new();
    for (i, v) in views.iter().enumerate() {
        if let Some(s) = base_slot(&v.spec.kind)
            && taken.insert(s)
        {
            slots[i] = Some(s);
        }
    }
    slots
}

/// Reading-order fallback for views without a standard slot (used when nothing fits).
fn assign_slots(views: &[&ViewGeom]) -> Vec<(i32, i32)> {
    let mut slots = fixed_slots(views);
    let mut taken: HashSet<(i32, i32)> = slots.iter().flatten().copied().collect();
    let mut rows: Vec<i32> = slots.iter().flatten().map(|s| s.1).collect();
    rows.sort();
    rows.dedup();
    if rows.is_empty() {
        rows.push(0);
    }
    let mut order: Vec<(i32, i32)> = vec![];
    let mut all_rows = rows.clone();
    for r in [1, -1, 2, -2] {
        if !all_rows.contains(&r) {
            all_rows.push(r);
        }
    }
    for r in all_rows {
        for c in (1..=6).chain((-3..=-1).rev()).chain(std::iter::once(0)) {
            order.push((c, r));
        }
    }
    for s in slots.iter_mut() {
        if s.is_none() {
            let pick = *order.iter().find(|p| !taken.contains(p)).unwrap_or(&(9, 9));
            taken.insert(pick);
            *s = Some(pick);
        }
    }
    slots.into_iter().map(|s| s.unwrap()).collect()
}

/// How much of the drawing area the grid of views takes: <= 1 fits.
fn fill(vps: &[VP], aw: f64, ah: f64) -> f64 {
    let (gw, gh) = grid_size(vps);
    (gw / aw).max(gh / ah)
}

/// Where the grid's columns and rows start. Spare room is spread between the views (each column
/// and row gets an equal share, capped) and the rest is left as even margins.
struct Placement {
    col_x: BTreeMap<i32, f64>,
    row_y: BTreeMap<i32, f64>,
}

const MAX_SPREAD_X: f64 = 60.0;
const MAX_SPREAD_Y: f64 = 45.0;

fn place(vps: &[VP], area: &Rect) -> Placement {
    let (cols, rows) = grid_dims(vps);
    let (gw, gh) = grid_size(vps);
    let (aw, ah) = (area.x1 - area.x0, area.y1 - area.y0);
    let px = (((aw - gw) / cols.len().max(1) as f64).min(MAX_SPREAD_X)).max(0.0);
    let py = (((ah - gh) / rows.len().max(1) as f64).min(MAX_SPREAD_Y)).max(0.0);
    let mut col_x = BTreeMap::new();
    let mut x = area.x0 + ((aw - gw - px * cols.len() as f64) / 2.0).max(0.0);
    for (k, c) in &cols {
        x += px / 2.0;
        col_x.insert(*k, x);
        x += c.0 + c.1 + c.2 + px / 2.0;
    }
    let mut row_y = BTreeMap::new();
    let mut y = area.y1 - ((ah - gh - py * rows.len() as f64) / 2.0).max(0.0);
    for (k, r) in &rows {
        y -= py / 2.0;
        row_y.insert(*k, y);
        y -= r.0 + r.1 + r.2 + py / 2.0;
    }
    Placement { col_x, row_y }
}

/// Centre of a view's body on the sheet.
fn centre_of(vps: &[VP], pl: &Placement, v: &VP) -> (f64, f64) {
    let (cols, rows) = grid_dims(vps);
    let (ml_c, vw_c, _) = cols[&v.slot.0];
    let (mt_r, vh_r, _) = rows[&v.slot.1];
    (pl.col_x[&v.slot.0] + ml_c + vw_c / 2.0, pl.row_y[&v.slot.1] - mt_r - vh_r / 2.0)
}

/// True when a view (with its dimension margins) would run into the notes box.
fn notes_hit(vps: &[VP], area: &Rect, notes: &[Rect]) -> bool {
    if notes.is_empty() {
        return false;
    }
    let pl = place(vps, area);
    vps.iter().any(|v| {
        let (cx, cy) = centre_of(vps, &pl, v);
        let r = Rect { x0: cx - v.w / 2.0 - v.ml, y0: cy - v.h / 2.0 - v.mb, x1: cx + v.w / 2.0 + v.mr, y1: cy + v.h / 2.0 + v.mt };
        notes.iter().any(|n| r.overlaps(&n.grow(2.0)))
    })
}

/// Put the views without a standard slot where the whole block is smallest; `None` when even the
/// best arrangement does not fit at these scales.
fn pack(vs: &[&ViewGeom], ratios: &[f64], pads: &[(f64, f64)], umm: f64, area: &Rect, notes: &[Rect]) -> Option<Vec<(i32, i32)>> {
    let (aw, ah) = (area.x1 - area.x0, area.y1 - area.y0);
    let fixed = fixed_slots(vs);
    let mut placed: Vec<Option<(i32, i32)>> = fixed.clone();
    let mut taken: HashSet<(i32, i32)> = fixed.iter().flatten().copied().collect();
    let vp_at = |i: usize, s: (i32, i32)| make_vp(vs[i], s, ratios[i], umm, pads[i]);
    for i in 0..vs.len() {
        if placed[i].is_some() {
            continue;
        }
        let mut best: Option<(f64, (i32, i32))> = None;
        for r in -2..=3 {
            for c in -3..=4 {
                if taken.contains(&(c, r)) {
                    continue;
                }
                let mut vps: Vec<VP> = (0..vs.len()).filter_map(|k| placed[k].map(|s| vp_at(k, s))).collect();
                vps.push(vp_at(i, (c, r)));
                // a mild pull towards reading order: right of / below the standard views
                let mut cost = fill(&vps, aw, ah) + 0.004 * ((c < 0) as i32 as f64 * 4.0 + c.abs() as f64 + r.abs() as f64);
                if notes_hit(&vps, area, notes) {
                    cost += 2.0;
                }
                // a pictorial view reads best top-right, a section beside or below its parent
                if vs[i].spec.kind == ViewKind::Iso {
                    cost += 0.01 * (r - -1).abs() as f64;
                }
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, (c, r)));
                }
            }
        }
        let (_, s) = best?;
        taken.insert(s);
        placed[i] = Some(s);
    }
    let slots: Vec<(i32, i32)> = placed.into_iter().map(|s| s.unwrap()).collect();
    let vps: Vec<VP> = (0..vs.len()).map(|k| vp_at(k, slots[k])).collect();
    (fill(&vps, aw, ah) <= 1.0 && !notes_hit(&vps, area, notes)).then_some(slots)
}

const MARKER_PAD: f64 = 12.0;

/// A cutting-plane line on the view the section is taken from.
struct Marker {
    parent: usize,
    /// The cut line is vertical on the sheet (else horizontal).
    vertical: bool,
    /// Where it sits, in the parent's model-unit u or v coordinate.
    coord: f64,
    /// Sheet direction (+1/-1) of the arrows: the way the section looks.
    dir: f64,
    label: String,
}

fn cut_markers(vs: &[&ViewGeom]) -> Vec<Marker> {
    let mut out = vec![];
    for g in vs {
        let ViewKind::Section { label, axis, offset } = &g.spec.kind else { continue };
        let n = match axis {
            SectionAxis::X => glam::DVec3::X,
            SectionAxis::Y => glam::DVec3::Y,
            SectionAxis::Z => glam::DVec3::Z,
        };
        let order = [ViewKind::Top, ViewKind::Front, ViewKind::Right, ViewKind::Left, ViewKind::Bottom, ViewKind::Back];
        let found = order.iter().find_map(|k| {
            let (i, p) = vs.iter().enumerate().find(|(_, p)| &p.spec.kind == k)?;
            let (un, vn) = (p.u.dot(n), p.v.dot(n));
            let (vertical, s) = if un.abs() > 0.99 {
                (true, un.signum())
            } else if vn.abs() > 0.99 {
                (false, vn.signum())
            } else {
                return None;
            };
            Some((i, p, vertical, s))
        });
        let Some((parent, p, vertical, s)) = found else { continue };
        if !offset.is_finite() {
            continue;
        }
        out.push(Marker { parent, vertical, coord: s * (offset - p.origin.dot(n)), dir: -s, label: label.to_uppercase() });
    }
    out
}

fn draw_marker(cv: &mut Canvas, m: &Marker, (xl, xr, yb, yt): (f64, f64, f64, f64), (cx, cy): (f64, f64), mid: glam::DVec2, sf: f64) {
    const BAR: f64 = 5.5;
    const ARROW: f64 = 6.0;
    const LW: f64 = 0.7;
    let letter = 4.0;
    let tw = text_w(&m.label, letter, true);
    if m.vertical {
        let x = cx + (m.coord - mid.x) * sf;
        cv.line([x, yb - BAR], [x, yt + BAR], 0.18, CENTRE, 0.0, true);
        for (y0, y1) in [(yb - BAR, yb + 1.5), (yt - 1.5, yt + BAR)] {
            cv.line([x, y0], [x, y1], LW, SOLID, 0.0, true);
        }
        for y in [yb - BAR, yt + BAR] {
            let tip = x + m.dir * ARROW;
            cv.line([x, y], [tip, y], 0.35, SOLID, 0.0, true);
            cv.arrow([tip, y], [m.dir, 0.0]);
            let lx = tip + m.dir * (1.5 + tw / 2.0);
            cv.text(lx, y - letter * font::CAP / 2.0, &m.label, letter, true, Align::C);
        }
    } else {
        let y = cy + (m.coord - mid.y) * sf;
        cv.line([xl - BAR, y], [xr + BAR, y], 0.18, CENTRE, 0.0, true);
        for (x0, x1) in [(xl - BAR, xl + 1.5), (xr - 1.5, xr + BAR)] {
            cv.line([x0, y], [x1, y], LW, SOLID, 0.0, true);
        }
        for x in [xl - BAR, xr + BAR] {
            let tip = y + m.dir * ARROW;
            cv.line([x, y], [x, tip], 0.35, SOLID, 0.0, true);
            cv.arrow([x, tip], [0.0, m.dir]);
            let ly = if m.dir > 0.0 { tip + 1.5 } else { tip - 1.5 - letter * font::CAP };
            cv.text(x, ly, &m.label, letter, true, Align::C);
        }
    }
}

fn caption(v: &ViewGeom, style: DraftStyle) -> String {
    if let Some(l) = &v.spec.label {
        return l.to_uppercase();
    }
    let arch = style == DraftStyle::Architectural;
    match &v.spec.kind {
        ViewKind::Front => if arch { "FRONT ELEVATION" } else { "FRONT VIEW" }.into(),
        ViewKind::Back => if arch { "REAR ELEVATION" } else { "BACK VIEW" }.into(),
        ViewKind::Left => if arch { "LEFT ELEVATION" } else { "LEFT VIEW" }.into(),
        ViewKind::Right => if arch { "RIGHT ELEVATION" } else { "RIGHT VIEW" }.into(),
        ViewKind::Top => if arch { "PLAN" } else { "TOP VIEW" }.into(),
        ViewKind::Bottom => if arch { "PLAN FROM BELOW" } else { "BOTTOM VIEW" }.into(),
        ViewKind::Iso => "ISOMETRIC VIEW".into(),
        ViewKind::Section { label, .. } => {
            let l = label.to_uppercase();
            if l.contains('-') { format!("SECTION {l}") } else { format!("SECTION {l}-{l}") }
        }
    }
}

fn valid(g: &ViewGeom) -> bool {
    g.min.is_finite() && g.max.is_finite() && g.max.x >= g.min.x && g.max.y >= g.min.y
}

/// Grid size for the views at the sheet ratio `r`.
fn grid_size(vps: &[VP]) -> (f64, f64) {
    let (cols, rows) = grid_dims(vps);
    (cols.values().map(|c| c.0 + c.1 + c.2).sum(), rows.values().map(|r| r.0 + r.1 + r.2).sum())
}

/// Per column (ml, view w, mr) and per row (mt, view h, mb), maxima over the cells.
type Axis = BTreeMap<i32, (f64, f64, f64)>;
fn grid_dims(vps: &[VP]) -> (Axis, Axis) {
    let mut cols: Axis = BTreeMap::new();
    let mut rows: Axis = BTreeMap::new();
    for v in vps {
        let c = cols.entry(v.slot.0).or_insert((0.0, 0.0, 0.0));
        *c = (c.0.max(v.ml), c.1.max(v.w), c.2.max(v.mr));
        let r = rows.entry(v.slot.1).or_insert((0.0, 0.0, 0.0));
        *r = (r.0.max(v.mt), r.1.max(v.h), r.2.max(v.mb));
    }
    (cols, rows)
}

fn make_vp<'a>(g: &'a ViewGeom, slot: (i32, i32), ratio: f64, unit_mm: f64, pad: (f64, f64)) -> VP<'a> {
    let r = g.spec.scale.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(ratio);
    let sf = r * unit_mm;
    let (w, h) = ((g.max.x - g.min.x) * sf, (g.max.y - g.min.y) * sf);
    let dims = g.spec.dims == DimMode::Auto && g.spec.kind != ViewKind::Iso && w > 0.0 && h > 0.0;
    let cap_off = if dims { 24.0 } else { 2.0 };
    VP {
        g,
        slot,
        sf,
        ratio: r,
        w,
        h,
        dims,
        ml: if dims { 27.0 } else { 3.0 },
        mr: 4.0 + pad.1,
        mt: 4.0 + pad.0,
        mb: cap_off + 4.0 + 4.2 + 2.0,
        cap_off,
    }
}

/// One dimensioned coordinate: (value, where its extension line starts, priority). Priority 2 is
/// the view's extent or a full circle's centre, 1 a plain edge.
type Pt = (f64, f64, u8);

/// Cluster points closer than `tol`; the strongest keeps its value, the min edge is kept.
fn cluster(mut pts: Vec<Pt>, tol: f64) -> Vec<Pt> {
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Pt> = vec![];
    for (v, e, k) in pts {
        match out.last_mut() {
            Some(l) if v - l.0 < tol => {
                l.1 = l.1.min(e);
                if k > l.2 {
                    l.0 = v;
                    l.2 = k;
                }
            }
            _ => out.push((v, e, k)),
        }
    }
    out
}

fn pin_ends(mut c: Vec<Pt>, lo: f64, hi: f64, tol: f64) -> Vec<Pt> {
    if let Some(f) = c.first_mut()
        && (f.0 - lo).abs() < tol
    {
        f.0 = lo;
        f.2 = 2;
    }
    if let Some(l) = c.last_mut()
        && (hi - l.0).abs() < tol
    {
        l.0 = hi;
        l.2 = 2;
    }
    c
}

/// Too many coordinates to read as a chain (a gear's teeth): keep only the strong ones.
fn trim_chain(c: Vec<Pt>) -> Vec<Pt> {
    if c.len() <= MAX_CHAIN {
        return c;
    }
    let strong: Vec<Pt> = c.iter().copied().filter(|p| p.2 >= 2).collect();
    if strong.len() >= 2 && strong.len() <= MAX_CHAIN { strong } else { vec![c[0], c[c.len() - 1]] }
}

/// How a circle shows on the view: `(full, direction of its visible part)`, or `None` when no
/// part of its rim is drawn (e.g. a hole hidden behind a roof).
fn rim(c: glam::DVec2, r: f64, g: &ViewGeom) -> Option<(bool, f64)> {
    let mut hit = [false; 8];
    let mut sum = glam::DVec2::ZERO;
    for s in &g.visible {
        for p in s {
            let d = *p - c;
            if (d.length() - r).abs() < 0.02 * r {
                let a = d.y.atan2(d.x);
                hit[(((a + std::f64::consts::PI) / std::f64::consts::TAU * 8.0) as usize).min(7)] = true;
                sum += d / d.length().max(1e-12);
            }
        }
    }
    let n = hit.iter().filter(|b| **b).count();
    (n > 0).then(|| (n >= 7, sum.y.atan2(sum.x)))
}

/// Remove interior points until every remaining segment is at least `need(a, b)` paper mm long,
/// weakest points first. The first and last points (the overall extent) always stay, so the chain
/// still adds up.
fn thin(mut c: Vec<Pt>, sf: f64, need: impl Fn(f64, f64) -> f64) -> Vec<Pt> {
    while c.len() > 2 {
        // (priority of the point to drop, deficit, index)
        let mut worst: Option<(u8, f64, usize)> = None;
        for i in 0..c.len() - 1 {
            let deficit = need(c[i].0, c[i + 1].0) - (c[i + 1].0 - c[i].0) * sf;
            if deficit <= 0.0 {
                continue;
            }
            // drop the interior end that is weaker; ties merge this segment into the smaller neighbour
            let gap = |k: usize| (c[k + 1].0 - c[k].0).abs();
            let drop = if i == 0 {
                1
            } else if i + 1 == c.len() - 1 {
                i
            } else if c[i].2 != c[i + 1].2 {
                if c[i].2 < c[i + 1].2 { i } else { i + 1 }
            } else if gap(i - 1) <= gap(i + 1) {
                i
            } else {
                i + 1
            };
            let key = (c[drop].2, deficit, drop);
            if worst.is_none_or(|w| key.0 < w.0 || (key.0 == w.0 && key.1 > w.1)) {
                worst = Some(key);
            }
        }
        match worst {
            Some((_, _, k)) => {
                c.remove(k);
            }
            None => break,
        }
    }
    c
}

fn hatch(loops: &[Vec<P>], spacing: f64) -> Vec<(P, P)> {
    let n = [-std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2];
    let d = [std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2];
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for l in loops {
        for p in l {
            let c = p[0] * n[0] + p[1] * n[1];
            lo = lo.min(c);
            hi = hi.max(c);
        }
    }
    let mut out = vec![];
    if !(hi > lo) {
        return out;
    }
    let mut c = lo + spacing * 0.5;
    while c < hi {
        let mut ts = vec![];
        for l in loops {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                let (ca, cb) = (a[0] * n[0] + a[1] * n[1], b[0] * n[0] + b[1] * n[1]);
                if (ca <= c) != (cb <= c) {
                    let k = (c - ca) / (cb - ca);
                    let p = [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
                    ts.push(p[0] * d[0] + p[1] * d[1]);
                }
            }
        }
        ts.sort_by(|a, b| a.total_cmp(b));
        for pair in ts.chunks_exact(2) {
            let p = |t: f64| [n[0] * c + d[0] * t, n[1] * c + d[1] * t];
            out.push((p(pair[0]), p(pair[1])));
        }
        c += spacing;
    }
    out
}

/// True when segments p-q and a-b cross at interior points (touching ends and collinear overlaps do not count).
fn properly_crosses(p: P, q: P, a: P, b: P) -> bool {
    let cross = |o: P, u: P, w: P| (u[0] - o[0]) * (w[1] - o[1]) - (u[1] - o[1]) * (w[0] - o[0]);
    let eps = 1e-6;
    let (d1, d2, d3, d4) = (cross(p, q, a), cross(p, q, b), cross(a, b, p), cross(a, b, q));
    ((d1 > eps && d2 < -eps) || (d1 < -eps && d2 > eps)) && ((d3 > eps && d4 < -eps) || (d3 < -eps && d4 > eps))
}

fn wrap(s: &str, width: f64, size: f64) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let test = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if !cur.is_empty() && text_w(&test, size, false) > width {
            out.push(std::mem::replace(&mut cur, word.to_string()));
        } else {
            cur = test;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn layout(spec: &DrawingSpec, views: &[ViewGeom], meta: &SheetMeta) -> Sheet {
    layout_edited(spec, views, meta, &manual::Edits::default())
}

pub fn layout_edited(spec: &DrawingSpec, views: &[ViewGeom], meta: &SheetMeta, edits: &manual::Edits) -> Sheet {
    let (pw, ph) = spec.sheet.mm();
    let k = type_scale_for((pw, ph));
    let (w, h) = (pw / k, ph / k);
    let arch = spec.style == DraftStyle::Architectural;
    let imperial = matches!(meta.unit, Unit::In | Unit::Ft);
    let arch_imp = arch && imperial;
    let umm = meta.unit.to_mm() / k;
    let has_notes = !spec.notes.is_empty();

    let right = w - MARGIN - 4.0;
    let notes_w = (w * NOTES_FRAC).max(NOTES_MIN);
    let nscale = 1.0;
    let area = Rect { x0: MARGIN + 4.0, y0: MARGIN + TITLE_H + 4.0, x1: right, y1: h - MARGIN - 4.0 };
    // the notes box sits above the title block, bottom right; views may use the rest of the sheet
    let (nfs, npitch) = (2.8 * nscale, 4.0 * nscale);
    let note_lines: Vec<Vec<String>> = spec.notes.iter().map(|n| wrap(n, notes_w - 10.0 * nscale, nfs)).collect();
    let notes_h = 8.0 * nscale + 5.0 * nscale + note_lines.iter().map(|l| l.len() as f64 * npitch + 1.5 * nscale).sum::<f64>() - 2.0;
    // the parts list (assembly drawings) sits right above the title block, the notes above it
    let table = bom::plan(&meta.bom, nscale, (w * 0.5).max(150.0).min(right - area.x0), (area.y1 - area.y0) * 0.5);
    let bom_rect = table.as_ref().map(|t| t.rect(right, area.y0));
    let notes_y0 = bom_rect.map_or(area.y0, |r| r.y1 + 3.0);
    let notes_rect = has_notes.then(|| Rect { x0: right - notes_w, y0: notes_y0, x1: right, y1: notes_y0 + notes_h });
    let keepouts: Vec<Rect> = bom_rect.into_iter().chain(notes_rect).collect();
    let (aw, ah) = (area.x1 - area.x0, area.y1 - area.y0);
    let mut cv = Canvas::new(area);
    if let Some(r) = bom_rect {
        cv.block(r, "parts list");
    }
    if let Some(r) = notes_rect {
        cv.block(r, "notes");
    }
    let mut lint: Vec<String> = vec![];
    if let Some(t) = &table {
        if t.truncated {
            lint.push("parts list does not fit the sheet and was cut short".into());
        }
    } else if meta.bom.len() >= 2 {
        lint.push("parts list does not fit the sheet and was left out".into());
    }

    // ---- choose views, slots and the sheet scale
    let vs: Vec<&ViewGeom> = views.iter().filter(|g| valid(g)).collect();
    for (i, g) in views.iter().enumerate() {
        if !valid(g) {
            lint.push(format!("view {i} has no valid extents and was skipped"));
        }
    }
    let umm_scales: Vec<f64> = match spec.scale.filter(|s| s.is_finite() && *s > 0.0) {
        Some(s) => vec![s],
        None => fmt::standard_scales(arch_imp),
    };
    let ratios_for = |r: f64, r_iso: f64| -> Vec<f64> {
        vs.iter().map(|g| if g.spec.kind == ViewKind::Iso { r_iso } else { r }).collect()
    };
    let markers = cut_markers(&vs);
    let mut pads = vec![(0.0, 0.0); vs.len()];
    for m in &markers {
        if m.vertical {
            pads[m.parent].0 = MARKER_PAD;
        } else {
            pads[m.parent].1 = MARKER_PAD;
        }
    }
    let has_iso = vs.iter().any(|g| g.spec.kind == ViewKind::Iso && g.spec.scale.is_none());
    // largest standard scale that fits; a pictorial view may drop to a smaller standard scale
    let mut chosen: Option<(f64, Vec<f64>, Vec<(i32, i32)>)> = None;
    'search: for (si, &r) in umm_scales.iter().enumerate() {
        let iso_opts: Vec<f64> = if has_iso && spec.scale.is_none() { umm_scales[si..].to_vec() } else { vec![r] };
        for ri in iso_opts {
            let ratios = ratios_for(r, ri);
            if let Some(slots) = pack(&vs, &ratios, &pads, umm, &area, &keepouts) {
                chosen = Some((r, ratios, slots));
                break 'search;
            }
        }
    }
    let (ratio, ratios, slots) = chosen.unwrap_or_else(|| {
        let r = *umm_scales.last().unwrap_or(&1.0);
        lint.push(format!("views do not fit the sheet at scale {}", fmt::scale_text(r, arch_imp)));
        (r, ratios_for(r, r), assign_slots(&vs))
    });
    let mut vps: Vec<VP> = (0..vs.len()).map(|k| make_vp(vs[k], slots[k], ratios[k], umm, pads[k])).collect();

    // ---- place the grid: spare room goes between the views, the rest is even margins
    let pl = place(&vps, &area);
    // Override after packing so editing one view never reflows the others.
    let mut drawing = manual::Drawing { size: glam::dvec2(w,h), views: vec![] };
    for (i,g) in views.iter().enumerate().filter(|(_,g)| valid(g)) {
        let j = drawing.views.len();
        let (x,y) = centre_of(&vps, &pl, &vps[j]);
        drawing.views.push(manual::View::new(i,g,glam::dvec2(x,y),vps[j].ratio,umm,edits));
    }
    for (v,view) in vps.iter_mut().zip(&drawing.views) {
        v.ratio = view.ratio;
        v.sf = view.factor;
        v.w = view.size.x;
        v.h = view.size.y;
        if view.hide_auto { v.dims = false; v.cap_off = 2.; }
    }
    let _ = (aw, ah);

    let ctx = DimCtx { arch };
    let mut hatch_items: Vec<(P, P)> = vec![];
    for (v,view) in vps.iter().zip(&drawing.views) {
        let (cx,cy) = view.center.into();
        let g = v.g;
        let mid = (g.min + g.max) / 2.0;
        let map = |p: glam::DVec2| -> P { [cx + (p.x - mid.x) * v.sf, cy + (p.y - mid.y) * v.sf] };
        let (xl, xr, yb, yt) = (cx - v.w / 2.0, cx + v.w / 2.0, cy - v.h / 2.0, cy + v.h / 2.0);

        // hatch + cut outlines
        let loops: Vec<Vec<P>> = g.cut_loops.iter().map(|l| l.iter().map(|p| map(*p)).collect()).collect();
        for (a, b) in hatch(&loops, 2.2) {
            hatch_items.push((a, b));
        }
        for l in &loops {
            for i in 0..l.len() {
                cv.line(l[i], l[(i + 1) % l.len()], W_VISIBLE, SOLID, 0.0, true);
            }
        }
        // linework
        if g.spec.hidden_lines {
            for s in &g.hidden {
                let (a, b) = (map(s[0]), map(s[1]));
                if (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 1e-6 {
                    cv.line(a, b, W_HIDDEN, HIDDEN, 0.2, true);
                }
            }
        }
        for s in &g.visible {
            let (a, b) = (map(s[0]), map(s[1]));
            if (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 1e-6 {
                cv.line(a, b, W_VISIBLE, SOLID, 0.0, true);
            }
        }
        // circles with a visible rim: full ones get centre marks, arcs (rounded corners) a radius note
        let mut circles: Vec<(glam::DVec2, f64, bool, f64)> = vec![];
        for (c, r) in &g.circles {
            if *r * v.sf < 0.4 || !r.is_finite() {
                continue;
            }
            let Some((full, mid_ang)) = rim(*c, *r, g) else { continue };
            circles.push((*c, *r, full, mid_ang));
            if full {
                let (p, rr) = (map(*c), r * v.sf);
                let ext = rr + 2.5;
                cv.line([p[0] - ext, p[1]], [p[0] + ext, p[1]], 0.18, CENTRE, 0.0, true);
                cv.line([p[0], p[1] - ext], [p[0], p[1] + ext], 0.18, CENTRE, 0.0, true);
            }
        }

        // dimensions
        if v.dims {
            let tol = 0.8 / v.sf;
            let on_ring = |p: glam::DVec2, c: &glam::DVec2, r: &f64| ((p - *c).length() - r).abs() < 0.02 * r + 1e-9;
            let on_circle = |p: glam::DVec2| circles.iter().any(|(c, r, ..)| on_ring(p, c, r));
            let on_same = |a: glam::DVec2, b: glam::DVec2| circles.iter().any(|(c, r, ..)| on_ring(a, c, r) && on_ring(b, c, r));
            // dimensioned coordinates are features: straight edges (a vertical edge gives an x, a
            // horizontal one a y), long slanted edges' ends, and the centres of full circles. Facets
            // of arcs and circles are not features.
            let (mut hx, mut vy): (Vec<Pt>, Vec<Pt>) = (vec![], vec![]);
            // a view with circles face-on is dimensioned by their centres, not by every edge
            let has_holes = circles.iter().any(|c| c.2);
            let axis_eps = 0.05 / v.sf;
            for s in &g.visible {
                let (a, b) = (s[0], s[1]);
                let (pa, pb) = (map(a), map(b));
                let plen = ((pb[0] - pa[0]).powi(2) + (pb[1] - pa[1]).powi(2)).sqrt();
                if plen < 1.0 || on_same(a, b) || has_holes {
                    continue;
                }
                if (b.x - a.x).abs() < axis_eps {
                    hx.push((a.x, pa[1].min(pb[1]), 1));
                } else if (b.y - a.y).abs() < axis_eps {
                    vy.push((a.y, pa[0].min(pb[0]), 1));
                } else if plen >= 6.0 {
                    for (p, q) in [(a, pa), (b, pb)] {
                        if !on_circle(p) {
                            hx.push((p.x, q[1], 1));
                            vy.push((p.y, q[0], 1));
                        }
                    }
                }
            }
            for (c, r, full, _) in &circles {
                if *full {
                    let q = map(*c);
                    hx.push((c.x, q[1] - r * v.sf, 2));
                    vy.push((c.y, q[0] - r * v.sf, 2));
                }
            }
            hx.extend([(g.min.x, yb, 2), (g.max.x, yb, 2)]);
            vy.extend([(g.min.y, xl, 2), (g.max.y, xl, 2)]);
            // the end clusters are the view's true extremes, not the first vertex that fell in them
            let hx = pin_ends(cluster(hx, tol), g.min.x, g.max.x, tol);
            let vy = pin_ends(cluster(vy, tol), g.min.y, g.max.y, tol);
            let tx = |a: f64, b: f64| fmt::length(b - a, meta.unit, spec.style, meta.approx);
            // drop sub-dimensions whose text cannot sit between their extension lines
            let hx = thin(trim_chain(hx), v.sf, |a, b| (text_w(&tx(a, b), dim::TEXT, false) + 3.0).max(5.0));
            let vy = thin(trim_chain(vy), v.sf, |_, _| 4.6);
            // an extension line that would cross the view's own linework starts at the view edge instead
            let vis_s: Vec<(P, P)> = g.visible.iter().map(|s| (map(s[0]), map(s[1]))).collect();
            let blocked = |p: P, q: P| vis_s.iter().any(|(a, b)| properly_crosses(p, q, *a, *b));
            let at_circle_x = |x: f64| circles.iter().any(|(c, _, f, _)| *f && (c.x - x).abs() <= tol.max(1e-9));
            let at_circle_y = |y: f64| circles.iter().any(|(c, _, f, _)| *f && (c.y - y).abs() <= tol.max(1e-9));
            let hx: Vec<(f64, f64)> = hx
                .into_iter()
                .map(|(x, e, _)| {
                    let sx = cx + (x - mid.x) * v.sf;
                    let keep = at_circle_x(x) || e <= yb + 0.3 || !blocked([sx, e - 0.3], [sx, yb]);
                    (x, if keep { e } else { yb })
                })
                .collect();
            let vy: Vec<(f64, f64)> = vy
                .into_iter()
                .map(|(y, e, _)| {
                    let sy = cy + (y - mid.y) * v.sf;
                    let keep = at_circle_y(y) || e <= xl + 0.3 || !blocked([e - 0.3, sy], [xl, sy]);
                    (y, if keep { e } else { xl })
                })
                .collect();
            let px = |m: f64| cx + (m - mid.x) * v.sf;
            let py = |m: f64| cy + (m - mid.y) * v.sf;
            let (ys1, ys2) = (yb - LV1, yb - LV2);
            let (xs1, xs2) = (xl - LV1, xl - LV2);
            if hx.len() >= 2 {
                let n = hx.len();
                let (first, last) = (hx[0], hx[n - 1]);
                if n >= 3 {
                    let xs: Vec<f64> = hx.iter().map(|p| px(p.0)).collect();
                    let es: Vec<f64> = hx.iter().map(|p| p.1).collect();
                    let tt: Vec<String> = hx.windows(2).map(|w| tx(w[0].0, w[1].0)).collect();
                    dim_h(&mut cv, &ctx, &xs, ys1, &es, &tt, -1.0);
                    dim_h(&mut cv, &ctx, &[px(first.0), px(last.0)], ys2, &[first.1, last.1], &[tx(first.0, last.0)], -1.0);
                } else {
                    dim_h(&mut cv, &ctx, &[px(first.0), px(last.0)], ys1, &[first.1, last.1], &[tx(first.0, last.0)], -1.0);
                }
            }
            if vy.len() >= 2 {
                let n = vy.len();
                let (first, last) = (vy[0], vy[n - 1]);
                if n >= 3 {
                    let ys: Vec<f64> = vy.iter().map(|p| py(p.0)).collect();
                    let es: Vec<f64> = vy.iter().map(|p| p.1).collect();
                    let tt: Vec<String> = vy.windows(2).map(|w| tx(w[0].0, w[1].0)).collect();
                    dim_v(&mut cv, &ctx, &ys, xs1, &es, &tt, 1.0);
                    dim_v(&mut cv, &ctx, &[py(first.0), py(last.0)], xs2, &[first.1, last.1], &[tx(first.0, last.0)], 1.0);
                } else {
                    dim_v(&mut cv, &ctx, &[py(first.0), py(last.0)], xs1, &[first.1, last.1], &[tx(first.0, last.0)], 1.0);
                }
            }
            // diameters and radii: one note per distinct size (circles within a few percent of each
            // other are the same size on a noisy mesh), on the first one found
            let mut groups: Vec<(f64, bool, usize, glam::DVec2, f64)> = vec![];
            for (c, r, full, ang) in &circles {
                match groups.iter_mut().find(|g| g.1 == *full && (g.0 / g.2 as f64 - r).abs() < 0.03 * r + 0.02 / v.sf) {
                    Some(gr) => {
                        gr.0 += r;
                        gr.2 += 1;
                    }
                    None => groups.push((*r, *full, 1, *c, *ang)),
                }
            }
            for (rsum, full, n, c, ang) in groups {
                let r = rsum / n as f64;
                let val = if full { fmt::length(2.0 * r, meta.unit, spec.style, meta.approx) } else { fmt::length(r, meta.unit, spec.style, meta.approx) };
                let base = format!("{}{}", if full { "Ø" } else { "R" }, val);
                let t = if n > 1 { format!("{n}× {base}") } else { base };
                circle_note(&mut cv, map(c), r * v.sf, &t, (!full).then_some(ang));
            }
        }

        // cutting-plane markers for the sections taken from this view
        for m in markers.iter().filter(|m| std::ptr::eq(vps[m.parent].g, g)) {
            draw_marker(&mut cv, m, (xl, xr, yb, yt), (cx, cy), mid, v.sf);
        }

        view.annotate(&mut cv, meta, spec.style, &mut lint);
        // caption
        let cap_y = yb - v.cap_off - 4.0;
        cv.text(cx, cap_y, &caption(g, spec.style), 3.8, true, Align::C);
        let sc = fmt::scale_text(v.ratio, arch_imp);
        cv.text(cx, cap_y - 4.2, &format!("SCALE {sc}"), 2.6, false, Align::C);
        let _ = (xr, yt);
    }
    // hatch last so it never hides linework in the viewer, but is not part of collisions
    for (a, b) in hatch_items {
        cv.line(a, b, 0.13, SOLID, 0.25, false);
    }

    // ---- notes (column width and type scale with the sheet)
    if has_notes {
        let nx0 = right - notes_w;
        let nx1 = right;
        let ntop = notes_y0 + notes_h;
        let mut ny = ntop;
        let (fs, pitch) = (2.8 * nscale, 4.0 * nscale);
        cv.line([nx0, ny], [nx1, ny], 0.35, SOLID, 0.0, false);
        cv.text_raw(nx0 + 2.0, ny - 5.0 * nscale, "NOTES", 3.4 * nscale, true, Align::L);
        ny -= 8.0 * nscale;
        cv.line([nx0, ny], [nx1, ny], 0.35, SOLID, 0.0, false);
        ny -= 5.0 * nscale;
        for (i, n) in spec.notes.iter().enumerate() {
            let tag = format!("{}.", i + 1);
            for (k, ln) in wrap(n, notes_w - 10.0 * nscale, fs).iter().enumerate() {
                if k == 0 {
                    cv.text_raw(nx0 + 2.0, ny, &tag, fs, false, Align::L);
                }
                cv.text_raw(nx0 + 7.0 * nscale, ny, ln, fs, false, Align::L);
                ny -= pitch;
            }
            ny -= 1.5 * nscale;
        }
        cv.line([nx0, ny + 2.0], [nx1, ny + 2.0], 0.35, SOLID, 0.0, false);
        cv.line([nx0, ntop], [nx0, ny + 2.0], 0.35, SOLID, 0.0, false);
        cv.line([nx1, ntop], [nx1, ny + 2.0], 0.35, SOLID, 0.0, false);
    }

    // ---- parts list and item balloons on the pictorial view when they fit
    if let Some(t) = &table {
        t.draw(&mut cv, right, area.y0);
        let iso = vps.iter().zip(&drawing.views).find(|(v,_)| v.g.spec.kind == ViewKind::Iso);
        if let Some((v,view)) = iso {
            let (cx,cy) = view.center.into();
            let g = v.g;
            let mid = (g.min + g.max) / 2.0;
            let map = |p: glam::DVec2| -> P { [cx + (p.x - mid.x) * v.sf, cy + (p.y - mid.y) * v.sf] };
            let edges: Vec<(P, P)> = g.visible.iter().map(|s| (map(s[0]), map(s[1]))).collect();
            let body = Rect { x0: cx - v.w / 2.0, y0: cy - v.h / 2.0, x1: cx + v.w / 2.0, y1: cy + v.h / 2.0 };
            let items: Vec<usize> = meta.bom.iter().take(t.rows()).map(|r| r.item).collect();
            if !bom::balloons(&mut cv, &items, body, &edges) {
                // too crowded to label: the table alone identifies the parts
            }
        }
    }

    cv.finish();
    lint.extend(cv.lint());

    // ---- border and title block (never part of collisions)
    let (bx0, by0, bx1, by1) = (MARGIN, MARGIN, w - MARGIN, h - MARGIN);
    let rect = |cv: &mut Canvas, x0: f64, y0: f64, x1: f64, y1: f64, lw: f64| {
        for (a, b) in [([x0, y0], [x1, y0]), ([x1, y0], [x1, y1]), ([x1, y1], [x0, y1]), ([x0, y1], [x0, y0])] {
            cv.line(a, b, lw, SOLID, 0.0, false);
        }
    };
    rect(&mut cv, bx0, by0, bx1, by1, 0.7);
    let ty = by0 + TITLE_H;
    cv.line([bx0, ty], [bx1, ty], 0.5, SOLID, 0.0, false);
    let fr = [0.36, 0.24, 0.10, 0.08, 0.10, 0.12];
    let tot: f64 = fr.iter().sum();
    let sheet_no = meta.sheet_no.max(1);
    let sheet_count = meta.sheet_count.max(sheet_no);
    let overrides = vps.iter().any(|v| (v.ratio - ratio).abs() > 1e-12);
    let scale_cell = if overrides { "AS NOTED".to_string() } else { fmt::scale_text(ratio, arch_imp) };
    let title = if spec.title.trim().is_empty() { spec.name.clone() } else { spec.title.clone() };
    let cells: [(&str, String); 6] = [
        ("TITLE", title.clone()),
        ("PROJECT", meta.project.clone()),
        ("SCALE", scale_cell),
        ("UNITS", fmt::unit_name(meta.unit).to_string()),
        ("DATE", meta.date.clone()),
        ("SHEET", format!("{sheet_no} / {sheet_count}")),
    ];
    let mut cx = bx0;
    let full = bx1 - bx0;
    for (i, (label, value)) in cells.iter().enumerate() {
        let cw = full * fr[i] / tot;
        if i > 0 {
            cv.line([cx, by0], [cx, ty], 0.35, SOLID, 0.0, false);
        }
        cv.text_raw(cx + 2.0, ty - 4.0, label, 2.0, false, Align::L);
        let mut size = if i == 0 { 6.0 } else { 4.0 };
        while size > 2.4 && text_w(value, size, i == 0) > cw - 4.0 {
            size -= 0.2;
        }
        if text_w(value, size, i == 0) > cw - 4.0 {
            lint.push(format!("title block text too long: '{value}'"));
        }
        let base = if i == 0 { by0 + 10.0 } else { by0 + 8.0 };
        cv.text_raw(cx + 2.0, base, value, size, i == 0, Align::L);
        if i == 0 && !spec.name.is_empty() && spec.name != title {
            cv.text_raw(cx + 2.0, by0 + 4.0, &spec.name, 2.8, false, Align::L);
        }
        cx += cw;
    }
    let style_tag = if arch { "ARCHITECTURAL" } else { "MECHANICAL" };
    cv.text_raw(bx1 - 2.0, by0 + 1.5, &format!("{style_tag}  |  paramod"), 1.8, false, Align::R);

    Sheet { drawing, width_mm: pw, height_mm: ph, type_scale: k, lint, items: cv.items, title: format!("{sheet_no}. {title}") }
}

pub fn to_svg(sheet: &Sheet) -> String {
    out::svg(sheet.width_mm, sheet.height_mm, sheet.type_scale, &sheet.items)
}

/// Vector PDF, one page per sheet, real text.
pub fn to_pdf(sheets: &[Sheet]) -> anyhow::Result<Vec<u8>> {
    if sheets.is_empty() {
        anyhow::bail!("no sheets to write");
    }
    let pages: Vec<out::PdfPage> = sheets
        .iter()
        .map(|s| out::PdfPage { w_mm: s.width_mm, h_mm: s.height_mm, k: s.type_scale, items: &s.items, title: &s.title })
        .collect();
    Ok(out::pdf(&pages))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
impl Sheet {
    fn as_ref_for_test(&self) -> Sheet {
        Sheet { drawing: self.drawing.clone(), width_mm: self.width_mm, height_mm: self.height_mm, type_scale: self.type_scale, lint: self.lint.clone(), items: self.items.clone(), title: self.title.clone() }
    }
}
