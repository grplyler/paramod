//! The one control vocabulary of docs/ui.md. Screens compose these and never restyle a control
//! locally; every colour comes from `Theme`. Each control has hover, pressed, keyboard-focus
//! (2 px accent ring, drawn only for keyboard focus) and disabled states.
//!
//! Self-test: every widget that takes an element id tags itself with it (see `probe.rs`), so the
//! test clicks it by name.
//!
//! Text steps: caption 11 (section labels, hints), body 12 (every control), emphasis 13 (titles).
//! Control height 24 (toolbars, inline) or 28 (dialogs, fields that take typing).
#![allow(dead_code)] // the vocabulary is larger than any one screen uses
use crate::probe;
#[allow(unused_imports)]
pub use crate::probe::ProbeExt;
use crate::theme::Theme;
use gpui::{
    AnyElement, AnyView, App, BoxShadow, Bounds, ClickEvent, Div, ElementId, FontWeight, Pixels,
    Render, SharedString, Stateful, StyleRefinement, Svg, Window, anchored, canvas, deferred, div,
    point, prelude::*, px, svg,
};
use std::cell::Cell;
use std::rc::Rc;

pub const CONTROL_H: f32 = 24.;
pub const FIELD_H: f32 = 28.;
/// Radius of controls and rows; menus, dialogs and floating bars use `RADIUS_LG`.
pub const RADIUS: f32 = 5.;
pub const RADIUS_LG: f32 = 8.;

// ---- shared bits -------------------------------------------------------------------------------

/// A 16 px stroke icon from `assets/icons/<name>.svg` (Lucide), tinted like text. gpui does not
/// inherit a parent's text colour into an `svg`, so the colour is set here (muted) and overridden
/// with `.text_color(..)` where the control knows its state.
pub fn icon(name: &str) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(16.))
        .flex_none()
        .text_color(Theme::text_muted())
}

/// The 2 px accent ring around a keyboard-focused control, outside its bounds.
pub fn ring(s: StyleRefinement) -> StyleRefinement {
    s.shadow(vec![BoxShadow {
        color: Theme::accent().into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }])
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(RADIUS))
            .bg(Theme::raised())
            .border_1()
            .border_color(Theme::border_strong())
            .shadow(Theme::box_shadow())
            .text_size(px(11.))
            .text_color(Theme::text())
            .child(self.0.clone())
    }
}

/// Tooltip builder for `.tooltip(tip("Save"))`. Icon-only controls always carry one.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

fn id_name(id: &ElementId) -> SharedString {
    SharedString::from(id.to_string())
}

/// A mouse press on a control must not move keyboard focus off the editor or viewport; keyboard
/// focus (Tab) still reaches the control.
fn no_focus_steal<E: InteractiveElement>(e: E) -> E {
    e.on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
}

// ---- buttons -----------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `raised` fill with a `border_strong` outline.
    Outline,
    /// No fill or outline until hover (toolbars, row actions).
    Ghost,
    /// `accent_fill`; one per surface at most.
    Primary,
}

/// A text button of any kind. `enabled = false` draws the disabled state (no hover, default
/// cursor): attach no click handler then.
pub fn btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: Kind,
    enabled: bool,
) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id_name(&id);
    let mut d = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .h(px(CONTROL_H))
        .px(px(10.))
        .rounded(px(RADIUS))
        .text_size(px(12.))
        .text_color(Theme::text())
        .border_1()
        .border_color(gpui::transparent_black())
        .tab_index(0)
        .focus_visible(ring);
    d = no_focus_steal(d);
    d = match (kind, enabled) {
        (Kind::Outline, true) => d
            .bg(Theme::raised())
            .border_color(Theme::border_strong())
            .cursor_pointer()
            .hover(|s| s.bg(Theme::hover()))
            .active(|s| s.bg(Theme::active())),
        (Kind::Ghost, true) => d
            .cursor_pointer()
            .hover(|s| s.bg(Theme::hover()))
            .active(|s| s.bg(Theme::active())),
        (Kind::Primary, true) => d
            .bg(Theme::accent_fill())
            .border_color(Theme::accent_fill())
            .text_color(Theme::on_accent())
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .active(|s| s.opacity(0.82)),
        (Kind::Outline, false) => d
            .bg(Theme::raised())
            .border_color(Theme::border())
            .text_color(Theme::text_faint())
            .cursor_default(),
        (Kind::Ghost, false) => d.text_color(Theme::text_faint()).cursor_default(),
        (Kind::Primary, false) => d
            .bg(Theme::raised())
            .border_color(Theme::border())
            .text_color(Theme::text_faint())
            .cursor_default(),
    };
    d.child(label.into()).child(probe::tag(name))
}

