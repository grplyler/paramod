//! Sketch editor view: a painted 2D canvas for one `SketchDoc` with drawing tools, selection,
//! dragging under the live solver, pan/zoom/fit, a toolbar and a status line. Spec:
//! docs/sketch-ui.md. Pure logic lives in `model` (geometry, hit testing, snapping, edits) and
//! `tools` (tool state machines); this file is the gpui view and painting.
#![allow(dead_code)]
pub mod demo;
pub mod expr;
pub mod model;
pub mod overlay;
mod paint;
#[cfg(test)]
mod tests;
pub mod tools;

use gpui::{
    App, Bounds, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, ScrollDelta, ScrollEvent, SharedString, Window, canvas, div,
    prelude::*, px, rgba,
};
use expr::Field;
use model::{CTool, DimPlan, Sel, Snap, SnapKind, V2, View2};
use pm_core::SketchDoc;
use std::cell::Cell;
use std::rc::Rc;
use tools::{DimClick, Pending, Tool, Tools};

use crate::theme::Theme;

#[derive(Clone, Debug)]
pub enum SketchEvent {
    /// The user changed the sketch (tool finished, drag released, dimension edited). The workspace
    /// writes it to the source with `Engine::update_sketch`, then calls `set_doc` with the re-read doc.
    Changed(SketchDoc),
    /// "Finish sketch" pressed: leave sketch mode.
    Finished,
}

/// Pick/snap radius in screen pixels.
const PICK_PX: f64 = 7.0;
/// Screen movement before a press turns into a drag.
const DRAG_PX: f64 = 3.0;

enum Drag {
    Pan { last: V2 },
    /// Pressed on geometry in Select; becomes a move once the mouse travels.
    Move { start_doc: SketchDoc, moved: Vec<(String, V2)>, start: V2, press: V2, live: bool, what: Sel, shift: bool },
    Box { start: V2, cur: V2, shift: bool },
}

/// What the open dimension field will edit.
#[derive(Clone, Debug)]
enum DimTarget {
    New(DimPlan),
    Existing(usize),
}

/// The inline expression field for a dimension.
struct DimEdit {
    target: DimTarget,
    field: Field,
    /// Highlighted completion.
    choice: usize,
    /// Why the last Enter was refused (the engine's or solver's message).
    error: Option<String>,
    /// Screen position of the dimension's text (canvas pixels).
    anchor: V2,
}

pub struct SketchEditor {
    doc: SketchDoc,
    /// Param names offered when typing a dimension expression.
    params: Vec<String>,
    /// Param values, so a typed expression can be evaluated (see `set_param_values`).
    param_values: Vec<(String, f64)>,
    edit: Option<DimEdit>,
    tools: Tools,
    sel: Vec<Sel>,
    hover: Option<Sel>,
    view: View2,
    need_fit: bool,
    /// Cursor in canvas pixels, and the snap there for the active tool.
    cursor: Option<V2>,
    snap: Option<Snap>,
    drag: Option<Drag>,
    focus: FocusHandle,
    area: Rc<Cell<Bounds<Pixels>>>,
    /// Shown in the status line when an edit is refused (e.g. dragging fully constrained geometry).
    note: Option<String>,
}

impl EventEmitter<SketchEvent> for SketchEditor {}

