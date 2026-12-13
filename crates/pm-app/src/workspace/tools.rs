//! Sketch mode, the Create menu and its dialogs, the parameters manager and the parts tree.
//! Spec: docs/sketch-ui.md. Everything here edits the source through `Request`s to the doc worker
//! (which calls the engine's `update_sketch`, `add_param`, ...); the UI never mutates the engine.
use super::*;
use crate::sketch::{SketchEditor, SketchEvent};
use gpui::ClickEvent;
use pm_core::{SketchDoc, SketchPlane};
use pm_engine::{NodeKind, TreeNode};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DialogKind {
    NewSketch,
    Extrude,
    Revolve,
    AddParam,
}

/// An open modal dialog and its inputs.
pub struct Dialog {
    pub kind: DialogKind,
    pub inputs: Vec<Entity<TextEditor>>,
    pub plane: usize,
    pub sketch: Option<String>,
    /// 0 new part, 1 join, 2 cut.
    pub mode: usize,
    pub target: Option<String>,
    pub make_param: bool,
    pub error: Option<String>,
    pub waiting: bool,
    _subs: Vec<Subscription>,
}

/// Workspace state owned by this module.
#[derive(Default)]
pub struct Tools {
    /// Sketch being edited (sketch mode is on while this is set).
    pub sketch: Option<String>,
    /// A sketch just appended to the source: enter it once the rebuild shows it.
    pub pending_sketch: Option<String>,
    pub sketch_error: Option<String>,
    pub dialog: Option<Dialog>,
    pub create_open: bool,
    /// Give the sketch editor keyboard focus on the next frame (set on entering sketch mode).
    pub focus_sketch: bool,
    /// Hidden instances, by key (`inst_key`).
    pub hidden: HashSet<String>,
    /// Collapsed assemblies, by key (`asm_key`).
    pub collapsed: HashSet<String>,
    /// Key of the row alt-click isolated.
    pub isolated: Option<String>,
    pub renaming: Option<(String, Entity<TextEditor>)>,
    /// Engine refusals shown under a param row (key = param name).
    pub op_errors: HashMap<String, String>,
    _rename_sub: Option<Subscription>,
}

const PLANES: [(&str, &str, SketchPlane); 3] = [
    ("XY", "ground plane: X right, Y up", SketchPlane::Xy),
    ("XZ", "front plane: X right, Z up", SketchPlane::Xz),
    ("YZ", "side plane: Y right, Z up", SketchPlane::Yz),
];
const MODES: [&str; 3] = ["New part", "Join", "Cut"];

fn plane_word(p: SketchPlane) -> &'static str {
    match p {
        SketchPlane::Xy => "xy",
        SketchPlane::Xz => "xz",
        SketchPlane::Yz => "yz",
    }
}

fn plane_label(p: SketchPlane) -> &'static str {
    match p {
        SketchPlane::Xy => "XY",
        SketchPlane::Xz => "XZ",
        SketchPlane::Yz => "YZ",
    }
}

fn inst_key(path: &[String], name: &str) -> String {
    format!("i:{}/{}", path.join("/"), name)
}

fn asm_key(path: &[String]) -> String {
    format!("a:{}", path.join("/"))
}

fn double_click(ev: &ClickEvent) -> bool {
    matches!(ev, ClickEvent::Mouse(m) if m.down.click_count >= 2)
}

/// First `base1`, `base2`, ... not found in the source or the extra names.
fn fresh_name(base: &str, source: &str, quoted: bool) -> String {
    (1..)
        .map(|n| format!("{base}{n}"))
        .find(|c| {
            let pat = if quoted { format!("\"{c}\"") } else { c.clone() };
            !source.contains(&pat)
        })
        .unwrap()
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && c.all(|c| c.is_alphanumeric() || c == '_')
}

/// One visible row of the parts tree.
struct Row {
    depth: usize,
    name: String,
    asm: bool,
    key: String,
    part: Option<usize>,
    def: String,
    /// Instance keys at or below this row.
    leaves: Vec<String>,
    open: bool,
}

fn leaves_of(n: &TreeNode, path: &mut Vec<String>, out: &mut Vec<String>) {
    match n.kind {
        NodeKind::Instance => out.push(inst_key(path, &n.name)),
        NodeKind::Assembly => {
            path.push(n.name.clone());
            for c in &n.children {
                leaves_of(c, path, out);
            }
            path.pop();
        }
    }
}

