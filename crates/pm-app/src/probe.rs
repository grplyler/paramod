//! Named bounds for the self-test: tag an element, and the test finds and clicks it by name instead
//! of by pixel.
//!
//! Every widget in `widgets.rs` that takes an element id tags itself with that id, so
//! `d.click_p("tb-save")` already works for `button("tb-save", ..)`. Tag anything else with
//! `.probe("name")` (on any element that takes children, a `div` or `Stateful<Div>`).
//!
//! The registry is rebuilt every frame: `frame()` (the first child of the window's root element)
//! starts a new generation, each tagged element stamps its laid-out window bounds during prepaint,
//! and a lookup only sees the current generation, so an element that is no longer drawn is gone.
#![allow(dead_code)]
use gpui::{Bounds, ParentElement, Pixels, SharedString, Styled, canvas};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Default)]
struct Reg {
    generation: u64,
    seen: HashMap<SharedString, (Bounds<Pixels>, u64)>,
}

thread_local! {
    static REG: RefCell<Reg> = RefCell::new(Reg::default());
}

/// Start a new frame of the registry. Put it first among the root element's children.
pub fn frame() -> impl gpui::IntoElement {
    canvas(
        |_, _, _| {
            REG.with_borrow_mut(|r| {
                r.generation += 1;
                let g = r.generation;
                r.seen.retain(|_, (_, at)| *at + 1 >= g);
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// A zero-cost child that stamps its parent's bounds under `name`.
pub fn tag(name: impl Into<SharedString>) -> impl gpui::IntoElement {
    let name = name.into();
    canvas(
        move |b, _, _| {
            REG.with_borrow_mut(|r| {
                let g = r.generation;
                r.seen.insert(name, (b, g));
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// `.probe("name")` on any element with children.
pub trait ProbeExt: ParentElement + Sized {
    fn probe(self, name: impl Into<SharedString>) -> Self {
        self.child(tag(name))
    }
}
impl<T: ParentElement> ProbeExt for T {}

/// Window bounds of the element tagged `name` in the last frame, if it was drawn.
pub fn bounds(name: &str) -> Option<Bounds<Pixels>> {
    REG.with_borrow(|r| {
        r.seen
            .get(name)
            .filter(|(_, at)| *at == r.generation)
            .map(|(b, _)| *b)
    })
}

/// Names drawn in the last frame (diagnostics when a probe is missing).
pub fn names() -> Vec<String> {
    REG.with_borrow(|r| {
        let mut v: Vec<String> = r
            .seen
            .iter()
            .filter(|(_, (_, at))| *at == r.generation)
            .map(|(k, _)| k.to_string())
            .collect();
        v.sort();
        v
    })
}
