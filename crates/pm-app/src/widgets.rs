//! Small stateless widget kit. Each function returns a styled element; the caller wires events.
//! Stateful widgets live in their own modules (`text_input`, `editor`).
use crate::theme::Theme;
use gpui::{
    AnyElement, App, Bounds, Div, ElementId, Pixels, SharedString, Stateful, Window, anchored,
    canvas, deferred, div, prelude::*, px,
};
use std::cell::Cell;
use std::rc::Rc;

/// Text button.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(24.))
        .px(px(10.))
        .rounded(px(4.))
        .bg(Theme::raised())
        .border_1()
        .border_color(Theme::border_strong())
        .text_size(px(12.))
        .text_color(Theme::text())
        .cursor_pointer()
        .hover(|s| s.bg(Theme::hover()))
        .active(|s| s.bg(Theme::active()))
        .child(label.into())
}

/// Accent (primary) button.
pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    button(id, label)
        .bg(Theme::accent())
        .border_color(Theme::accent())
        .text_color(gpui::white())
}

/// Square borderless button holding a glyph. `on` draws it pressed.
pub fn icon_button(
    id: impl Into<ElementId>,
    glyph: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(4.))
        .text_size(px(13.))
        .text_color(if on {
            Theme::text()
        } else {
            Theme::text_muted()
        })
        .when(on, |d| d.bg(Theme::active()))
        .cursor_pointer()
        .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
        .child(glyph.into())
}

/// Tab strip. `on_select(index)` fires on click.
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
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .h_full()
                .flex()
                .items_center()
                .px(px(12.))
                .text_size(px(12.))
                .cursor_pointer()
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
                .on_click(move |_, w, cx| on_select(i, w, cx))
                .child(label.clone())
        }))
}

/// On/off switch.
pub fn toggle(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(30.))
        .h(px(16.))
        .rounded(px(8.))
        .px(px(2.))
        .cursor_pointer()
        .bg(if on { Theme::accent() } else { Theme::active() })
        .when(on, |d| d.justify_end())
        .child(div().size(px(12.)).rounded(px(6.)).bg(gpui::white()))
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

/// Horizontal slider track with knob at `frac` (0..1). The caller handles mouse down (see
/// `Workspace` slider drag) using the bounds recorded in `cell`.
pub fn slider(
    id: impl Into<ElementId>,
    frac: f32,
    cell: Rc<Cell<Bounds<Pixels>>>,
) -> Stateful<Div> {
    let frac = frac.clamp(0.0, 1.0);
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
                .top(px(7.))
                .h(px(4.))
                .rounded(px(2.))
                .bg(Theme::active()),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(7.))
                .h(px(4.))
                .rounded(px(2.))
                .w(gpui::relative(frac))
                .bg(Theme::accent()),
        )
        .child(
            div()
                .absolute()
                .top(px(3.))
                .left(gpui::relative(frac))
                .ml(px(-6.))
                .size(px(12.))
                .rounded(px(6.))
                .bg(gpui::white())
                .border_1()
                .border_color(Theme::accent()),
        )
}

/// Drag handle between two panels. `vertical` = a vertical bar that resizes widths.
pub fn splitter(id: impl Into<ElementId>, vertical: bool) -> Stateful<Div> {
    let d = div()
        .id(id)
        .flex_none()
        .bg(Theme::border())
        .hover(|s| s.bg(Theme::accent()));
    if vertical {
        d.w(px(3.)).h_full().cursor_col_resize()
    } else {
        d.h(px(3.)).w_full().cursor_row_resize()
    }
}

/// A dropdown. `open` draws the option list in a floating layer; `on_pick(index)` fires on choice
/// and `on_close` on a click outside.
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
    div()
        .id(SharedString::from(format!("{id}-select")))
        .flex_1()
        .flex()
        .items_center()
        .justify_between()
        .h(px(22.))
        .px(px(8.))
        .rounded(px(4.))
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
        .on_click(move |_, w, cx| on_toggle(w, cx))
        .child(label)
        .child(div().text_color(Theme::text_muted()).child("▾"))
        .when(open, |d| {
            d.child(
                deferred(
                    anchored().snap_to_window_with_margin(px(8.)).child(
                        div()
                            .id(SharedString::from(format!("{id}-menu")))
                            // Clicks on an option must not also reach what is under the list
                            // (the drawer tabs, when the list opens upward over them).
                            .occlude()
                            .mt(px(24.))
                            .min_w(px(140.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .bg(Theme::raised())
                            .border_1()
                            .border_color(Theme::border_strong())
                            .shadow_lg()
                            .on_mouse_down_out(move |_, w, cx| t2(w, cx))
                            .children(options.iter().enumerate().map(|(i, o)| {
                                let on_pick = on_pick.clone();
                                div()
                                    .id(SharedString::from(format!("{id}-opt-{i}")))
                                    .px(px(10.))
                                    .py(px(3.))
                                    .text_size(px(12.))
                                    .cursor_pointer()
                                    .when(Some(i) == current, |d| d.text_color(Theme::accent()))
                                    .hover(|s| s.bg(Theme::hover()))
                                    .on_click(move |_, w, cx| on_pick(i, w, cx))
                                    .child(o.clone())
                            })),
                    ),
                )
                .priority(1),
            )
        })
}

/// Vertical scrolling list container.
pub fn scroll_list(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).flex().flex_col().overflow_y_scroll()
}

/// Small caps section header for side panels.
pub fn section_header(title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(26.))
        .px(px(10.))
        .text_size(px(11.))
        .text_color(Theme::text_muted())
        .child(title.into())
}

/// A pill for tool activity / counts.
pub fn chip(text: impl Into<SharedString>, color: gpui::Rgba) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .py(px(1.))
        .rounded(px(8.))
        .border_1()
        .border_color(color)
        .text_size(px(11.))
        .text_color(color)
        .child(text.into())
}

pub fn empty_note(text: impl Into<SharedString>) -> AnyElement {
    div()
        .p(px(10.))
        .text_size(px(12.))
        .text_color(Theme::text_faint())
        .child(text.into())
        .into_any_element()
}
