//! Canvas painting: grid, axes, geometry coloured by solve state, selection/hover, tool previews,
//! snap glyphs and the box-select rectangle.
use super::model::{self, SnapKind, SolveState, V2, View2};
use super::overlay;
use super::tools::{Pending, Tool};
use gpui::{
    App, Bounds, Hsla, PathBuilder, Pixels, Point, Rgba, SharedString, TextAlign, TextRun, Window, fill, outline,
    point, px, rgb, rgba, size,
};
use pm_core::{SkEntityKind as E, SketchDoc, SketchPlane};

pub struct Scene {
    pub doc: SketchDoc,
    pub view: View2,
    pub sel: Vec<model::Sel>,
    pub hover: Option<model::Sel>,
    pub pending: Pending,
    pub tool: Tool,
    pub snap: Option<model::Snap>,
    pub cursor: Option<V2>,
    pub boxsel: Option<(V2, V2)>,
}

fn c_under() -> Rgba {
    rgb(0x58a6ff)
}
fn c_full() -> Rgba {
    rgb(0xe8eaee)
}
fn c_failed() -> Rgba {
    rgb(0xe5534b)
}
fn c_construction() -> Rgba {
    rgb(0xe39a3b)
}
fn c_selected() -> Rgba {
    rgb(0xffd24a)
}
fn c_hover() -> Rgba {
    rgb(0xfff0b0)
}
fn c_preview() -> Rgba {
    rgba(0x9fc6ffcc)
}

pub fn axis_names(p: SketchPlane) -> (&'static str, &'static str) {
    match p {
        SketchPlane::Xy => ("X", "Y"),
        SketchPlane::Xz => ("X", "Z"),
        SketchPlane::Yz => ("Y", "Z"),
    }
}

struct Painter<'a> {
    origin: Point<Pixels>,
    view: &'a View2,
}

impl Painter<'_> {
    fn sp(&self, s: V2) -> Point<Pixels> {
        point(self.origin.x + px(s[0] as f32), self.origin.y + px(s[1] as f32))
    }
    fn wp(&self, w: V2) -> Point<Pixels> {
        self.sp(self.view.to_screen(w))
    }
    fn polyline(&self, window: &mut Window, pts: &[V2], width: f32, color: impl Into<Hsla>, dashed: bool) {
        if pts.len() < 2 {
            return;
        }
        let mut b = PathBuilder::stroke(px(width));
        if dashed {
            b = b.dash_array(&[px(6.), px(4.)]);
        }
        b.move_to(self.wp(pts[0]));
        for p in &pts[1..] {
            b.line_to(self.wp(*p));
        }
        if let Ok(path) = b.build() {
            window.paint_path(path, color.into());
        }
    }
    fn dot(&self, window: &mut Window, w: V2, r: f32, color: impl Into<Hsla>) {
        let c = self.wp(w);
        window.paint_quad(fill(Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(2. * r), px(2. * r))), color.into()));
    }
}

fn text(window: &mut Window, cx: &mut App, s: &str, at: Point<Pixels>, color: impl Into<Hsla>, sz: f32) {
    let font = window.text_style().font();
    let run = TextRun { len: s.len(), font, color: color.into(), background_color: None, underline: None, strikethrough: None };
    let shaped = window.text_system().shape_line(SharedString::from(s.to_string()), px(sz), &[run], None);
    let _ = shaped.paint(at, px(sz * 1.3), TextAlign::Left, None, window, cx);
}

