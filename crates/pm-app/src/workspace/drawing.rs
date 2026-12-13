//! Sheet workspace. Hit testing and previews use the exact placement and
//! projected segments returned with the rendered sheet, including sections.
use super::*;
use glam::{DVec2 as V, dvec2};
use gpui::{PathBuilder, Point, point, size};
use pm_sheet::manual::{self, Book, Dimension, Drawing, Edge, Edit, Measure, View};

#[derive(Default, Clone, Copy, PartialEq)]
enum Tool {
    #[default]
    Move,
    Line,
    Gap,
    Points,
    Angle,
}
#[derive(Default, Clone, Copy)]
struct Camera {
    origin: V,
    scale: f64,
}
fn vec(p: Point<Pixels>) -> V {
    dvec2(f32::from(p.x) as f64, f32::from(p.y) as f64)
}
fn pt(p: V) -> Point<Pixels> {
    point(px(p.x as f32), px(p.y as f32))
}
impl Camera {
    fn screen(self, p: V) -> V {
        self.origin + p * dvec2(self.scale, -self.scale)
    }
    fn paper(self, p: Point<Pixels>) -> V {
        (vec(p) - self.origin) / dvec2(self.scale, -self.scale)
    }
}
#[derive(Default)]
pub(super) struct State {
    pub open: bool,
    page: usize,
    selected: usize,
    tool: Tool,
    picks: Vec<Edge>,
    hover: Option<(usize, Edge)>,
    cursor: V,
    drag: Option<V>,
    camera: Rc<Cell<Camera>>,
    zoom: f64,
    pan: V,
    undo: Vec<Book>,
    message: String,
}
impl State {
    pub(super) fn clear(&mut self) {
        self.picks.clear();
        self.hover = None;
        self.drag = None;
        self.message.clear();
    }
    fn measure(&self) -> Option<Measure> {
        match (self.tool, self.picks.as_slice()) {
            (Tool::Line, [a]) => Some(Measure::Line(*a)),
            (Tool::Gap, [a, b]) => Some(Measure::Gap(*a, *b)),
            (Tool::Angle, [a, b]) => Some(Measure::Angle(*a, *b)),
            (Tool::Points, [a, b]) => Some(Measure::Points([a[0], b[0]])),
            _ => None,
        }
    }
    fn hint(&self) -> String {
        if !self.message.is_empty() {
            return self.message.clone();
        }
        if self.measure().is_some() {
            return "Click to place dimension  ·  Esc to cancel".into();
        }
        let next = if self.picks.is_empty() { "first" } else { "second" };
        match self.tool {
            Tool::Move => "Drag a view to move it  ·  Scroll to zoom  ·  Drag empty paper to pan".into(),
            Tool::Line => "Select a line to dimension its projected length".into(),
            Tool::Gap => format!("Select the {next} parallel edge"),
            Tool::Angle => format!("Select the {next} edge, then place the arc in the desired sector"),
            Tool::Points => format!("Snap to the {next} endpoint"),
        }
    }
    fn target(&self, d: &Drawing) -> Option<(usize, Edge)> {
        let tol = 9. / self.camera.get().scale;
        d.views
            .iter()
            .enumerate()
            .filter(|(i, _)| self.picks.is_empty() || *i == self.selected)
            .filter_map(|(i, v)| {
                v.pick(self.cursor, self.tool == Tool::Points, tol)
                    .map(|(e, dist)| (i, e, dist))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(i, e, _)| (i, e))
    }
    fn select(&mut self, d: &Drawing) -> Option<Dimension> {
        self.message.clear();
        if self.tool == Tool::Move {
            let hit = d.views.iter().enumerate().rev().find(|(_, v)| {
                (self.cursor - v.center)
                    .abs()
                    .cmple(v.size * 0.5 + V::splat(3.))
                    .all()
            });
            self.selected = hit.map_or(usize::MAX, |(i, _)| i);
            self.drag = Some(self.cursor);
        } else if let Some(measure) = self.measure() {
            let dim = Dimension {
                measure,
                at: d.views.get(self.selected)?.model(self.cursor),
            };
            match dim.geometry() {
                Ok(_) => {
                    self.clear();
                    return Some(dim);
                }
                Err(msg) => self.message = msg.into(),
            }
        } else if let Some((i, e)) = self.target(d) {
            self.selected = i;
            self.picks.push(e);
            self.hover = None;
            if let Some(measure) = self.measure() {
                // Validate the pair independently of the eventual placement point.
                let dim = Dimension {
                    measure,
                    at: d.views[i].model(self.cursor),
                };
                if let Err(msg) = dim.geometry()
                    && (!matches!(measure, Measure::Angle(..))
                        || (Dimension {
                            measure,
                            at: dim.at + V::X,
                        })
                        .geometry()
                        .is_err())
                {
                    self.picks.pop();
                    self.message = msg.into();
                }
            }
        } else {
            self.message = "Pick a reference in the same view, or zoom in".into()
        }
        None
    }
}

impl Workspace {
    pub(super) fn toggle_drawing(&mut self, _: &gpui::ClickEvent, win: &mut Window, cx: &mut Context<Self>) {
        self.flush_edit(cx);
        self.drafting.open = !self.drafting.open;
        self.drafting.clear();
        win.focus(&self.focus, cx);
        cx.notify();
    }
    fn ready_to_draw(&self) -> bool {
        !self.busy
            && !self.pending_edit
            && self.inflight.is_none()
            && self.sheets.rev == Some(self.snap.revision)
            && self.snap.summary.errors == 0
    }
    fn commit_drawing(&mut self, book: Book, cx: &mut Context<Self>) {
        self.drafting.clear();
        self.busy = true;
        self.doc.send(Request::DrawingEdit(self.snap.revision, book));
        cx.notify();
    }
    fn edit_view(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Edit, &View)) {
        if !self.ready_to_draw() {
            return;
        }
        let Some(sh) = self.sheets.items.get(self.drafting.page) else {
            return;
        };
        let Some(view) = sh.drawing.views.get(self.drafting.selected) else {
            return;
        };
        let Ok(mut book) = manual::read(&self.snap.source) else {
            return;
        };
        let old = book.clone();
        let edit = book
            .entry(sh.name.clone())
            .or_default()
            .entry(sh.page)
            .or_default()
            .entry(view.index)
            .or_default();
        f(edit, view);
        if self.drafting.undo.len() >= 50 {
            self.drafting.undo.remove(0);
        }
        self.drafting.undo.push(old);
        self.commit_drawing(book, cx)
    }
    pub(super) fn finish_drawing_drag(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(start) = self.drafting.drag.take() else {
            return;
        };
        let cam = self.drafting.camera.get();
        let delta = cam.paper(ev.position) - start;
        if delta.length() * cam.scale > 2. && self.drafting.selected != usize::MAX {
            let Some(sh) = self.sheets.items.get(self.drafting.page) else {
                return;
            };
            let paper = sh.drawing.size;
            self.edit_view(cx, |edit, v| {
                let pad = (v.size * 0.5).min(paper * 0.5);
                edit.center = Some((v.center + delta).clamp(pad, paper - pad));
            });
        }
        cx.notify();
    }
    fn drawing_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(sh) = self.sheets.items.get(self.drafting.page) else {
            return;
        };
        let s = &mut self.drafting;
        let cam = s.camera.get();
        s.cursor = cam.paper(e.position);
        if !e.dragging() {
            s.drag = None;
        }
        if let Some(start) = s.drag
            && s.selected == usize::MAX
        {
            s.pan += vec(e.position) - cam.screen(start);
        }
        if s.tool != Tool::Move && s.measure().is_none() {
            s.hover = s.target(&sh.drawing)
        }
        cx.notify();
    }
    fn drawing_down(&mut self, e: &gpui::MouseDownEvent, win: &mut Window, cx: &mut Context<Self>) {
        if !self.ready_to_draw() {
            return;
        }
        win.focus(&self.focus, cx);
        let Some(sh) = self.sheets.items.get(self.drafting.page) else {
            return;
        };
        self.drafting.cursor = self.drafting.camera.get().paper(e.position);
        if let Some(dim) = self.drafting.select(&sh.drawing) {
            self.edit_view(cx, |edit, _| edit.dimensions.push(dim));
        }
        cx.notify();
    }
    fn drawing_scale(&mut self, up: bool, cx: &mut Context<Self>) {
        let scales = [
            0.001,
            0.002,
            0.005,
            0.01,
            0.02,
            0.04,
            0.05,
            0.1,
            0.125,
            0.2,
            0.25,
            1. / 3.,
            0.5,
            1.,
            2.,
            3.,
            4.,
            5.,
            10.,
            20.,
            50.,
            100.,
        ];
        self.edit_view(cx, |edit, v| {
            let next = if up {
                scales.into_iter().find(|r| *r > v.ratio + 1e-9)
            } else {
                scales.into_iter().rev().find(|r| *r < v.ratio - 1e-9)
            };
            if let Some(r) = next {
                edit.ratio = Some(r)
            }
        });
    }
    pub(super) fn drawing_workspace(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.ensure_sheets(cx);
        let n = self.sheets.items.len();
        self.drafting.page = self.drafting.page.min(n.saturating_sub(1));
        let Some(sh) = self.sheets.items.get(self.drafting.page) else {
            return div()
                .p(px(18.))
                .child(self.sheets.error.clone().unwrap_or_else(|| {
                    if self.sheets.loading {
                        "Preparing sheet…".into()
                    } else {
                        "No geometry to draw".into()
                    }
                }))
                .into_any_element();
        };
        let s = &self.drafting;
        let d = sh.drawing.clone();
        let selected = s.selected;
        let view = d.views.get(selected);
        let row = || {
            div()
                .flex()
                .flex_wrap()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .px(px(10.))
                .py(px(4.))
                .bg(Theme::bar())
        };
        let mut bar = row().child(
            button("dw-sheet", format!("{}  ·  {}/{}", sh.label, s.page + 1, n)).on_click(cx.listener(
                move |w, _, _, cx| {
                    let s = &mut w.drafting;
                    s.page = (s.page + 1) % n;
                    s.selected = 0;
                    s.clear();
                    s.zoom = 1.;
                    s.pan = V::ZERO;
                    cx.notify();
                },
            )),
        );
        for (id, name, tool) in [
            ("dw-move", "Move view", Tool::Move),
            ("dw-line", "Line", Tool::Line),
            ("dw-gap", "Two edges", Tool::Gap),
            ("dw-pts", "Two points", Tool::Points),
            ("dw-angle", "Angle", Tool::Angle),
        ] {
            bar = bar.child(
                (if s.tool == tool {
                    primary_button(id, name)
                } else {
                    button(id, name)
                })
                .on_click(cx.listener(move |w, _, _, cx| {
                    w.drafting.clear();
                    w.drafting.tool = tool;
                    cx.notify()
                })),
            );
        }
        bar = bar
            .child(button("dw-fit", "Fit sheet").on_click(cx.listener(|w, _, _, cx| {
                w.drafting.zoom = 1.;
                w.drafting.pan = V::ZERO;
                cx.notify()
            })))
            .child(button("dw-undo", "Undo").on_click(cx.listener(|w, _, _, cx| {
                if w.ready_to_draw()
                    && let Some(book) = w.drafting.undo.pop()
                {
                    w.commit_drawing(book, cx)
                }
            })));
        let mut properties = row();
        if let Some(v) = view {
            let scale = if v.ratio >= 1. {
                format!("{}:1", v.ratio)
            } else {
                format!("1:{}", (1000. / v.ratio).round() / 1000.)
            };
            properties = properties
                .child(format!("{}   ·   Scale", v.label))
                .child(
                    button("dw-smaller", "−").on_click(cx.listener(|w, _, _, cx| w.drawing_scale(false, cx))),
                )
                .child(scale)
                .child(
                    button("dw-bigger", "+").on_click(cx.listener(|w, _, _, cx| w.drawing_scale(true, cx))),
                )
                .child(
                    button("dw-reset", "Reset view").on_click(cx.listener(|w, _, _, cx| {
                        w.edit_view(cx, |e, _| {
                            e.center = None;
                            e.ratio = None
                        })
                    })),
                )
                .child(
                    button(
                        "dw-auto",
                        if v.hide_auto {
                            "Show auto dims"
                        } else {
                            "Hide auto dims"
                        },
                    )
                    .on_click(cx.listener(|w, _, _, cx| w.edit_view(cx, |e, _| e.hide_auto = !e.hide_auto))),
                );
            if !v.dimensions.is_empty() {
                properties = properties.child(button("dw-pop", "Remove last dimension").on_click(
                    cx.listener(|w, _, _, cx| {
                        w.edit_view(cx, |e, _| {
                            e.dimensions.pop();
                        })
                    }),
                ));
            }
        }
        let mut hint = s.hint();
        if self.snap.summary.errors > 0 {
            hint = "Fix model errors before editing the sheet".into()
        } else if !self.ready_to_draw() {
            hint = "Updating drawing…".into()
        } else if d
            .views
            .iter()
            .any(|v| v.dimensions.iter().any(|m| !v.attached(m)))
        {
            hint.push_str("   ·   Some references changed. Recreate missing dimensions.")
        }
        let mut lines = vec![];
        let mut dots = vec![];
        if let Some(v) = view {
            let center = v.center + s.drag.map_or(V::ZERO, |start| s.cursor - start);
            let r = v.size * 0.5 + V::splat(2.);
            let corners = [
                center - r,
                center + dvec2(r.x, -r.y),
                center + r,
                center + dvec2(-r.x, r.y),
            ];
            for i in 0..4 {
                lines.push(([corners[i], corners[(i + 1) % 4]], 1.));
            }
            if let Some(measure) = s.measure() {
                let dim = Dimension {
                    measure,
                    at: v.model(s.cursor),
                };
                if let Ok(mark) = dim.geometry() {
                    lines.extend(mark.lines.into_iter().map(|e| (e.map(|p| v.paper(p)), 1.5)));
                    hint = format!(
                        "{}   ·   {:.3}{}",
                        hint,
                        mark.value,
                        if mark.angle { "°" } else { "" }
                    );
                }
            }
        }
        for (i, edge) in s.picks.iter().map(|e| (selected, *e)).chain(s.hover) {
            if let Some(v) = d.views.get(i) {
                let pair = edge.map(|p| v.paper(p));
                lines.push((pair, 3.));
                dots.extend(pair);
            }
        }
        let image = sh.image.clone();
        let camera = s.camera.clone();
        let zoom = s.zoom.max(1.);
        let pan = s.pan;
        let surface = canvas(
            |_, _, _| (),
            move |b, _, win, _| {
                let area = dvec2(f32::from(b.size.width) as f64, f32::from(b.size.height) as f64);
                let scale = ((area - V::splat(24.)) / d.size).min_element().max(0.01) * zoom;
                let extent = d.size * scale;
                let corner = vec(b.origin) + (area - extent) * 0.5 + pan;
                let cam = Camera {
                    origin: corner + V::Y * extent.y,
                    scale,
                };
                camera.set(cam);
                let rect = Bounds::new(pt(corner), size(px(extent.x as f32), px(extent.y as f32)));
                let _ = win.paint_image(rect, rect, gpui::Corners::default(), image.clone(), 0, false);
                let color = gpui::rgb(0x0079ce);
                for ([a, b], width) in lines {
                    let mut path = PathBuilder::stroke(px(width));
                    path.move_to(pt(cam.screen(a)));
                    path.line_to(pt(cam.screen(b)));
                    if let Ok(path) = path.build() {
                        win.paint_path(path, color);
                    }
                }
                for p in dots {
                    win.paint_quad(gpui::fill(
                        Bounds::new(pt(cam.screen(p) - V::splat(3.)), size(px(6.), px(6.))),
                        color,
                    ));
                }
            },
        )
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(properties)
            .child(
                div()
                    .id("drawing-paper")
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(Theme::well())
                    .cursor(if s.tool == Tool::Move {
                        CursorStyle::Arrow
                    } else {
                        CursorStyle::Crosshair
                    })
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::drawing_down))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|w, _, _, cx| {
                            w.drafting.clear();
                            cx.notify()
                        }),
                    )
                    .on_mouse_move(cx.listener(Self::drawing_move))
                    .on_scroll(cx.listener(|w, e: &gpui::ScrollEvent, _, cx| {
                        let s = &mut w.drafting;
                        let old = s.zoom.max(1.);
                        let delta = f32::from(e.delta.pixel_delta(px(24.)).y) as f64;
                        s.zoom = (old * (delta * 0.005).exp()).clamp(1., 8.);
                        if let Some(sh) = w.sheets.items.get(s.page) {
                            let center = s.camera.get().screen(sh.drawing.size * 0.5);
                            s.pan += (vec(e.position) - center) * (1. - s.zoom / old);
                            if s.zoom == 1. {
                                s.pan = V::ZERO
                            }
                        }
                        cx.notify();
                    }))
                    .child(surface),
            )
            .child(row().child(hint))
            .into_any_element()
    }
}