/// Outlined button.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    btn(id, label, Kind::Outline, true)
}

/// Ghost button: no fill or outline until hovered.
pub fn ghost_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    btn(id, label, Kind::Ghost, true)
}

/// Primary (accent) button.
pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    btn(id, label, Kind::Primary, true)
}

/// A ghost button that opens a menu: the label and a small chevron.
pub fn menu_button(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool) -> Stateful<Div> {
    let id: ElementId = id.into();
    let d = btn(id, label, Kind::Ghost, true);
    d.child(icon("chevron-down").size(px(12.)).text_color(Theme::text_muted()))
        .when(open, |d| d.bg(Theme::active()))
}

type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Square ghost button holding an icon. Always has a tooltip naming the action. `on` draws the
/// pressed-in "active" look (a panel toggle that is open).
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: SharedString,
    tip: SharedString,
    on: bool,
    enabled: bool,
    size: f32,
    on_click: Option<Click>,
}

pub fn icon_button(
    id: impl Into<ElementId>,
    icon: &str,
    tip: impl Into<SharedString>,
) -> IconButton {
    IconButton {
        id: id.into(),
        icon: SharedString::from(icon.to_string()),
        tip: tip.into(),
        on: false,
        enabled: true,
        size: CONTROL_H,
        on_click: None,
    }
}

impl IconButton {
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn size(mut self, px: f32) -> Self {
        self.size = px;
        self
    }
    /// Does nothing while disabled.
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let name = id_name(&self.id);
        let group = SharedString::from(format!("{name}-g"));
        let fg = if !self.enabled {
            Theme::text_faint()
        } else if self.on {
            Theme::text()
        } else {
            Theme::text_muted()
        };
        let mut d = div()
            .id(self.id)
            .group(group.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(self.size))
            .rounded(px(RADIUS))
            .tab_index(0)
            .focus_visible(ring)
            .when(self.on, |d| d.bg(Theme::active()))
            .tooltip(tip(self.tip));
        d = no_focus_steal(d);
        let ic = icon(&self.icon).text_color(fg);
        if self.enabled {
            d = d
                .cursor_pointer()
                .hover(|s| s.bg(Theme::hover()))
                .active(|s| s.bg(Theme::active()));
            let ic = ic.group_hover(group, |s| s.text_color(Theme::text()));
            if let Some(f) = self.on_click {
                d = d.on_click(move |e, w, cx| f(e, w, cx));
            }
            d.child(ic).child(probe::tag(name))
        } else {
            d.cursor_default().child(ic).child(probe::tag(name))
        }
    }
}

// ---- segmented control and toggle pill ---------------------------------------------------------

/// One segment of a `segmented` control: a text label or an icon (with the tooltip naming it).
#[derive(Clone)]
pub struct Seg {
    key: SharedString,
    label: Option<SharedString>,
    icon: Option<SharedString>,
    tip: Option<SharedString>,
}

impl Seg {
    pub fn text(key: &str, label: impl Into<SharedString>) -> Seg {
        Seg {
            key: key.to_string().into(),
            label: Some(label.into()),
            icon: None,
            tip: None,
        }
    }
    pub fn icon(key: &str, icon: &str, tip: impl Into<SharedString>) -> Seg {
        Seg {
            key: key.to_string().into(),
            label: None,
            icon: Some(icon.to_string().into()),
            tip: Some(tip.into()),
        }
    }
}