/// Points along an arc (CCW from `a0` by `sw`) for painting.
pub fn arc_points(c: V2, r: f64, a0: f64, sw: f64, scale: f64) -> Vec<V2> {
    let n = ((sw * r * scale / 4.0).ceil() as usize).clamp(8, 256);
    (0..=n)
        .map(|i| {
            let a = a0 + sw * i as f64 / n as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

pub fn paint(b: Bounds<Pixels>, sc: &Scene, window: &mut Window, cx: &mut App) {
    let mut view = sc.view;
    view.size = [b.size.width.as_f32() as f64, b.size.height.as_f32() as f64];
    let p = Painter { origin: b.origin, view: &view };
    let (w, h) = (view.size[0], view.size[1]);

    // Grid: minor every step, major every 5 steps.
    let step = view.grid_step(12.0);
    let lo = view.to_world([0.0, h]);
    let hi = view.to_world([w, 0.0]);
    let vline = |window: &mut Window, x: f64, c: Rgba, wid: f32| {
        let s = p.wp([x, 0.0]);
        window.paint_quad(fill(Bounds::new(point(s.x - px(wid / 2.), b.top()), size(px(wid), b.size.height)), c));
    };
    let hline = |window: &mut Window, y: f64, c: Rgba, wid: f32| {
        let s = p.wp([0.0, y]);
        window.paint_quad(fill(Bounds::new(point(b.left(), s.y - px(wid / 2.)), size(b.size.width, px(wid))), c));
    };
    let (i0, i1) = ((lo[0] / step).floor() as i64, (hi[0] / step).ceil() as i64);
    let (j0, j1) = ((lo[1] / step).floor() as i64, (hi[1] / step).ceil() as i64);
    if (i1 - i0) < 2000 && (j1 - j0) < 2000 {
        for i in i0..=i1 {
            let c = if i % 5 == 0 { rgba(0xffffff14) } else { rgba(0xffffff08) };
            vline(window, i as f64 * step, c, 1.0);
        }
        for j in j0..=j1 {
            let c = if j % 5 == 0 { rgba(0xffffff14) } else { rgba(0xffffff08) };
            hline(window, j as f64 * step, c, 1.0);
        }
    }
    // Plane axes, labelled, and the origin.
    let (ua, va) = axis_names(sc.doc.plane);
    hline(window, 0.0, rgba(0xe5534b88), 1.0);
    vline(window, 0.0, rgba(0x3fb95088), 1.0);
    let o = p.wp([0.0, 0.0]);
    let label_y = o.y.clamp(b.top() + px(4.), b.bottom() - px(18.));
    text(window, cx, ua, point(b.right() - px(16.), label_y - px(16.)), rgb(0xe5534b), 12.);
    let label_x = o.x.clamp(b.left() + px(4.), b.right() - px(16.));
    text(window, cx, va, point(label_x + px(5.), b.top() + px(4.)), rgb(0x3fb950), 12.);
    window.paint_quad(outline(Bounds::new(point(o.x - px(4.), o.y - px(4.)), size(px(8.), px(8.))), rgb(0xd7dae0), Default::default()));

    // Geometry.
    let doc = &sc.doc;
    let pos = model::positions(doc);
    let rad = model::radii(doc);
    let base = match model::solve_state(doc) {
        SolveState::Under => c_under(),
        SolveState::Full => c_full(),
        SolveState::Failed => c_failed(),
    };
    let at = |n: &str| model::point_index(doc, n).map(|i| pos[i]);
    let picks: &[model::Sel] = match &sc.pending {
        Pending::Dim { picks } => picks,
        _ => &[],
    };
    let is_sel = |s: &model::Sel| sc.sel.contains(s) || picks.contains(s);
    let is_hover = |s: &model::Sel| sc.hover.as_ref() == Some(s);
    for (i, e) in doc.entities.iter().enumerate() {
        let me = model::Sel::Entity(e.name.clone());
        let pts: Vec<V2> = match &e.kind {
            E::Line { a, b } => match (at(a), at(b)) {
                (Some(a), Some(b)) => vec![a, b],
                _ => continue,
            },
            E::Circle { center, .. } => match at(center) {
                Some(c) => arc_points(c, rad[i], 0.0, std::f64::consts::TAU, view.scale),
                None => continue,
            },
            E::Arc { center, start, end } => match (at(center), at(start), at(end)) {
                (Some(c), Some(s), Some(en)) => {
                    let (c, r, a0, sw) = model::arc_geom(c, s, en);
                    arc_points(c, r, a0, sw, view.scale)
                }
                _ => continue,
            },
        };
        let (color, width) = if is_sel(&me) {
            (c_selected(), 2.5)
        } else if is_hover(&me) {
            (c_hover(), 2.5)
        } else if e.construction {
            (c_construction(), 1.2)
        } else {
            (base, 1.6)
        };
        p.polyline(window, &pts, width, color, e.construction);
    }
    for (i, pt) in doc.points.iter().enumerate() {
        let me = model::Sel::Point(pt.name.clone());
        let (c, r) = if is_sel(&me) {
            (c_selected(), 3.5)
        } else if is_hover(&me) {
            (c_hover(), 4.0)
        } else {
            (base, 2.5)
        };
        p.dot(window, pos[i], r, c);
    }

    // Constraint glyphs and dimensions, over the geometry.
    let c_dim = rgb(0x7fc8b4);
    for it in overlay::layout(doc, &view) {
        let me = model::Sel::Constraint(it.ci);
        let color = if is_sel(&me) {
            c_selected()
        } else if is_hover(&me) {
            c_hover()
        } else {
            c_dim
        };
        let pt = |v: V2| point(px((v[0]) as f32) + b.origin.x, px((v[1]) as f32) + b.origin.y);
        for l in &it.lines {
            if l.len() < 2 {
                continue;
            }
            let mut pb = PathBuilder::stroke(px(1.0));
            pb.move_to(pt(l[0]));
            for q in &l[1..] {
                pb.line_to(pt(*q));
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, color);
            }
        }
        let r = it.rect;
        let bounds = Bounds::from_corners(pt([r.x0, r.y0]), pt([r.x1, r.y1]));
        if it.dim {
            window.paint_quad(fill(bounds, rgba(0x1b1d22ee)));
            text(window, cx, &it.text, point(bounds.origin.x + px(5.), bounds.origin.y + px(1.5)), color, 11.5);
        } else {
            window.paint_quad(fill(bounds, rgba(0x23272eee)));
            window.paint_quad(outline(bounds, color, Default::default()));
            let tw = overlay::text_w(&it.text) - 10.0;
            text(
                window,
                cx,
                &it.text,
                point(bounds.origin.x + px(((overlay::GLYPH - tw) / 2.0) as f32), bounds.origin.y + px(1.5)),
                color,
                11.5,
            );
        }
    }

    // Tool preview from the pending step to the snapped cursor.
    if let (Some(sn), true) = (&sc.snap, sc.tool != Tool::Select) {
        let cur = sn.pos;
        match &sc.pending {
            Pending::LineFirst { p: a } => p.polyline(window, &[a.pos, cur], 1.4, c_preview(), false),
            Pending::Line { last, .. } => {
                if let Some(a) = at(last) {
                    p.polyline(window, &[a, cur], 1.4, c_preview(), false);
                }
            }
            Pending::Rect { c1 } => {
                let a = c1.pos;
                p.polyline(window, &[a, [cur[0], a[1]], cur, [a[0], cur[1]], a], 1.4, c_preview(), false);
            }
            Pending::Circle { center } => {
                let r = model::dist(center.pos, cur);
                p.polyline(window, &arc_points(center.pos, r, 0.0, std::f64::consts::TAU, view.scale), 1.4, c_preview(), false);
                p.polyline(window, &[center.pos, cur], 1.0, c_preview(), true);
            }
            Pending::Arc { center, start: None } => p.polyline(window, &[center.pos, cur], 1.0, c_preview(), true),
            Pending::Arc { center, start: Some(st) } => {
                let (c, r, a0, _) = model::arc_geom(center.pos, st.pos, cur);
                let sw = model::sweep(a0, model::angle(model::sub(cur, c)));
                p.polyline(window, &arc_points(c, r, a0, sw, view.scale), 1.4, c_preview(), false);
            }
            Pending::None | Pending::Dim { .. } => {}
        }
        // Snap glyph next to the cursor.
        let glyph = match &sn.kind {
            SnapKind::None => None,
            SnapKind::Point(_) => Some("◆ point"),
            SnapKind::Origin => Some("⊕ origin"),
            SnapKind::Horizontal => Some("— H"),
            SnapKind::Vertical => Some("| V"),
        };
        p.dot(window, cur, 2.0, c_preview());
        if let Some(g) = glyph {
            let s = p.wp(cur);
            text(window, cx, g, point(s.x + px(10.), s.y + px(8.)), rgb(0xffd24a), 11.);
        }
    }

    // Box select.
    if let Some((a, c)) = sc.boxsel {
        let (sa, sc2) = (p.wp(a), p.wp(c));
        let bb = Bounds::from_corners(
            point(sa.x.min(sc2.x), sa.y.min(sc2.y)),
            point(sa.x.max(sc2.x), sa.y.max(sc2.y)),
        );
        window.paint_quad(fill(bb, rgba(0x4c8dff22)));
        window.paint_quad(outline(bb, rgb(0x4c8dff), Default::default()));
    }
}