fn flatten(
    nodes: &[TreeNode],
    path: &mut Vec<String>,
    depth: usize,
    collapsed: &HashSet<String>,
    out: &mut Vec<Row>,
) {
    for n in nodes {
        let mut leaves = vec![];
        leaves_of(n, path, &mut leaves);
        match n.kind {
            NodeKind::Instance => out.push(Row {
                depth,
                name: n.name.clone(),
                asm: false,
                key: inst_key(path, &n.name),
                part: n.part,
                def: n.def.clone(),
                leaves,
                open: false,
            }),
            NodeKind::Assembly => {
                path.push(n.name.clone());
                let key = asm_key(path);
                let open = !collapsed.contains(&key);
                out.push(Row {
                    depth,
                    name: n.name.clone(),
                    asm: true,
                    key,
                    part: None,
                    def: String::new(),
                    leaves,
                    open,
                });
                if open {
                    flatten(&n.children, path, depth + 1, collapsed, out);
                }
                path.pop();
            }
        }
    }
}

fn field(label: &str, input: &Entity<TextEditor>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .text_size(px(11.))
                .text_color(Theme::text_muted())
                .child(label.to_string()),
        )
        .child(
            div()
                .rounded(px(4.))
                .bg(Theme::well())
                .border_1()
                .border_color(Theme::border_strong())
                .child(input.clone()),
        )
        .into_any_element()
}