/// Mutually exclusive choices as one outlined group; the chosen segment is `active` with `text`.
/// Segment `i` has the element id `{id}-{key}`. `on_select(index)` fires on click.
pub fn segmented(
    id: &str,
    items: &[Seg],
    active: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let on_select = Rc::new(on_select);
    let n = items.len();
    div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .h(px(CONTROL_H))
        .p(px(1.))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(Theme::border_strong())
        .children(items.iter().enumerate().map(|(i, seg)| {
            let on_select = on_select.clone();
            let chosen = i == active;
            let sid = SharedString::from(format!("{id}-{}", seg.key));
            let group = SharedString::from(format!("{sid}-g"));
            let fg = if chosen { Theme::text() } else { Theme::text_muted() };
            let mut d = div()
                .id(sid.clone())
                .group(group.clone())
                .flex()
                .items_center()
                .justify_center()
                .h_full()
                .min_w(px(if seg.icon.is_some() { 26. } else { 0. }))
                .px(px(if seg.icon.is_some() { 4. } else { 10. }))
                .rounded(px(RADIUS - 1.))
                .text_size(px(12.))
                .text_color(fg)
                .cursor_pointer()
                .tab_index(0)
                .focus_visible(ring)
                .when(chosen, |d| d.bg(Theme::active()))
                .when(!chosen, |d| {
                    d.hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
                })
                .on_click(move |_, w, cx| on_select(i, w, cx));
            d = no_focus_steal(d);
            if let Some(t) = seg.tip.clone() {
                d = d.tooltip(tip(t));
            }
            let d = match (&seg.icon, &seg.label) {
                (Some(ic), _) => d.child(
                    icon(ic)
                        .text_color(fg)
                        .group_hover(group, |s| s.text_color(Theme::text())),
                ),
                (None, Some(l)) => d.child(l.clone()),
                _ => d,
            };
            let _ = n;
            d.child(probe::tag(sid))
        }))
}

/// An independent on/off display option (Edges, Grid, Ortho): `active` fill when on.
pub fn toggle_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id_name(&id);
    let d = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(CONTROL_H))
        .px(px(8.))
        .rounded(px(RADIUS))
        .text_size(px(12.))
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(ring)
        .text_color(if on { Theme::text() } else { Theme::text_muted() })
        .when(on, |d| d.bg(Theme::active()))
        .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
        .active(|s| s.bg(Theme::active()));
    no_focus_steal(d).child(label.into()).child(probe::tag(name))
}

/// On/off switch: `accent_fill` track when on.
pub fn toggle(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id_name(&id);
    let d = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(30.))
        .h(px(16.))
        .rounded_full()
        .px(px(2.))
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(ring)
        .bg(if on { Theme::accent_fill() } else { Theme::active() })
        .when(on, |d| d.justify_end());
    no_focus_steal(d)
        .child(div().size(px(12.)).rounded_full().bg(Theme::on_accent()))
        .child(probe::tag(name))
}

// ---- tabs --------------------------------------------------------------------------------------

/// Text-only tab strip with a 2 px accent underline on the active tab. Tab `i` has the element id
/// `{id}-{i}`; `on_select(index)` fires on click.
pub fn tabs(
    id: &str,
    labels: &[SharedString],
    active: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let on_select = Rc::new(on_select);
    div()
        .flex()
        .flex_row()
        .h_full()
        .items_end()
        .children(labels.iter().enumerate().map(|(i, label)| {
            let on_select = on_select.clone();
            let is_active = i == active;
            let tid = SharedString::from(format!("{id}-{i}"));
            let d = div()
                .id(tid.clone())
                .h_full()
                .flex()
                .items_center()
                .px(px(12.))
                .text_size(px(12.))
                .cursor_pointer()
                .tab_index(0)
                .focus_visible(ring)
                .border_b_2()
                .border_color(if is_active {
                    Theme::accent()
                } else {
                    gpui::transparent_black().into()
                })
                .text_color(if is_active {
                    Theme::text()
                } else {
                    Theme::text_muted()
                })
                .hover(|s| s.text_color(Theme::text()))
                .on_click(move |_, w, cx| on_select(i, w, cx));
            no_focus_steal(d).child(label.clone()).child(probe::tag(tid))
        }))
}

// ---- field, slider, splitter -------------------------------------------------------------------

/// The chrome of a text field: `well` fill, `border_strong` outline, `accent` outline while
/// focused. Put the editor inside. `height` is `CONTROL_H` inline or `FIELD_H` in dialogs.
pub fn field_shell(focused: bool, height: f32) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(height))
        .px(px(8.))
        .rounded(px(RADIUS))
        .bg(Theme::well())
        .border_1()
        .border_color(if focused {
            Theme::accent()
        } else {
            Theme::border_strong()
        })
        .text_size(px(12.))
        .text_color(Theme::text())
}