impl Workspace {
    pub(super) fn drawing_ready(&self) -> bool {
        self.drafting.open
            && self.ready_to_draw()
            && self.drafting.camera.get().scale > 0.
            && self
                .sheets
                .items
                .first()
                .is_some_and(|s| !s.drawing.views.is_empty())
    }
    pub(super) fn drawing_targets(&self) -> ((f32, f32), (f32, f32), (f32, f32), f64) {
        let v = &self.sheets.items[0].drawing.views[0];
        let camera = self.drafting.camera.get();
        let screen = |p| {
            let a = camera.screen(p);
            (a.x as f32, a.y as f32)
        };
        let [a, b] = *v
            .edges
            .iter()
            .max_by(|a, b| a[0].distance(a[1]).total_cmp(&b[0].distance(b[1])))
            .unwrap();
        (
            screen(v.center),
            screen(v.paper(a.lerp(b, 0.5))),
            screen(v.center + v.size * 0.5 + V::splat(7.)),
            v.ratio,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn click_sequence_snaps_previews_and_places_each_measurement() {
        let mut engine = pm_engine::Engine::new();
        engine.set_source("part \"plate\" = box(40,30,20)\ndrawing \"plate\" { view front nodims }");
        let d = engine.sheets(None).unwrap().remove(0).drawing;
        let v = &d.views[0];
        let lo = v.center - v.size / 2.;
        let hi = v.center + v.size / 2.;
        let bottom = dvec2(v.center.x, lo.y);
        let top = dvec2(v.center.x, hi.y);
        let left = dvec2(lo.x, v.center.y);
        let mut s = State::default();
        s.camera.set(Camera {
            origin: V::ZERO,
            scale: 4.,
        });
        for (tool, picks, value) in [
            (Tool::Line, vec![bottom], 40.),
            (Tool::Points, vec![lo, hi], 40_f64.hypot(20.)),
            (Tool::Gap, vec![bottom, top], 20.),
            (Tool::Angle, vec![bottom, left], 90.),
        ] {
            s.tool = tool;
            for pick in picks {
                s.cursor = pick + V::splat(0.1);
                assert!(s.select(&d).is_none());
            }
            assert!(s.measure().is_some());
            s.cursor = hi + V::splat(10.);
            let dim = s.select(&d).unwrap();
            assert!(v.attached(&dim));
            assert!((dim.geometry().unwrap().value - value).abs() < 1e-6);
            assert!(s.picks.is_empty());
        }
    }
}