impl Focusable for SketchEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SketchEditor {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            doc: SketchDoc::default(),
            params: vec![],
            param_values: vec![],
            edit: None,
            tools: Tools::default(),
            sel: vec![],
            hover: None,
            view: View2::default(),
            need_fit: true,
            cursor: None,
            snap: None,
            drag: None,
            focus: cx.focus_handle(),
            area: Rc::new(Cell::new(Bounds::default())),
            note: None,
        }
    }
    /// Show this sketch. Called on entering sketch mode and after every rebuild (keep the current
    /// tool, selection, pan and zoom when the name is unchanged).
    pub fn set_doc(&mut self, mut doc: SketchDoc, cx: &mut Context<Self>) {
        if doc.solved.points.len() != doc.points.len() || doc.solved.radii.len() != doc.entities.len() {
            model::resolve(&mut doc);
        }
        if doc.name != self.doc.name {
            self.tools = Tools::default();
            self.sel.clear();
            self.need_fit = true;
        } else {
            self.sel.retain(|s| match s {
                Sel::Point(n) => model::point_index(&doc, n).is_some(),
                Sel::Entity(n) => model::entity_index(&doc, n).is_some(),
                Sel::Constraint(i) => *i < doc.constraints.len(),
            });
            if let Pending::Line { last, start, .. } = &self.tools.pending {
                if model::point_index(&doc, last).is_none() || model::point_index(&doc, start).is_none() {
                    self.tools.pending = Pending::None;
                }
            }
        }
        self.hover = None;
        // A drag in progress keeps its own copy; a rebuild landing mid-drag must not snap it back.
        if !matches!(self.drag, Some(Drag::Move { live: true, .. })) {
            self.doc = doc;
        }
        cx.notify();
    }
    pub fn set_params(&mut self, params: Vec<String>, cx: &mut Context<Self>) {
        self.params = params;
        cx.notify();
    }
    /// Param names and current values: names feed completion, values let a typed expression be
    /// checked and evaluated by the language before it is accepted. Call after every rebuild.
    pub fn set_param_values(&mut self, values: Vec<(String, f64)>, cx: &mut Context<Self>) {
        self.params = values.iter().map(|(n, _)| n.clone()).collect();
        self.param_values = values;
        cx.notify();
    }
    pub fn doc(&self) -> &SketchDoc {
        &self.doc
    }
    /// Fit the view to the geometry on the next paint (entering sketch mode on a sketch that
    /// changed while it was closed).
    pub fn refit(&mut self) {
        self.need_fit = true;
    }
    /// For the self-test: the canvas view and its bounds in window coordinates, so synthetic
    /// mouse events can be aimed at sketch points, and whether a dimension field is open.
    pub fn probe(&self) -> (View2, Bounds<Pixels>, bool) {
        (self.view, self.area.get(), self.edit.is_some())
    }

    // ---- state helpers --------------------------------------------------------------------------

    pub fn tool(&self) -> Tool {
        self.tools.tool
    }
    pub fn set_tool(&mut self, t: Tool, cx: &mut Context<Self>) {
        self.tools.set(t);
        if t != Tool::Select {
            self.sel.clear();
        }
        self.note = None;
        cx.notify();
    }
    pub fn selection(&self) -> &[Sel] {
        &self.sel
    }

    fn tol(&self) -> f64 {
        PICK_PX / self.view.scale
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        model::resolve(&mut self.doc);
        cx.emit(SketchEvent::Changed(self.doc.clone()));
        cx.notify();
    }

    fn local(&self, p: gpui::Point<Pixels>) -> V2 {
        let b = self.area.get();
        [(p.x - b.origin.x).as_f32() as f64, (p.y - b.origin.y).as_f32() as f64]
    }

    fn update_hover(&mut self, s: V2) {
        let w = self.view.to_world(s);
        if self.tools.tool == Tool::Select || self.tools.tool == Tool::Dimension {
            self.snap = None;
            let over = if self.tools.tool == Tool::Select { self.overlay_hit(s) } else { None };
            self.hover = match over {
                Some(ci) => Some(Sel::Constraint(ci)),
                None => model::hit(&self.doc, w, self.tol()),
            };
        } else {
            let from = if self.tools.infers_hv() { self.tools.anchor(&self.doc) } else { None };
            let sn = model::snap(&self.doc, w, from, self.tol(), &[]);
            self.hover = match &sn.kind {
                SnapKind::Point(n) => Some(Sel::Point(n.clone())),
                _ => None,
            };
            self.snap = Some(sn);
        }
    }

    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.view.fit(model::bbox(&self.doc));
        cx.notify();
    }

    fn delete_selection(&mut self, cx: &mut Context<Self>) {
        if model::delete(&mut self.doc, &self.sel) {
            self.sel.clear();
            self.hover = None;
            self.commit(cx);
        }
    }

    /// The constraint glyph or dimension under canvas pixel `s`.
    fn overlay_hit(&self, s: V2) -> Option<usize> {
        let items = overlay::layout(&self.doc, &self.view);
        let hit = overlay::hit_item(&items, s)?;
        // A dimension's leader starts at the point it measures (a circle's radius line starts at
        // its centre): a click on a point wins over such a line, but never over a label or glyph.
        let on_label = items.iter().any(|it| it.ci == hit && it.rect.grow(2.0).contains(s));
        let on_point = matches!(model::hit(&self.doc, self.view.to_world(s), self.tol()), Some(Sel::Point(_)));
        if !on_label && on_point { None } else { Some(hit) }
    }

    fn apply_ctool(&mut self, t: CTool, cx: &mut Context<Self>) {
        let new = model::constraints_for(&self.doc, t, &self.sel);
        if new.is_empty() {
            self.note = Some(format!("{} needs {} selected", t.label(), t.needs()));
            cx.notify();
            return;
        }
        match model::apply_constraints(&mut self.doc, new) {
            Ok(()) => {
                self.sel.clear();
                self.note = None;
                self.commit(cx);
            }
            Err(m) => {
                self.note = Some(format!("Not added: {m}"));
                cx.notify();
            }
        }
    }

    // ---- dimension field ------------------------------------------------------------------------

    /// Params as the language will see them: known values, plus any name only listed (as 1).
    fn eval_params(&self) -> Vec<(String, f64)> {
        let mut v = self.param_values.clone();
        for n in &self.params {
            if !v.iter().any(|(m, _)| m == n) {
                v.push((n.clone(), 1.0));
            }
        }
        v
    }

    /// The doc with the dimension being created drawn in (for the live preview).
    fn preview_doc(&self) -> SketchDoc {
        let mut d = self.doc.clone();
        if let Some(DimEdit { target: DimTarget::New(plan), field, .. }) = &self.edit {
            d.constraints.push(pm_core::SkConstraint {
                kind: plan.kind,
                refs: plan.refs.clone(),
                expr: Some(field.text.clone()),
                value: expr::validate(&field.text, &self.eval_params()).ok().or(Some(plan.value)),
            });
        }
        d
    }

    fn open_edit(&mut self, target: DimTarget, cx: &mut Context<Self>) {
        let (text, ci) = match &target {
            DimTarget::New(plan) => (model::value_text(plan.value), self.doc.constraints.len()),
            DimTarget::Existing(ci) => {
                let c = &self.doc.constraints[*ci];
                let t = c.expr.clone().or_else(|| c.value.map(model::value_text)).unwrap_or_default();
                (t, *ci)
            }
        };
        self.edit = Some(DimEdit { target, field: Field::new(&text), choice: 0, error: None, anchor: [0.0, 0.0] });
        let d = self.preview_doc();
        let items = overlay::layout(&d, &self.view);
        if let (Some(it), Some(e)) = (items.iter().find(|i| i.ci == ci && i.dim), self.edit.as_mut()) {
            e.anchor = it.rect.center();
        }
        self.tools.pending = Pending::None;
        self.note = None;
        cx.notify();
    }

    fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        if self.edit.take().is_some() {
            cx.notify();
        }
    }

    fn submit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.edit.as_ref() else { return };
        let value = match expr::validate(&ed.field.text, &self.eval_params()) {
            Ok(v) => v,
            Err(m) => {
                self.edit.as_mut().map(|e| e.error = Some(m));
                cx.notify();
                return;
            }
        };
        let text = ed.field.text.trim().to_string();
        let mut d = self.doc.clone();
        let r = match &ed.target {
            DimTarget::New(plan) => model::add_dimension(&mut d, plan, &text, value),
            DimTarget::Existing(ci) => model::set_dimension(&mut d, *ci, &text, value),
        };
        match r {
            Ok(()) => {
                self.doc = d;
                self.edit = None;
                self.sel.clear();
                self.commit(cx);
            }
            Err(m) => {
                self.edit.as_mut().map(|e| e.error = Some(m));
                cx.notify();
            }
        }
    }

    fn edit_key(&mut self, key: &str, typed: Option<&str>, cx: &mut Context<Self>) {
        let params = self.params.clone();
        let Some(ed) = self.edit.as_mut() else { return };
        let comps = expr::completions(ed.field.before_cursor(), &params);
        match key {
            "enter" => return self.submit_edit(cx),
            "escape" => return self.cancel_edit(cx),
            "tab" => {
                if let Some(c) = comps.get(ed.choice.min(comps.len().saturating_sub(1))) {
                    ed.field.complete(c);
                    ed.choice = 0;
                }
            }
            "down" => ed.choice = (ed.choice + 1) % comps.len().max(1),
            "up" => ed.choice = (ed.choice + comps.len().max(1) - 1) % comps.len().max(1),
            _ => {
                if ed.field.key(key, typed) {
                    ed.choice = 0;
                    ed.error = None;
                }
            }
        }
        cx.notify();
    }

    fn toggle_construction(&mut self, cx: &mut Context<Self>) {
        if model::toggle_construction(&mut self.doc, &self.sel) {
            self.commit(cx);
        } else {
            self.note = Some("Select lines, arcs or circles to toggle construction".into());
            cx.notify();
        }
    }

    // ---- input ----------------------------------------------------------------------------------

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let s = self.local(e.position);
        self.cursor = Some(s);
        self.note = None;
        // a click on the canvas leaves the dimension field (Enter accepts, Esc cancels)
        self.cancel_edit(cx);
        if e.button != MouseButton::Left {
            self.drag = Some(Drag::Pan { last: s });
            return;
        }
        let w = self.view.to_world(s);
        if self.tools.tool == Tool::Dimension {
            let what = model::hit(&self.doc, w, self.tol());
            match self.tools.dim_click(&self.doc, what) {
                DimClick::Picked => {}
                DimClick::Ready(plan) => self.open_edit(DimTarget::New(plan), cx),
                DimClick::Note(n) => self.note = Some(n),
            }
            self.update_hover(s);
            cx.notify();
            return;
        }
        if self.tools.tool != Tool::Select {
            self.update_hover(s);
            let sn = self.snap.clone().unwrap_or(Snap { pos: w, kind: SnapKind::None });
            if self.tools.click(&mut self.doc, sn) {
                self.commit(cx);
            }
            self.update_hover(s);
            cx.notify();
            return;
        }
        let shift = e.modifiers.shift;
        if let Some(ci) = self.overlay_hit(s) {
            let me = Sel::Constraint(ci);
            if e.click_count >= 2 && self.doc.constraints[ci].kind.is_dimension() {
                self.sel = vec![me];
                self.open_edit(DimTarget::Existing(ci), cx);
                return;
            }
            if shift {
                match self.sel.iter().position(|x| *x == me) {
                    Some(i) => {
                        self.sel.remove(i);
                    }
                    None => self.sel.push(me),
                }
            } else {
                self.sel = vec![me];
            }
            cx.notify();
            return;
        }
        match model::hit(&self.doc, w, self.tol()) {
            Some(what) => {
                let pos = model::positions(&self.doc);
                let names = model::drag_points(&self.doc, &what);
                let moved = names
                    .into_iter()
                    .filter_map(|n| model::point_index(&self.doc, &n).map(|i| (n, pos[i])))
                    .collect();
                self.drag =
                    Some(Drag::Move { start_doc: self.doc.clone(), moved, start: w, press: s, live: false, what, shift });
            }
            None => {
                if !shift {
                    self.sel.clear();
                }
                self.drag = Some(Drag::Box { start: w, cur: w, shift });
            }
        }
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let s = self.local(e.position);
        self.cursor = Some(s);
        let w = self.view.to_world(s);
        match self.drag.as_mut() {
            Some(Drag::Pan { last }) => {
                let (dx, dy) = (s[0] - last[0], s[1] - last[1]);
                *last = s;
                self.view.pan(dx, dy);
            }
            Some(Drag::Box { cur, .. }) => *cur = w,
            Some(Drag::Move { start_doc, moved, start, press, live, .. }) => {
                if !*live && model::dist(s, *press) < DRAG_PX {
                    return;
                }
                *live = true;
                match model::drag_step(start_doc, moved, model::sub(w, *start)) {
                    Some(d) => {
                        self.doc = d;
                        self.note = None;
                    }
                    None => self.note = Some("Cannot move: that geometry is fixed by its constraints".into()),
                }
            }
            None => self.update_hover(s),
        }
        if e.pressed_button.is_none() && self.drag.is_some() {
            self.drag = None;
        }
        cx.notify();
    }

    fn mouse_up(&mut self, _e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        match self.drag.take() {
            Some(Drag::Box { start, cur, shift }) => {
                if model::dist(self.view.to_screen(start), self.view.to_screen(cur)) >= DRAG_PX {
                    for s in model::box_select(&self.doc, start, cur) {
                        if !self.sel.contains(&s) {
                            self.sel.push(s);
                        }
                    }
                } else if !shift {
                    self.sel.clear();
                }
            }
            Some(Drag::Move { live: true, start_doc, .. }) => {
                if self.doc != start_doc {
                    self.commit(cx);
                }
            }
            Some(Drag::Move { live: false, what, shift, .. }) => {
                if shift {
                    if let Some(i) = self.sel.iter().position(|s| *s == what) {
                        self.sel.remove(i);
                    } else {
                        self.sel.push(what);
                    }
                } else {
                    self.sel = vec![what];
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.local(e.position);
        match e.delta {
            ScrollDelta::Pixels(p) => {
                let (dx, dy) = (p.x.as_f32() as f64, p.y.as_f32() as f64);
                if e.modifiers.control || e.modifiers.platform {
                    self.view.zoom_about(at, (dy * 0.005).exp());
                } else {
                    self.view.pan(dx, dy);
                }
            }
            ScrollDelta::Lines(l) => self.view.zoom_about(at, (l.y as f64 * 0.12).exp()),
        }
        cx.notify();
    }

    fn pinch(&mut self, e: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.local(e.position);
        self.view.zoom_about(at, (e.delta as f64).exp());
        cx.notify();
    }

    fn key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if m.platform || m.control || m.alt {
            return;
        }
        let key = e.keystroke.key.as_str();
        if self.edit.is_some() {
            let typed = e.keystroke.key_char.as_deref();
            self.edit_key(key, typed, cx);
            cx.stop_propagation();
            return;
        }
        if key == "enter" && self.tools.tool == Tool::Dimension {
            if let Some(plan) = self.tools.dim_confirm(&self.doc) {
                self.open_edit(DimTarget::New(plan), cx);
            }
            cx.stop_propagation();
            return;
        }
        match key {
            "escape" => {
                self.tools.escape();
                if self.tools.tool == Tool::Select && self.tools.pending == Pending::None && self.drag.is_none() {
                    self.sel.clear();
                }
                self.note = None;
            }
            "backspace" | "delete" => self.delete_selection(cx),
            "f" | "home" => self.fit(cx),
            "x" => self.toggle_construction(cx),
            k => match Tool::from_key(k) {
                Some(t) => self.set_tool(t, cx),
                None => return,
            },
        }
        if let Some(s) = self.cursor {
            self.update_hover(s);
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ---- widgets --------------------------------------------------------------------------------

    fn button(id: impl Into<SharedString>, label: impl Into<SharedString>, on: bool) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id.into())
            .flex()
            .items_center()
            .h(px(22.))
            .px(px(6.))
            .flex_none()
            .whitespace_nowrap()
            .rounded(px(3.))
            .text_size(px(12.))
            .cursor_pointer()
            .text_color(if on { Theme::text() } else { Theme::text_muted() })
            .when(on, |d| d.bg(Theme::accent_soft()))
            .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
            .child(label.into())
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let tool = self.tools.tool;
        let mut bar = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(6.))
            .h(px(32.))
            .flex_none()
            .bg(Theme::bar())
            .border_b_1()
            .border_color(Theme::border());
        for t in Tool::ALL {
            let key = if t == Tool::Select { "Esc".to_string() } else { t.key().to_uppercase() };
            bar = bar.child(
                Self::button(format!("sk-tool-{}", t.label()), format!("{} {key}", t.label()), tool == t)
                    .on_click(cx.listener(move |v, _, _, cx| v.set_tool(t, cx))),
            );
        }
        bar.child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(Theme::border_strong()))
            .child(
                Self::button("sk-construction", "Construction X", false)
                    .on_click(cx.listener(|v, _, _, cx| v.toggle_construction(cx))),
            )
            .child(Self::button("sk-delete", "Delete", false).on_click(cx.listener(|v, _, _, cx| v.delete_selection(cx))))
            .child(Self::button("sk-fit", "Fit F", false).on_click(cx.listener(|v, _, _, cx| v.fit(cx))))
            .child(div().flex_1().min_w(px(0.)))
            .child(
                div()
                    .flex_shrink(1.)
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .text_color(Theme::text_faint())
                    .mr(px(8.))
                    .child(format!("{} · {}", self.doc.name, plane_name(self.doc.plane))),
            )
            .child(
                div()
                    .id("sk-finish")
                    .flex()
                    .flex_none()
                    .whitespace_nowrap()
                    .items_center()
                    .h(px(22.))
                    .px(px(10.))
                    .rounded(px(3.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(gpui::white())
                    .bg(Theme::accent())
                    .hover(|s| s.bg(rgba(0x5c9dffff)))
                    .child("Finish sketch")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SketchEvent::Finished))),
            )
    }

    /// Second bar: constraint buttons, enabled by what is selected.
    fn constraint_bar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let ok = if self.tools.tool == Tool::Select { model::applicable(&self.doc, &self.sel) } else { [false; 9] };
        let mut bar = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(6.))
            .h(px(28.))
            .flex_none()
            .bg(Theme::bar())
            .border_b_1()
            .border_color(Theme::border())
            .child(div().text_size(px(11.)).text_color(Theme::text_faint()).mr(px(6.)).child("Constrain"));
        for (i, t) in CTool::ALL.into_iter().enumerate() {
            bar = bar.child(if ok[i] {
                Self::button(format!("sk-con-{}", t.label()), t.label(), false)
                    .on_click(cx.listener(move |v, _, _, cx| v.apply_ctool(t, cx)))
            } else {
                div()
                    .id(SharedString::from(format!("sk-con-{}", t.label())))
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .px(px(8.))
                    .text_size(px(12.))
                    .text_color(Theme::text_faint())
                    .opacity(0.55)
                    .child(t.label())
            });
        }
        bar
    }

    /// The inline expression field, with live check and param completion.
    fn dim_field(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let ed = self.edit.as_ref()?;
        let params = self.eval_params();
        let checked = expr::validate(&ed.field.text, &params);
        let comps = expr::completions(ed.field.before_cursor(), &self.params);
        let (before, after) = {
            let t = &ed.field.text;
            let at = t.char_indices().nth(ed.field.cursor).map_or(t.len(), |(i, _)| i);
            (t[..at].to_string(), t[at..].to_string())
        };
        let w = 190.0;
        let ci = match &ed.target {
            DimTarget::New(_) => self.doc.constraints.len(),
            DimTarget::Existing(ci) => *ci,
        };
        let items = overlay::layout(&self.preview_doc(), &self.view);
        let anchor = items.iter().find(|i| i.ci == ci && i.dim).map_or(ed.anchor, |i| [i.rect.center()[0], i.rect.y1]);
        let area = self.area.get();
        let maxx = (area.size.width.as_f32() as f64 - w - 6.0).max(6.0);
        let left = (anchor[0] - w / 2.0).clamp(6.0, maxx);
        let top = (anchor[1] + 4.0).clamp(4.0, (area.size.height.as_f32() as f64 - 120.0).max(4.0));
        let (msg, colour) = match (&ed.error, &checked) {
            (Some(m), _) => (m.clone(), Theme::error()),
            (None, Err(m)) => (m.clone(), Theme::error()),
            (None, Ok(v)) => (format!("= {}", model::value_text(*v)), Theme::text_muted()),
        };
        let mut list = div().flex().flex_col();
        for (i, c) in comps.iter().take(6).enumerate() {
            let name = c.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("sk-comp-{c}")))
                    .px(px(6.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(Theme::text())
                    .when(i == ed.choice.min(comps.len().saturating_sub(1)), |d| d.bg(Theme::accent_soft()))
                    .hover(|s| s.bg(Theme::hover()))
                    .child(c.clone())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(e) = v.edit.as_mut() {
                            e.field.complete(&name);
                            e.choice = 0;
                            e.error = None;
                        }
                        cx.notify();
                    })),
            );
        }
        Some(
            div()
                .id("sk-dim-field")
                .absolute()
                .left(px(left as f32))
                .top(px(top as f32))
                .w(px(w as f32))
                .bg(Theme::raised())
                .border_1()
                .border_color(Theme::accent())
                .rounded(px(4.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(26.))
                        .px(px(6.))
                        .text_size(px(13.))
                        .font_family(Theme::mono_font())
                        .text_color(Theme::text())
                        .when(ed.field.all, |d| {
                            d.child(div().bg(Theme::accent_soft()).rounded(px(2.)).child(ed.field.text.clone()))
                        })
                        .when(!ed.field.all, |d| {
                            d.child(before.clone())
                                .child(div().w(px(1.)).h(px(15.)).bg(Theme::accent()))
                                .child(after.clone())
                        }),
                )
                .child(div().px(px(6.)).pb(px(4.)).text_size(px(11.)).text_color(colour).child(msg))
                .when(!comps.is_empty(), |d| d.child(div().border_t_1().border_color(Theme::border()).child(list)))
                .into_any_element(),
        )
    }

    fn status_line(&self) -> gpui::Div {
        let state = model::solve_state(&self.doc);
        let colour = match state {
            model::SolveState::Full => Theme::ok(),
            model::SolveState::Under => Theme::info(),
            model::SolveState::Failed => Theme::error(),
        };
        let coords = self.cursor.map(|s| {
            let w = self.view.to_world(s);
            let w = self.snap.as_ref().map_or(w, |sn| sn.pos);
            format!("{:.2}, {:.2}", w[0], w[1])
        });
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(10.))
            .h(px(24.))
            .flex_none()
            .bg(Theme::bar())
            .border_t_1()
            .border_color(Theme::border())
            .text_size(px(11.))
            .child(div().text_color(colour).child(model::status_text(&self.doc)))
            .child(div().text_color(Theme::text_muted()).child(match &self.note {
                Some(n) => n.clone(),
                None => self.tools.tool.hint(&self.tools.pending).to_string(),
            }))
            .child(div().flex_1())
            .when(!self.sel.is_empty(), |d| {
                d.child(div().text_color(Theme::text_muted()).child(format!("{} selected", self.sel.len())))
            })
            .when_some(coords, |d, c| d.child(div().text_color(Theme::text_faint()).child(c)))
    }
}