/// Records the laid-out bounds of its parent into `cell` (absolute, fills the parent). Use it to map
/// mouse positions for sliders and splitters.
pub fn bounds_probe(cell: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    canvas(move |bounds, _, _| cell.set(bounds), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// Horizontal slider: 2 px track, `accent_fill` filled part, 12 px thumb. `frac` is 0..1; the
/// caller handles mouse down (see `Workspace` slider drag) using the bounds recorded in `cell`.
pub fn slider(
    id: impl Into<ElementId>,
    frac: f32,
    cell: Rc<Cell<Bounds<Pixels>>>,
) -> Stateful<Div> {
    let frac = frac.clamp(0.0, 1.0);
    let id: ElementId = id.into();
    let name = id_name(&id);
    div()
        .id(id)
        .relative()
        .flex_1()
        .h(px(18.))
        .cursor_pointer()
        .child(bounds_probe(cell))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(8.))
                .h(px(2.))
                .rounded(px(1.))
                .bg(Theme::border_strong()),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(8.))
                .h(px(2.))
                .rounded(px(1.))
                .w(gpui::relative(frac))
                .bg(Theme::accent_fill()),
        )
        .child(
            div()
                .absolute()
                .top(px(3.))
                .left(gpui::relative(frac))
                .ml(px(-6.))
                .size(px(12.))
                .rounded_full()
                .bg(Theme::on_accent())
                .border_1()
                .border_color(Theme::border_strong()),
        )
        .child(probe::tag(name))
}

/// Drag handle between two panels. `vertical` = a vertical bar that resizes widths.
pub fn splitter(id: impl Into<ElementId>, vertical: bool) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id_name(&id);
    let d = div()
        .id(id)
        .flex_none()
        .bg(Theme::border())
        .hover(|s| s.bg(Theme::accent()));
    let d = if vertical {
        d.w(px(3.)).h_full().cursor_col_resize()
    } else {
        d.h(px(3.)).w_full().cursor_row_resize()
    };
    d.child(probe::tag(name))
}

// ---- rows, lists -------------------------------------------------------------------------------

/// A list or tree row: 24 px, `hover` on hover, `accent_soft` with `text` when selected. Add
/// children; wire `on_click`.
pub fn row(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id_name(&id);
    let d = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(CONTROL_H))
        .px(px(8.))
        .rounded(px(RADIUS))
        .text_size(px(12.))
        .text_color(if selected { Theme::text() } else { Theme::text_muted() })
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(ring)
        .when(selected, |d| d.bg(Theme::accent_soft()))
        .when(!selected, |d| {
            d.hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
        });
    no_focus_steal(d).child(probe::tag(name))
}

/// Vertical scrolling list container.
pub fn scroll_list(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).flex().flex_col().overflow_y_scroll()
}

/// Section label: 11 px uppercase, medium weight, `text_muted`.
pub fn section_header(title: impl Into<SharedString>) -> Div {
    let t: SharedString = title.into();
    div()
        .flex()
        .items_center()
        .h(px(28.))
        .px(px(12.))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(Theme::text_muted())
        .child(SharedString::from(t.to_uppercase()))
}

/// A hairline between sections.
pub fn hairline() -> Div {
    div().flex_none().h(px(1.)).w_full().bg(Theme::border())
}

/// A pill for tool activity / counts.
pub fn chip(text: impl Into<SharedString>, color: gpui::Rgba) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .py(px(1.))
        .rounded_full()
        .border_1()
        .border_color(color)
        .text_size(px(11.))
        .text_color(color)
        .child(text.into())
}

/// A `chip` led by a 12 px icon (tool activity: running, done, failed).
pub fn status_chip(icon_name: &str, text: impl Into<SharedString>, color: gpui::Rgba) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .py(px(1.))
        .rounded_full()
        .border_1()
        .border_color(color)
        .text_size(px(11.))
        .text_color(color)
        .child(icon(icon_name).size(px(12.)).text_color(color))
        .child(text.into())
}

pub fn empty_note(text: impl Into<SharedString>) -> AnyElement {
    div()
        .p(px(12.))
        .text_size(px(12.))
        .text_color(Theme::text_faint())
        .child(text.into())
        .into_any_element()
}

// ---- menus, dropdown, dialog -------------------------------------------------------------------