fn choice(id: impl Into<SharedString>, text: &str, hint: &str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(24.))
        .px(px(8.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(Theme::text())
        .when(on, |d| d.bg(Theme::accent_soft()))
        .hover(|s| s.bg(Theme::hover()))
        .child(div().w(px(10.)).text_color(Theme::accent()).child(if on { "●" } else { "○" }))
        .child(text.to_string())
        .child(
            div()
                .text_size(px(11.))
                .text_color(Theme::text_faint())
                .child(hint.to_string()),
        )
}

/// Tallest the Parts tree grows before it scrolls (about ten rows).
pub(super) const PARTS_TREE_MAX_H: f32 = 270.;

impl Workspace {
    // ---- sketch mode -----------------------------------------------------------------------

    pub(super) fn sketch_doc(&self, name: &str) -> Option<&SketchDoc> {
        self.snap.sketches.iter().find(|s| s.name == name)
    }

    pub(super) fn enter_sketch(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(doc) = self.sketch_doc(name).cloned() else {
            self.push_log(LogLevel::Warn, format!("no sketch named {name}"));
            return;
        };
        self.tools.sketch = Some(name.to_string());
        self.tools.focus_sketch = true;
        self.tools.sketch_error = None;
        let params = self.param_values();
        self.sketch_ed.update(cx, |e, cx| {
            e.set_param_values(params, cx);
            e.set_doc(doc, cx);
            e.refit();
        });
        cx.notify();
    }

    /// Numeric params with their current values, for the sketch editor's expression fields.
    /// Bool and choice params have no number and are left out.
    pub(super) fn param_values(&self) -> Vec<(String, f64)> {
        self.snap
            .params
            .iter()
            .filter_map(|p| match &p.value {
                Value::Num(v) => Some((p.name.clone(), *v)),
                _ => None,
            })
            .collect()
    }

    pub(super) fn exit_sketch(&mut self, cx: &mut Context<Self>) {
        if self.tools.sketch.take().is_some() {
            self.tools.sketch_error = None;
            cx.notify();
        }
    }

    pub(super) fn on_sketch_event(&mut self, ev: &SketchEvent, cx: &mut Context<Self>) {
        match ev {
            SketchEvent::Changed(doc) => {
                self.flush_edit(cx);
                self.busy = true;
                self.doc.send(Request::UpdateSketch(doc.clone()));
            }
            SketchEvent::Finished => self.exit_sketch(cx),
        }
        cx.notify();
    }

    /// Called after every snapshot: finish a pending "new sketch", keep the editor in step.
    pub(super) fn tools_after_snapshot(&mut self, cx: &mut Context<Self>) {
        if let Some(name) = self.tools.pending_sketch.clone()
            && self.sketch_doc(&name).is_some()
        {
            self.tools.pending_sketch = None;
            self.enter_sketch(&name, cx);
        }
        if let Some(name) = self.tools.sketch.clone() {
            match self.sketch_doc(&name).cloned() {
                Some(doc) => {
                    let params = self.param_values();
                    self.sketch_ed.update(cx, |e, cx| {
                        e.set_param_values(params, cx);
                        e.set_doc(doc, cx);
                    });
                }
                None => {
                    self.push_log(
                        LogLevel::Warn,
                        format!("sketch {name} is no longer in the source; left sketch mode"),
                    );
                    self.exit_sketch(cx);
                }
            }
        }
        // Forget hide/collapse state of rows that no longer exist.
        let mut rows = vec![];
        flatten(&self.snap.summary.tree, &mut vec![], 0, &HashSet::new(), &mut rows);
        let live: HashSet<&String> = rows.iter().flat_map(|r| r.leaves.iter().chain([&r.key])).collect();
        self.tools.hidden.retain(|k| live.contains(k));
        self.tools.collapsed.retain(|k| live.contains(k));
        if self.tools.isolated.as_ref().is_some_and(|k| !live.contains(k)) {
            self.tools.isolated = None;
        }
    }

    /// A rebuild settled with a "new sketch" still missing: the code did not make one.
    pub(super) fn tools_after_build(&mut self) {
        if let Some(name) = self.tools.pending_sketch.clone()
            && self.sketch_doc(&name).is_none()
            && self.snap.source.contains(&name)
        {
            self.tools.pending_sketch = None;
            self.push_log(
                LogLevel::Error,
                format!("the new sketch {name} did not build; see Problems"),
            );
        }
    }

    pub(super) fn on_op_done(&mut self, key: &str, err: Option<String>, cx: &mut Context<Self>) {
        match key {
            "sketch" => {
                self.tools.sketch_error = err.clone();
            }
            "add-param" => {
                if let Some(d) = self.tools.dialog.as_mut()
                    && d.kind == DialogKind::AddParam
                {
                    d.waiting = false;
                    d.error = err.clone();
                    if err.is_none() {
                        self.tools.dialog = None;
                    }
                }
            }
            "wrap" => {}
            k => {
                if let Some(n) = k.strip_prefix("param:") {
                    match &err {
                        Some(e) => {
                            self.tools.op_errors.insert(n.to_string(), e.clone());
                        }
                        None => {
                            self.tools.op_errors.remove(n);
                            if self.tools.renaming.as_ref().is_some_and(|(o, _)| o == n) {
                                self.tools.renaming = None;
                            }
                        }
                    }
                }
            }
        }
        if let Some(e) = err {
            self.push_log(LogLevel::Error, e);
        }
        cx.notify();
    }

    // ---- parts tree: visibility ------------------------------------------------------------

    pub(super) fn hidden_parts(&self) -> HashSet<usize> {
        let mut rows = vec![];
        flatten(&self.snap.summary.tree, &mut vec![], 0, &HashSet::new(), &mut rows);
        rows.iter()
            .filter(|r| !r.asm && self.tools.hidden.contains(&r.key))
            .filter_map(|r| r.part)
            .collect()
    }

    /// Send the meshes minus hidden instances to the viewport.
    pub(super) fn push_meshes(&mut self, cx: &mut Context<Self>) {
        let hide = self.hidden_parts();
        let meshes = if hide.is_empty() {
            self.snap.meshes.clone()
        } else {
            Arc::new(
                self.snap
                    .meshes
                    .iter()
                    .filter(|m| !hide.contains(&m.part))
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        };
        let rev = self.snap.revision;
        self.viewport.update(cx, |v, cx| v.set_meshes(meshes, rev, cx));
        if self.selected_part.is_some_and(|p| hide.contains(&p)) {
            self.select_part(None, cx);
        }
    }

    pub(super) fn toggle_hidden(&mut self, leaves: &[String], cx: &mut Context<Self>) {
        let any_visible = leaves.iter().any(|k| !self.tools.hidden.contains(k));
        for k in leaves {
            if any_visible {
                self.tools.hidden.insert(k.clone());
            } else {
                self.tools.hidden.remove(k);
            }
        }
        self.tools.isolated = None;
        self.push_meshes(cx);
        cx.notify();
    }

    /// Show only this row's instances; again to show everything.
    pub(super) fn isolate(&mut self, key: &str, leaves: &[String], cx: &mut Context<Self>) {
        if self.tools.isolated.as_deref() == Some(key) {
            self.tools.hidden.clear();
            self.tools.isolated = None;
        } else {
            let mut rows = vec![];
            flatten(&self.snap.summary.tree, &mut vec![], 0, &HashSet::new(), &mut rows);
            self.tools.hidden = rows
                .iter()
                .filter(|r| !r.asm && !leaves.contains(&r.key))
                .map(|r| r.key.clone())
                .collect();
            self.tools.isolated = Some(key.to_string());
        }
        self.push_meshes(cx);
        cx.notify();
    }

    /// Key and instance keys of the first assembly row (for the self-test).
    pub(super) fn first_assembly(&self) -> Option<(String, Vec<String>)> {
        let mut rows = vec![];
        flatten(&self.snap.summary.tree, &mut vec![], 0, &HashSet::new(), &mut rows);
        rows.into_iter().find(|r| r.asm).map(|r| (r.key, r.leaves))
    }

    /// Open the assemblies above a part (selected in the viewport) so its row is visible.
    pub(super) fn reveal_part(&mut self, part: usize) {
        let Some(s) = self.snap.summary.parts.get(part) else {
            return;
        };
        for i in 1..=s.path.len() {
            self.tools.collapsed.remove(&asm_key(&s.path[..i]));
        }
    }

    // ---- side panel sections ---------------------------------------------------------------

    pub(super) fn render_parts_tree(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = vec![];
        flatten(
            &self.snap.summary.tree,
            &mut vec![],
            0,
            &self.tools.collapsed,
            &mut rows,
        );
        let mut list = div().flex().flex_col().pb(px(6.));
        if rows.is_empty() {
            return list
                .child(empty_note(if self.busy {
                    "Building…"
                } else {
                    "No parts. Add `part \"name\" = …` to the code."
                }))
                .into_any_element();
        }
        for (ri, r) in rows.into_iter().enumerate() {
            let sel = r.part.is_some() && self.selected_part == r.part;
            let hidden = if r.asm {
                !r.leaves.is_empty() && r.leaves.iter().all(|k| self.tools.hidden.contains(k))
            } else {
                self.tools.hidden.contains(&r.key)
            };
            let isolated = self.tools.isolated.as_deref() == Some(r.key.as_str());
            let color = r
                .part
                .and_then(|i| self.snap.parts.get(i))
                .map(|p| {
                    let [cr, cg, cb, _] = p.color;
                    gpui::Rgba { r: srgb(cr), g: srgb(cg), b: srgb(cb), a: 1.0 }
                });
            let info = if r.asm {
                format!("{} instance{}", r.leaves.len(), if r.leaves.len() == 1 { "" } else { "s" })
            } else if !r.def.is_empty() && r.def != r.name {
                r.def.clone()
            } else {
                String::new()
            };
            let (key, leaves, part, asm) = (r.key.clone(), r.leaves.clone(), r.part, r.asm);
            let (k2, l2) = (r.key.clone(), r.leaves.clone());
            let eye = div()
                .id(SharedString::from(format!("eye-{ri}")))
                .flex_none()
                .w(px(18.))
                .text_size(px(12.))
                .text_color(if hidden { Theme::text_faint() } else { Theme::text_muted() })
                .cursor_pointer()
                .hover(|s| s.text_color(Theme::text()))
                .child(if hidden { "○" } else { "●" })
                .on_click(cx.listener(move |w, _, _, cx| {
                    w.toggle_hidden(&l2, cx);
                    cx.stop_propagation();
                }));
            list = list.child(
                div()
                    .id(SharedString::from(format!("part-{ri}")))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(26.))
                    .pl(px(8. + 14. * r.depth as f32))
                    .pr(px(10.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(if hidden { Theme::text_faint() } else { Theme::text() })
                    .when(sel, |d| d.bg(Theme::accent_soft()))
                    .when(isolated, |d| d.border_l_2().border_color(Theme::accent()))
                    .hover(|s| s.bg(Theme::hover()))
                    .on_click(cx.listener(move |w, ev: &ClickEvent, _, cx| {
                        if ev.modifiers().alt {
                            w.isolate(&k2, &leaves, cx);
                        } else if asm {
                            if !w.tools.collapsed.remove(&key) {
                                w.tools.collapsed.insert(key.clone());
                            }
                            cx.notify();
                        } else if let Some(i) = part {
                            let next = if w.selected_part == Some(i) { None } else { Some(i) };
                            w.select_part(next, cx);
                        }
                    }))
                    .child(eye)
                    .child(
                        div()
                            .flex_none()
                            .w(px(10.))
                            .text_size(px(10.))
                            .text_color(Theme::text_muted())
                            .child(if !r.asm {
                                ""
                            } else if r.open {
                                "▾"
                            } else {
                                "▸"
                            }),
                    )
                    .when_some(color, |d, c| {
                        d.child(
                            div()
                                .flex_none()
                                .size(px(10.))
                                .rounded(px(2.))
                                .bg(c)
                                .border_1()
                                .border_color(Theme::border_strong()),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .when(r.asm, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(r.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(px(10.))
                            .text_color(Theme::text_faint())
                            .child(info),
                    ),
            );
        }
        // Capped: a big assembly's tree scrolls inside its own box instead of pushing Sketches and
        // Parameters off the panel.
        div()
            .id("parts-tree-scroll")
            .max_h(px(PARTS_TREE_MAX_H))
            .overflow_y_scroll()
            .child(list)
            .into_any_element()
    }

    pub(super) fn render_sketches_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col().pb(px(6.));
        if self.snap.sketches.is_empty() {
            list = list.child(empty_note("No sketches. Create > New sketch."));
        }
        let editing = self.tools.sketch.clone();
        for (i, s) in self.snap.sketches.iter().enumerate() {
            let name = s.name.clone();
            let dof = s.solved.dof;
            let status = if !s.solved.converged {
                ("solve failed".to_string(), Theme::error())
            } else if s.points.is_empty() {
                ("empty".to_string(), Theme::text_faint())
            } else if dof == 0 {
                ("constrained".to_string(), Theme::text_muted())
            } else {
                (format!("{dof} dof"), Theme::accent())
            };
            let n2 = name.clone();
            let n3 = name.clone();
            let on = editing.as_deref() == Some(name.as_str());
            list = list.child(
                div()
                    .id(SharedString::from(format!("sketch-{i}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(26.))
                    .px(px(12.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(Theme::text())
                    .when(on, |d| d.bg(Theme::accent_soft()))
                    .hover(|s| s.bg(Theme::hover()))
                    .on_click(cx.listener(move |w, ev: &ClickEvent, _, cx| {
                        if double_click(ev) {
                            w.enter_sketch(&n2, cx);
                        }
                    }))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(name))
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(px(10.))
                            .text_color(Theme::text_faint())
                            .child(format!("{} {}", plane_label(s.plane), s.offset)),
                    )
                    .child(div().text_size(px(10.)).text_color(status.1).child(status.0))
                    .child(
                        icon_button(SharedString::from(format!("sketch-edit-{i}")), "✎", false)
                            .size(px(20.))
                            .on_click(cx.listener(move |w, _, _, cx| {
                                w.enter_sketch(&n3, cx);
                                cx.stop_propagation();
                            })),
                    ),
            );
        }
        list.into_any_element()
    }

    pub(super) fn render_params_header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(26.))
            .pl(px(10.))
            .pr(px(6.))
            .text_size(px(11.))
            .text_color(Theme::text_muted())
            .child("PARAMETERS")
            .child(
                icon_button("param-add", "+", false).on_click(cx.listener(|w, _, win, cx| {
                    w.open_dialog(DialogKind::AddParam, win, cx);
                })),
            )
            .into_any_element()
    }

    /// Name label (or the rename box), rename and delete buttons for a param row, and the engine's
    /// refusal below it.
    pub(super) fn param_chrome(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let renaming = self
            .tools
            .renaming
            .as_ref()
            .filter(|(o, _)| o == name)
            .map(|(_, e)| e.clone());
        let (n1, n2) = (name.to_string(), name.to_string());
        let head: AnyElement = match renaming {
            Some(ed) => div()
                .flex_1()
                .rounded(px(4.))
                .bg(Theme::well())
                .border_1()
                .border_color(Theme::accent())
                .child(ed)
                .into_any_element(),
            None => div()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(Theme::text())
                        .mr(px(4.))
                        .child(name.to_string()),
                )
                .child(
                    icon_button(SharedString::from(format!("param-rename-{name}")), "✎", false)
                        .size(px(18.))
                        .text_size(px(11.))
                        .on_click(cx.listener(move |w, _, win, cx| w.start_rename(&n1, win, cx))),
                )
                .child(
                    icon_button(SharedString::from(format!("param-delete-{name}")), "×", false)
                        .size(px(18.))
                        .on_click(cx.listener(move |w, _, _, cx| {
                            w.flush_edit(cx);
                            w.tools.op_errors.remove(&n2);
                            w.busy = true;
                            w.doc.send(Request::RemoveParam(n2.clone()));
                            cx.notify();
                        })),
                )
                .into_any_element(),
        };
        let err = self.tools.op_errors.get(name).cloned().map(|e| {
            let n = name.to_string();
            div()
                .id(SharedString::from(format!("param-err-{name}")))
                .px(px(6.))
                .py(px(3.))
                .rounded(px(4.))
                .bg(Theme::well())
                .border_1()
                .border_color(Theme::error())
                .text_size(px(11.))
                .text_color(Theme::error())
                .cursor_pointer()
                .child(e)
                .on_click(cx.listener(move |w, _, _, cx| {
                    w.tools.op_errors.remove(&n);
                    cx.notify();
                }))
                .into_any_element()
        });
        (head, err)
    }

    fn start_rename(&mut self, name: &str, win: &mut Window, cx: &mut Context<Self>) {
        let ed = cx.new(|cx| {
            let mut t = TextEditor::new(EditorOpts::single_line(), "", cx);
            t.set_text(name.to_string(), cx);
            t
        });
        let old = name.to_string();
        self.tools._rename_sub = Some(cx.subscribe(&ed, move |w: &mut Self, ed, ev: &EditorEvent, cx| {
            match ev {
                EditorEvent::Submit => {
                    let new = ed.read(cx).text().trim().to_string();
                    if new == old {
                        w.tools.renaming = None;
                    } else if !is_ident(&new) {
                        w.tools.op_errors.insert(old.clone(), format!("'{new}' is not a valid name"));
                    } else {
                        w.flush_edit(cx);
                        w.tools.op_errors.remove(&old);
                        w.busy = true;
                        w.doc.send(Request::RenameParam(old.clone(), new));
                    }
                    cx.notify();
                }
                EditorEvent::Cancel => {
                    w.tools.renaming = None;
                    cx.notify();
                }
                _ => {}
            }
        }));
        win.focus(&ed.focus_handle(cx), cx);
        self.tools.op_errors.remove(name);
        self.tools.renaming = Some((name.to_string(), ed));
        cx.notify();
    }

    // ---- Create menu -----------------------------------------------------------------------

    pub(super) fn render_create_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.tools.create_open;
        let items = [
            ("New sketch", DialogKind::NewSketch, "plane + offset"),
            ("Extrude", DialogKind::Extrude, "sketch to solid"),
            ("Revolve", DialogKind::Revolve, "sketch around its axis"),
        ];
        div()
            .relative()
            .child(button("tb-create", "Create ▾").on_click(cx.listener(|w, _, _, cx| {
                w.tools.create_open = !w.tools.create_open;
                cx.notify();
            })))
            .when(open, |d| {
                d.child(
                    gpui::deferred(
                        gpui::anchored().snap_to_window_with_margin(px(8.)).child(
                            div()
                                .id("create-menu")
                                .mt(px(3.))
                                .min_w(px(200.))
                                .py(px(4.))
                                .rounded(px(4.))
                                .bg(Theme::raised())
                                .border_1()
                                .border_color(Theme::border_strong())
                                .shadow_lg()
                                .on_mouse_down_out(cx.listener(|w, _, _, cx| {
                                    w.tools.create_open = false;
                                    cx.notify();
                                }))
                                .children(items.into_iter().map(|(label, kind, hint)| {
                                    div()
                                        .id(SharedString::from(format!("create-{label}")))
                                        .flex()
                                        .justify_between()
                                        .gap(px(16.))
                                        .px(px(10.))
                                        .py(px(4.))
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Theme::hover()))
                                        .on_click(cx.listener(move |w, _, win, cx| {
                                            w.tools.create_open = false;
                                            w.open_dialog(kind, win, cx);
                                        }))
                                        .child(div().text_color(Theme::text()).child(label))
                                        .child(div().text_color(Theme::text_faint()).child(hint))
                                })),
                        ),
                    )
                    .priority(2),
                )
            })
            .into_any_element()
    }

    // ---- dialogs ---------------------------------------------------------------------------

    pub(super) fn open_dialog(&mut self, kind: DialogKind, win: &mut Window, cx: &mut Context<Self>) {
        self.flush_edit(cx);
        let (n, init): (usize, &[&str]) = match kind {
            DialogKind::NewSketch => (1, &["0"]),
            DialogKind::Extrude => (1, &["10"]),
            DialogKind::Revolve => (1, &["360"]),
            DialogKind::AddParam => (6, &["", "10"]),
        };
        let mut inputs = vec![];
        let mut subs = vec![];
        for i in 0..n {
            let txt = init.get(i).copied().unwrap_or("").to_string();
            let e = cx.new(|cx| {
                let mut t = TextEditor::new(EditorOpts::single_line(), "", cx);
                t.set_text(txt, cx);
                t
            });
            subs.push(cx.subscribe(&e, |w: &mut Self, _, ev: &EditorEvent, cx| match ev {
                EditorEvent::Submit => w.submit_dialog(cx),
                EditorEvent::Cancel => w.close_dialog(cx),
                _ => {}
            }));
            inputs.push(e);
        }
        let sketch = self
            .tools
            .sketch
            .clone()
            .or_else(|| {
                // Newest sketch that already makes a closed profile, else the newest.
                let sk = &self.snap.sketches;
                sk.iter().rev().find(|s| s.solved.closed).or(sk.last()).map(|s| s.name.clone())
            });
        let target = self.top_level_parts().first().cloned();
        win.focus(&inputs[0].focus_handle(cx), cx);
        self.tools.dialog = Some(Dialog {
            kind,
            inputs,
            plane: 0,
            sketch,
            mode: 0,
            target,
            make_param: false,
            error: None,
            waiting: false,
            _subs: subs,
        });
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.tools.dialog = None;
        cx.notify();
    }

    fn top_level_parts(&self) -> Vec<String> {
        self.snap
            .summary
            .parts
            .iter()
            .filter(|p| p.path.is_empty())
            .map(|p| p.name.clone())
            .collect()
    }

    pub(super) fn submit_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.tools.dialog.as_ref() else {
            return;
        };
        if d.waiting {
            return;
        }
        let kind = d.kind;
        let txt: Vec<String> = d.inputs.iter().map(|i| i.read(cx).text().trim().to_string()).collect();
        let (plane, sketch, mode, target, make_param) =
            (d.plane, d.sketch.clone(), d.mode, d.target.clone(), d.make_param);
        let fail = |w: &mut Self, msg: String, cx: &mut Context<Self>| {
            if let Some(d) = w.tools.dialog.as_mut() {
                d.error = Some(msg);
            }
            cx.notify();
        };
        let src = self.snap.source.clone();
        match kind {
            DialogKind::NewSketch => {
                let name = fresh_name("sketch", &src, false);
                let offset = if txt[0].is_empty() { "0".to_string() } else { txt[0].clone() };
                let at = if offset == "0" {
                    String::new()
                } else {
                    format!(" offset {offset}")
                };
                let code = format!("\nlet {name} = sketch on {}{at} {{ }}\n", plane_word(PLANES[plane].2));
                self.tools.pending_sketch = Some(name);
                self.busy = true;
                self.doc.send(Request::Append(code));
                self.tools.dialog = None;
            }
            DialogKind::Extrude | DialogKind::Revolve => {
                let ext = kind == DialogKind::Extrude;
                let Some(sketch) = sketch else {
                    return fail(self, "Pick a sketch (Create > New sketch first).".into(), cx);
                };
                let amount = txt[0].clone();
                if amount.is_empty() {
                    return fail(self, "Enter a number or an expression.".into(), cx);
                }
                if mode > 0 && target.is_none() {
                    return fail(self, "Pick the part to join or cut.".into(), cx);
                }
                let part = fresh_name(if ext { "extrude" } else { "revolve" }, &src, true);
                let mut amt = amount.clone();
                if make_param {
                    let Ok(v) = amount.parse::<f64>() else {
                        return fail(self, "Make parameter needs a plain number.".into(), cx);
                    };
                    let pname = format!("{part}_{}", if ext { "dist" } else { "angle" });
                    self.doc.send(Request::AddParam {
                        name: pname.clone(),
                        value: Value::Num(v),
                        kind: ParamKind::Number { min: None, max: None, step: None },
                        doc: if ext { "Extrude distance" } else { "Revolve angle" }.into(),
                    });
                    amt = pname;
                }
                let tool = if ext {
                    format!("{sketch} |> extrude({amt})")
                } else {
                    format!("{sketch} |> revolve({amt})")
                };
                match (mode, target) {
                    (0, _) => self.doc.send(Request::Append(format!("\npart \"{part}\" = {tool}\n"))),
                    (m, Some(t)) => self.doc.send(Request::WrapPart {
                        part: t,
                        op: if m == 1 { '+' } else { '-' },
                        tool,
                        needs: sketch.clone(),
                    }),
                    _ => {}
                }
                self.busy = true;
                self.tools.dialog = None;
            }
            DialogKind::AddParam => {
                let name = txt[0].clone();
                if !is_ident(&name) {
                    return fail(self, "Name must be letters, digits and _, not starting with a digit.".into(), cx);
                }
                let Ok(value) = txt[1].parse::<f64>() else {
                    return fail(self, "Value must be a number.".into(), cx);
                };
                let opt = |s: &String| -> Result<Option<f64>, ()> {
                    if s.is_empty() { Ok(None) } else { s.parse().map(Some).map_err(|_| ()) }
                };
                let (Ok(min), Ok(max), Ok(step)) = (opt(&txt[2]), opt(&txt[3]), opt(&txt[4])) else {
                    return fail(self, "Min, max and step must be numbers (or empty).".into(), cx);
                };
                if let (Some(a), Some(b)) = (min, max)
                    && a >= b
                {
                    return fail(self, "Min must be below max.".into(), cx);
                }
                if let Some(d) = self.tools.dialog.as_mut() {
                    d.waiting = true;
                    d.error = None;
                }
                self.busy = true;
                self.doc.send(Request::AddParam {
                    name,
                    value: Value::Num(value),
                    kind: ParamKind::Number { min, max, step },
                    doc: txt[5].clone(),
                });
            }
        }
        cx.notify();
    }

    pub(super) fn render_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.tools.dialog.as_ref()?;
        let title = match d.kind {
            DialogKind::NewSketch => "New sketch",
            DialogKind::Extrude => "Extrude",
            DialogKind::Revolve => "Revolve",
            DialogKind::AddParam => "Add parameter",
        };
        let mut body = div().flex().flex_col().gap(px(10.));
        match d.kind {
            DialogKind::NewSketch => {
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(11.)).text_color(Theme::text_muted()).child("Plane"))
                        .children(PLANES.iter().enumerate().map(|(i, (n, hint, _))| {
                            choice(format!("plane-{n}"), n, hint, d.plane == i).on_click(
                                cx.listener(move |w, _, _, cx| {
                                    if let Some(d) = w.tools.dialog.as_mut() {
                                        d.plane = i;
                                    }
                                    cx.notify();
                                }),
                            )
                        })),
                );
                body = body.child(field("Offset along the plane normal (number or expression)", &d.inputs[0]));
            }
            DialogKind::Extrude | DialogKind::Revolve => {
                let ext = d.kind == DialogKind::Extrude;
                let mut sk = div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(11.)).text_color(Theme::text_muted()).child("Sketch"));
                if self.snap.sketches.is_empty() {
                    sk = sk.child(empty_note("No sketches yet. Use Create > New sketch."));
                }
                for (i, s) in self.snap.sketches.iter().enumerate() {
                    let n = s.name.clone();
                    let on = d.sketch.as_deref() == Some(s.name.as_str());
                    sk = sk.child(
                        choice(format!("pick-sketch-{i}"), &s.name, &format!("{} {}", plane_label(s.plane), s.offset), on)
                            .on_click(cx.listener(move |w, _, _, cx| {
                                if let Some(d) = w.tools.dialog.as_mut() {
                                    d.sketch = Some(n.clone());
                                }
                                cx.notify();
                            })),
                    );
                }
                body = body.child(sk);
                body = body.child(field(
                    if ext {
                        "Distance (number or expression; negative goes the other way)"
                    } else {
                        "Angle in degrees (number or expression)"
                    },
                    &d.inputs[0],
                ));
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(toggle("make-param", d.make_param).on_click(cx.listener(|w, _, _, cx| {
                            if let Some(d) = w.tools.dialog.as_mut() {
                                d.make_param = !d.make_param;
                            }
                            cx.notify();
                        })))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(Theme::text())
                                .child("Make parameter"),
                        ),
                );
                body = body.child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .children(MODES.iter().enumerate().map(|(i, m)| {
                            choice(format!("mode-{i}"), m, "", d.mode == i).on_click(cx.listener(
                                move |w, _, _, cx| {
                                    if let Some(d) = w.tools.dialog.as_mut() {
                                        d.mode = i;
                                    }
                                    cx.notify();
                                },
                            ))
                        })),
                );
                if d.mode > 0 {
                    let parts = self.top_level_parts();
                    let mut tl = div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(11.)).text_color(Theme::text_muted()).child(
                            if d.mode == 1 { "Join to part" } else { "Cut from part" },
                        ));
                    if parts.is_empty() {
                        tl = tl.child(empty_note("No parts to modify."));
                    }
                    for (i, p) in parts.into_iter().enumerate() {
                        let on = d.target.as_deref() == Some(p.as_str());
                        let p2 = p.clone();
                        tl = tl.child(choice(format!("target-{i}"), &p, "", on).on_click(cx.listener(
                            move |w, _, _, cx| {
                                if let Some(d) = w.tools.dialog.as_mut() {
                                    d.target = Some(p2.clone());
                                }
                                cx.notify();
                            },
                        )));
                    }
                    body = body.child(tl);
                }
            }
            DialogKind::AddParam => {
                body = body
                    .child(field("Name", &d.inputs[0]))
                    .child(field("Value", &d.inputs[1]))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_1().child(field("Min (optional)", &d.inputs[2])))
                            .child(div().flex_1().child(field("Max (optional)", &d.inputs[3])))
                            .child(div().flex_1().child(field("Step (optional)", &d.inputs[4]))),
                    )
                    .child(field("Description (optional)", &d.inputs[5]));
            }
        }
        if let Some(e) = &d.error {
            body = body.child(
                div()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(Theme::error())
                    .text_size(px(11.))
                    .text_color(Theme::error())
                    .child(e.clone()),
            );
        }
        let ok_label = match d.kind {
            DialogKind::NewSketch => "Create",
            DialogKind::Extrude => "Extrude",
            DialogKind::Revolve => "Revolve",
            DialogKind::AddParam => "Add",
        };
        let card = div()
            .id("dialog-card")
            .w(px(380.))
            .max_h(px(620.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .rounded(px(8.))
            .bg(Theme::panel())
            .border_1()
            .border_color(Theme::border_strong())
            .shadow_lg()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(Theme::text())
                    .child(title),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("dialog-cancel", "Cancel").on_click(cx.listener(|w, _, _, cx| w.close_dialog(cx))))
                    .child(
                        primary_button("dialog-ok", ok_label)
                            .on_click(cx.listener(|w, _, _, cx| w.submit_dialog(cx))),
                    ),
            );
        Some(
            div()
                .id("dialog-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000088))
                .occlude()
                .child(card)
                .into_any_element(),
        )
    }

    // ---- centre area in sketch mode --------------------------------------------------------

    pub(super) fn render_sketch_area(&mut self, _cx: &mut Context<Self>) -> AnyElement {
        // The editor draws its own toolbar (with Finish sketch); only engine refusals are added.
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.sketch_ed.clone()))
            .when_some(self.tools.sketch_error.clone(), |d, e| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(10.))
                        .py(px(4.))
                        .border_t_1()
                        .border_color(Theme::error())
                        .bg(Theme::bar())
                        .text_size(px(11.))
                        .text_color(Theme::error())
                        .child(e),
                )
            })
            .into_any_element()
    }

    pub(super) fn new_sketch_editor(window: &mut Window, cx: &mut Context<Self>) -> (Entity<SketchEditor>, Subscription) {
        let ed = cx.new(|cx| SketchEditor::new(window, cx));
        let sub = cx.subscribe(&ed, |w: &mut Self, _, ev: &SketchEvent, cx| w.on_sketch_event(ev, cx));
        (ed, sub)
    }
}