pub fn plane_name(p: pm_core::SketchPlane) -> &'static str {
    match p {
        pm_core::SketchPlane::Xy => "XY",
        pm_core::SketchPlane::Xz => "XZ",
        pm_core::SketchPlane::Yz => "YZ",
    }
}

impl Render for SketchEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let b = self.area.get();
        let size = [b.size.width.as_f32() as f64, b.size.height.as_f32() as f64];
        if size[0] > 1.0 && size[1] > 1.0 {
            if self.view.size != size {
                self.view.size = size;
            }
            if self.need_fit {
                self.need_fit = false;
                self.view.fit(model::bbox(&self.doc));
            }
        }
        let scene = paint::Scene {
            doc: self.preview_doc(),
            view: self.view,
            sel: self.sel.clone(),
            hover: self.hover.clone(),
            pending: self.tools.pending.clone(),
            tool: self.tools.tool,
            snap: self.snap.clone(),
            cursor: self.cursor,
            boxsel: match &self.drag {
                Some(Drag::Box { start, cur, .. }) => Some((*start, *cur)),
                _ => None,
            },
        };
        let id = cx.entity_id();
        let area = self.area.clone();
        let surface = canvas(
            move |b, _, cx| {
                let old = area.replace(b);
                if old.size != b.size {
                    cx.notify(id);
                }
            },
            move |b, _, window, cx| paint::paint(b, &scene, window, cx),
        )
        .size_full();

        div()
            .id("sketch-editor")
            .key_context("SketchEditor")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(Theme::bg())
            .child(self.toolbar(cx))
            .child(self.constraint_bar(cx))
            .child(
                div()
                    .id("sketch-canvas")
                    .relative()
                    .flex_1()
                    .overflow_hidden()
                    .cursor(if self.tools.tool == Tool::Select {
                        gpui::CursorStyle::Arrow
                    } else {
                        gpui::CursorStyle::Crosshair
                    })
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
                    .on_mouse_move(cx.listener(Self::mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
                    .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
                    .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
                    .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::mouse_up))
                    .on_mouse_up_out(MouseButton::Right, cx.listener(Self::mouse_up))
                    .on_hover(cx.listener(|v, hovered: &bool, _, cx| {
                        if !*hovered {
                            v.cursor = None;
                            v.snap = None;
                            v.hover = None;
                            cx.notify();
                        }
                    }))
                    .on_scroll(cx.listener(Self::scroll))
                    .on_pinch(cx.listener(Self::pinch))
                    .child(surface)
                    .children(self.dim_field(cx)),
            )
            .child(self.status_line())
    }
}
