//! Sketch editor view. CONTRACT (T20) placeholder: the interface the workspace codes against; the
//! sketch threads fill the body. Spec: docs/sketch-ui.md.
#![allow(dead_code)]
use gpui::{Context, EventEmitter, Window, div, prelude::*};
use pm_core::SketchDoc;

#[derive(Clone, Debug)]
pub enum SketchEvent {
    /// The user changed the sketch (tool finished, drag released, dimension edited). The workspace
    /// writes it to the source with `Engine::update_sketch`, then calls `set_doc` with the re-read doc.
    Changed(SketchDoc),
    /// "Finish sketch" pressed: leave sketch mode.
    Finished,
}

pub struct SketchEditor {
    doc: SketchDoc,
    /// Param names offered when typing a dimension expression.
    params: Vec<String>,
}

impl EventEmitter<SketchEvent> for SketchEditor {}

impl SketchEditor {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { doc: SketchDoc::default(), params: vec![] }
    }
    /// Show this sketch. Called on entering sketch mode and after every rebuild (keep the current
    /// tool, selection, pan and zoom when the name is unchanged).
    pub fn set_doc(&mut self, doc: SketchDoc, cx: &mut Context<Self>) {
        self.doc = doc;
        cx.notify();
    }
    pub fn set_params(&mut self, params: Vec<String>, cx: &mut Context<Self>) {
        self.params = params;
        cx.notify();
    }
    pub fn doc(&self) -> &SketchDoc {
        &self.doc
    }
}

impl Render for SketchEditor {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().items_center().justify_center().child(format!("Sketch editor: {}", self.doc.name))
    }
}