/// A menu surface: `raised`, radius 8, one shadow. Put `menu_item`s inside; position it with
/// `popup`.
pub fn menu(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        // Clicks on an item must not also reach what is under the menu.
        .occlude()
        .min_w(px(160.))
        .p(px(4.))
        .flex()
        .flex_col()
        .gap(px(1.))
        .rounded(px(RADIUS_LG))
        .bg(Theme::raised())
        .border_1()
        .border_color(Theme::border_strong())
        .shadow(Theme::box_shadow())
}

/// One menu line: 24 px, `hover` fill. Add children (label, then a faint detail).
pub fn menu_item(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    let id: ElementId = id.into();
    let name = id_name(&id);
    let d = div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .h(px(CONTROL_H))
        .px(px(8.))
        .rounded(px(RADIUS))
        .text_size(px(12.))
        .text_color(if selected { Theme::accent() } else { Theme::text() })
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(ring)
        .hover(|s| s.bg(Theme::hover()))
        .active(|s| s.bg(Theme::active()));
    no_focus_steal(d).child(probe::tag(name))
}

/// A hairline between menu groups.
pub fn menu_sep() -> Div {
    div().h(px(1.)).mx(px(4.)).my(px(3.)).bg(Theme::border())
}

/// Float `child` in its own layer under its parent, kept inside the window. Used for menus.
pub fn popup(child: impl IntoElement) -> AnyElement {
    deferred(anchored().snap_to_window_with_margin(px(8.)).child(child))
        .priority(2)
        .into_any_element()
}

/// A dropdown. `open` draws the option list in a floating layer; `on_pick(index)` fires on choice
/// and `on_toggle` on a click on the field or outside the list.
pub fn select(
    id: &str,
    options: &[SharedString],
    current: Option<usize>,
    open: bool,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = current
        .and_then(|i| options.get(i))
        .cloned()
        .unwrap_or_else(|| "-".into());
    let on_toggle = Rc::new(on_toggle);
    let on_pick = Rc::new(on_pick);
    let t2 = on_toggle.clone();
    let sid = SharedString::from(format!("{id}-select"));
    let d = div()
        .id(sid.clone())
        .flex_1()
        .flex()
        .items_center()
        .justify_between()
        .h(px(CONTROL_H))
        .px(px(8.))
        .rounded(px(RADIUS))
        .bg(Theme::well())
        .border_1()
        .border_color(if open {
            Theme::accent()
        } else {
            Theme::border_strong()
        })
        .text_size(px(12.))
        .text_color(Theme::text())
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(ring)
        .on_click(move |_, w, cx| on_toggle(w, cx));
    no_focus_steal(d)
        .child(label)
        .child(icon("chevron-down").size(px(12.)).text_color(Theme::text_muted()))
        .child(probe::tag(sid))
        .when(open, |d| {
            d.child(popup(
                menu(SharedString::from(format!("{id}-menu")))
                    .mt(px(CONTROL_H + 3.))
                    .on_mouse_down_out(move |_, w, cx| t2(w, cx))
                    .children(options.iter().enumerate().map(|(i, o)| {
                        let on_pick = on_pick.clone();
                        menu_item(SharedString::from(format!("{id}-opt-{i}")), Some(i) == current)
                            .on_click(move |_, w, cx| on_pick(i, w, cx))
                            .child(o.clone())
                    })),
            ))
        })
}

/// A modal dialog: a `scrim` over the window and a card (`raised`, radius 8, shadow) with a title
/// (13 px, medium), the body and a footer row for the buttons (right-aligned, primary last).
pub fn dialog(
    id: &str,
    width: f32,
    title: impl Into<SharedString>,
    body: impl IntoElement,
    footer: impl IntoElement,
) -> AnyElement {
    div()
        .id(SharedString::from(format!("{id}-scrim")))
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(Theme::scrim())
        .occlude()
        .child(
            div()
                .id(SharedString::from(id.to_string()))
                .w(px(width))
                .max_h(px(620.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .p(px(16.))
                .rounded(px(RADIUS_LG))
                .bg(Theme::raised())
                .border_1()
                .border_color(Theme::border_strong())
                .shadow(Theme::box_shadow())
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Theme::text())
                        .child(title.into()),
                )
                .child(body)
                .child(div().flex().justify_end().gap(px(8.)).child(footer)),
        )
        .into_any_element()
}

/// The first child of the window's root element: starts a new self-test registry frame.
pub fn frame() -> impl IntoElement {
    probe::frame()
}

/// Names the self-test can click right now (diagnostics).
pub fn probe_names() -> Vec<String> {
    probe::names()
}
