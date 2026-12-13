//! The main window: tool bar, side panel (parts + params), viewport, chat, bottom drawer (Code,
//! Problems, Drawings, Console) and status bar. Owns the document bridge.
use crate::chat::ChatPanel;
use crate::doc::{self, DocMsg, DocWorker, LogLevel, Request, Snapshot};
use crate::editor::{EditorEvent, EditorOpts, TextEditor};
use crate::settings;
use crate::theme::{Theme, ThemeMode};
use crate::sketch::SketchEditor;
use crate::viewport::{Viewport, ViewportEvent};
use crate::widgets::{
    self, ProbeExt, Seg, button, empty_note, ghost_button, icon, icon_button, menu, menu_button, menu_item,
    popup, primary_button, section_header, segmented, select, slider, splitter, tabs, toggle,
};
use futures::StreamExt;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, Entity, FocusHandle, Focusable,
    KeyBinding, MouseButton, MouseMoveEvent, MouseUpEvent, PathPromptOptions, Pixels, RenderImage,
    SharedString, Subscription, Task, Window, actions, canvas, div, prelude::*, px,
};
use pm_core::{ParamKind, Severity, Value};
use pm_engine::{ExportFormat, SharedEngine, ViewPreset};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

pub mod selftest;
mod motion;
mod drawing;
mod tools;
use std::time::{Duration, Instant};

actions!(
    paramod,
    [
        NewFile,
        OpenFile,
        SaveFile,
        SaveAs,
        ExportStep,
        ExportStl,
        ExportPdf,
        ExportSvg,
        ExportPng,
        ToggleSidePanel,
        ToggleChat,
        ToggleDrawer,
        FocusCode,
        FocusNext,
        FocusPrev,
        Quit
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-n", NewFile, None),
        KeyBinding::new("cmd-o", OpenFile, None),
        KeyBinding::new("cmd-s", SaveFile, None),
        KeyBinding::new("cmd-shift-s", SaveAs, None),
        KeyBinding::new("cmd-e", ExportStep, None),
        KeyBinding::new("cmd-b", ToggleSidePanel, None),
        KeyBinding::new("cmd-j", ToggleDrawer, None),
        KeyBinding::new("cmd-l", ToggleChat, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("ctrl-n", NewFile, None),
        KeyBinding::new("ctrl-o", OpenFile, None),
        KeyBinding::new("ctrl-s", SaveFile, None),
        KeyBinding::new("ctrl-shift-s", SaveAs, None),
        // Keyboard focus walks the controls (each shows its focus ring); the code editor and the
        // sketch canvas keep their own Tab.
        KeyBinding::new("tab", FocusNext, Some("Workspace && !SketchEditor")),
        KeyBinding::new("shift-tab", FocusPrev, Some("Workspace && !SketchEditor")),
    ]);
}

pub fn app_menus() -> Vec<gpui::Menu> {
    use gpui::{Menu, MenuItem};
    vec![
        Menu::new("paramod").items([MenuItem::action("Quit paramod", Quit)]),
        Menu::new("File").items([
            MenuItem::action("New", NewFile),
            MenuItem::action("Open…", OpenFile),
            MenuItem::separator(),
            MenuItem::action("Save", SaveFile),
            MenuItem::action("Save As…", SaveAs),
            MenuItem::separator(),
            MenuItem::submenu(Menu::new("Export").items([
                MenuItem::action("STEP…", ExportStep),
                MenuItem::action("STL…", ExportStl),
                MenuItem::action("PDF drawings…", ExportPdf),
                MenuItem::action("SVG drawings…", ExportSvg),
                MenuItem::action("PNG image…", ExportPng),
            ])),
        ]),
        Menu::new("View").items([
            MenuItem::action("Side Panel", ToggleSidePanel),
            MenuItem::action("Bottom Drawer", ToggleDrawer),
            MenuItem::action("Assistant", ToggleChat),
        ]),
    ]
}

const EXPORTS: [(ExportFormat, &str); 5] = [
    (ExportFormat::Step, "STEP"),
    (ExportFormat::Stl, "STL"),
    (ExportFormat::Pdf, "PDF"),
    (ExportFormat::Svg, "SVG"),
    (ExportFormat::Png, "PNG"),
];

const DRAWER_TABS: [&str; 5] = ["Code", "Problems", "Drawings", "Console", "Motion"];

#[derive(Clone, Debug)]
enum Drag {
    Left { x0: f32, w0: f32 },
    Right { x0: f32, w0: f32 },
    Drawer { y0: f32, h0: f32 },
    Slider(String),
    /// The Motion tab's scrub bar.
    Scrub,
    /// A joint slider in the Motion tab (index into the mechanism's joints).
    Joint(usize),
}

/// One rasterised drawing sheet shown in the Drawings tab.
struct SheetPreview {
    name: String,
    page: usize,
    drawing: Arc<pm_sheet::manual::Drawing>,
    label: String,
    image: Arc<RenderImage>,
    aspect: f32,
}

/// Drawing sheet previews, re-rendered in the background when the model revision changes.
#[derive(Default)]
struct Sheets {
    rev: Option<u64>,
    loading: bool,
    items: Vec<SheetPreview>,
    /// Replaced images, released from the GPU atlas on the next frame.
    retired: Vec<Arc<RenderImage>>,
    error: Option<String>,
}

struct LogLine {
    level: LogLevel,
    at: f32,
    text: String,
}

pub struct Workspace {
    engine: SharedEngine,
    doc: DocWorker,
    snap: Snapshot,
    busy: bool,
    saved_source: String,
    started: Instant,
    focus: FocusHandle,

    editor: Entity<TextEditor>,
    viewport: Entity<Viewport>,
    sketch_ed: Entity<SketchEditor>,
    tools: tools::Tools,
    motion: motion::MotionUi,
    chat: Entity<ChatPanel>,
    pending_edit: bool,
    /// Source sent to the engine whose rebuild has not finished.
    inflight: Option<String>,
    edit_task: Option<Task<()>>,

    left_w: f32,
    right_w: f32,
    drawer_h: f32,
    left_open: bool,
    right_open: bool,
    drawer_open: bool,
    drawer_tab: usize,
    /// The next snapshot is a different document: frame it in the viewport.
    refit: bool,
    /// The sheet drawings without a `sheet` line use (settings.toml `sheet_size`).
    sheet_size: pm_core::SheetSize,
    drag: Option<Drag>,

    param_drafts: HashMap<String, Value>,
    param_inputs: HashMap<String, Entity<TextEditor>>,
    slider_bounds: HashMap<String, Rc<Cell<Bounds<Pixels>>>>,
    open_select: Option<String>,
    export_open: bool,
    examples_open: bool,
    sheets: Sheets,
    drafting: drawing::State,
    /// Drawings tab: size each sheet to the drawer height instead of its width.
    sheet_fit_height: bool,
    selected_part: Option<usize>,

    mcp_url: Result<String, String>,
    _mcp: Option<pm_mcp::HttpServer>,
    log: Vec<LogLine>,
    title: String,
    _subs: Vec<Subscription>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Workspace {
    pub fn new(engine: SharedEngine, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<DocMsg>();
        let sheet_size = doc::lock(&engine).default_sheet();
        let doc = DocWorker::start(engine.clone(), tx);
        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.next().await {
                if this.update(cx, |w, cx| w.on_doc_msg(msg, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let editor = cx.new(|cx| TextEditor::new(EditorOpts::code(), "", cx));
        let viewport = cx.new(|cx| Viewport::new(window, cx));
        let chat = cx.new(|cx| ChatPanel::new(engine.clone(), window, cx));
        let (sketch_ed, sketch_sub) = Self::new_sketch_editor(window, cx);
        let mut subs = vec![sketch_sub];
        Theme::set_os_appearance(window.appearance());
        subs.push(cx.observe_window_appearance(window, |w: &mut Self, window, cx| {
            // Only matters in `System` mode, but the 3D view re-renders either way.
            Theme::set_os_appearance(window.appearance());
            w.viewport.update(cx, |v, cx| v.theme_changed(cx));
            cx.notify();
        }));
        subs.push(
            cx.subscribe(&editor, |w: &mut Self, _, ev: &EditorEvent, cx| {
                if let EditorEvent::Changed = ev {
                    w.on_code_edited(cx);
                }
            }),
        );
        subs.push(
            cx.subscribe(&viewport, |w: &mut Self, _, ev: &ViewportEvent, cx| {
                if let ViewportEvent::Selected(p) = ev {
                    w.selected_part = *p;
                    if let Some(i) = *p {
                        w.reveal_part(i);
                    }
                    cx.notify();
                }
            }),
        );

        let mut log = vec![];
        let (mcp, mcp_url) = match pm_mcp::serve_http(engine.clone(), 7878)
            .or_else(|_| pm_mcp::serve_http(engine.clone(), 0))
        {
            Ok(s) => {
                let u = s.url();
                log.push(LogLine {
                    level: LogLevel::Info,
                    at: 0.0,
                    text: format!("MCP server at {u}"),
                });
                (Some(s), Ok(u))
            }
            Err(e) => {
                log.push(LogLine {
                    level: LogLevel::Warn,
                    at: 0.0,
                    text: format!("MCP unavailable: {e:#}"),
                });
                (None, Err(format!("{e:#}")))
            }
        };

        Self {
            engine,
            doc,
            snap: Snapshot::default(),
            busy: false,
            saved_source: String::new(),
            started: Instant::now(),
            focus: cx.focus_handle(),
            editor,
            viewport,
            sketch_ed,
            tools: tools::Tools::default(),
            motion: motion::MotionUi::default(),
            chat,
            pending_edit: false,
            inflight: None,
            edit_task: None,
            left_w: 280.,
            right_w: 340.,
            drawer_h: 280.,
            left_open: true,
            right_open: true,
            drawer_open: true,
            drawer_tab: 0,
            refit: false,
            sheet_size,
            drag: None,
            param_drafts: HashMap::new(),
            param_inputs: HashMap::new(),
            slider_bounds: HashMap::new(),
            open_select: None,
            export_open: false,
            examples_open: false,
            sheets: Sheets::default(),
            drafting: Default::default(),
            sheet_fit_height: false,
            selected_part: None,
            mcp_url,
            _mcp: mcp,
            log,
            title: String::new(),
            _subs: subs,
        }
    }

    // ---- document flow ---------------------------------------------------------------------

    fn push_log(&mut self, level: LogLevel, text: String) {
        let at = self.started.elapsed().as_secs_f32();
        self.log.push(LogLine { level, at, text });
        if self.log.len() > 500 {
            self.log.remove(0);
        }
    }

    fn on_doc_msg(&mut self, msg: DocMsg, cx: &mut Context<Self>) {
        match msg {
            DocMsg::Busy(b) => {
                self.busy = b;
                if !b {
                    self.param_drafts.clear();
                    self.inflight = None;
                    self.sync_editor(cx);
                    self.tools_after_build();
                }
            }
            DocMsg::OpDone(key, err) => self.on_op_done(&key, err, cx),
            DocMsg::Log(l, t) => self.push_log(l, t),
            DocMsg::Saved(p, src) => {
                self.saved_source = src;
                self.push_log(LogLevel::Info, format!("Saved {}", p.display()));
            }
            DocMsg::Snapshot(s) => self.apply_snapshot(*s, cx),
            m @ (DocMsg::Motion { .. } | DocMsg::Pose { .. }) => self.on_motion_msg(m, cx),
        }
        cx.notify();
    }

    fn apply_snapshot(&mut self, s: Snapshot, cx: &mut Context<Self>) {
        if s.path != self.snap.path {
            self.saved_source = if s.path.is_some() {
                s.source.clone()
            } else {
                String::new()
            };
        }
        // Push source into the editor unless the user has unsent edits or a rebuild of theirs is
        // still in flight (that rebuild's snapshot will match).
        let sync = self.inflight.is_none();
        let diags: Vec<_> = s
            .diagnostics
            .iter()
            .map(|d| (d.span.start..d.span.end, d.severity))
            .collect();
        self.editor.update(cx, |e, cx| e.set_diagnostics(diags, cx));
        let meshes_changed =
            !std::sync::Arc::ptr_eq(&self.snap.meshes, &s.meshes) || s.revision != self.snap.revision;
        // Refresh param text fields that are not being edited.
        for p in &s.params {
            if let Some(inp) = self.param_inputs.get(&p.name) {
                let txt = value_text(&p.value);
                inp.update(cx, |e, cx| {
                    if !e.opts.multiline && e.text() != txt {
                        // Only overwrite when not focused; we cannot see window focus here, so rely on
                        // `pending` edits being submitted with Enter.
                        e.set_text(txt.clone(), cx);
                    }
                });
            }
        }
        self.param_inputs
            .retain(|n, _| s.params.iter().any(|p| &p.name == n));
        if self.selected_part.is_some_and(|i| i >= s.parts.len()) {
            self.selected_part = None;
        }
        // A different document (New, Open, an example): frame it instead of keeping the camera
        // of whatever was open before.
        let new_doc =
            std::mem::take(&mut self.refit) || s.revision < self.snap.revision;
        if self.snap.revision != s.revision {
            self.drafting.clear();
        }
        self.snap = s;
        if new_doc {
            // refusals (a param that is still used, ...) belong to the document they came from
            self.tools.op_errors.clear();
            self.tools.hidden.clear();
            self.tools.collapsed.clear();
            self.tools.isolated = None;
            self.motion_reset(cx);
            self.drafting = Default::default();
            self.sheets.rev = None;
        }
        if meshes_changed {
            self.push_meshes(cx);
            if new_doc {
                self.viewport.update(cx, |v, cx| v.fit(cx));
            }
        }
        self.tools_after_snapshot(cx);
        self.motion_after_snapshot(cx);
        if sync {
            self.sync_editor(cx);
        }
    }

    /// Show the engine source in the editor unless the user has unsent edits.
    fn sync_editor(&mut self, cx: &mut Context<Self>) {
        if self.pending_edit {
            return;
        }
        let src = self.snap.source.clone();
        if self.editor.read(cx).text() != src {
            self.editor.update(cx, |e, cx| e.set_text(src, cx));
        }
    }

    fn on_code_edited(&mut self, cx: &mut Context<Self>) {
        self.pending_edit = true;
        self.edit_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            let _ = this.update(cx, |w, cx| w.flush_edit(cx));
        }));
    }

    fn flush_edit(&mut self, cx: &mut Context<Self>) {
        if !self.pending_edit {
            return;
        }
        self.pending_edit = false;
        self.edit_task = None;
        let text = self.editor.read(cx).text().to_string();
        if text != self.snap.source {
            self.busy = true;
            self.inflight = Some(text.clone());
            self.doc.send(Request::SetSource(text));
        }
        cx.notify();
    }

    fn set_param(&mut self, name: &str, v: Value, cx: &mut Context<Self>) {
        self.flush_edit(cx);
        self.param_drafts.insert(name.to_string(), v.clone());
        self.busy = true;
        self.doc.send(Request::SetParam(name.to_string(), v));
        cx.notify();
    }

    fn is_dirty(&self) -> bool {
        // `inflight` covers the gap between sending an edit and its rebuilt snapshot arriving.
        self.pending_edit
            || self
                .inflight
                .as_ref()
                .is_some_and(|s| *s != self.saved_source)
            || self.snap.source != self.saved_source
    }

    fn file_name(&self) -> String {
        self.snap
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled.pmod".into())
    }

    fn doc_dir(&self) -> PathBuf {
        self.snap
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    // ---- actions ---------------------------------------------------------------------------

    fn new_file(&mut self, _: &NewFile, _: &mut Window, cx: &mut Context<Self>) {
        self.pending_edit = false;
        self.busy = false; // let the new source land in the editor
        self.refit = true;
        self.doc.send(Request::New);
        cx.notify();
    }

    /// Open a model from disk and frame it.
    pub(crate) fn open_path(&mut self, p: PathBuf) {
        self.refit = true;
        self.doc.send(Request::Open(p));
    }

    fn open_file(&mut self, _: &OpenFile, _: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open model".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(p) = paths.into_iter().next()
            {
                let _ = this.update(cx, |w, cx| {
                    w.pending_edit = false;
                    w.edit_task = None;
                    w.open_path(p);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn save_file(&mut self, _: &SaveFile, w: &mut Window, cx: &mut Context<Self>) {
        if self.snap.path.is_none() {
            return self.save_as(&SaveAs, w, cx);
        }
        self.flush_edit(cx);
        self.doc.send(Request::Save(None));
    }

    fn save_as(&mut self, _: &SaveAs, _: &mut Window, cx: &mut Context<Self>) {
        self.flush_edit(cx);
        let rx = cx.prompt_for_new_path(&self.doc_dir(), Some(&self.file_name()));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(p))) = rx.await {
                let _ = this.update(cx, |w, _| w.doc.send(Request::Save(Some(p))));
            }
        })
        .detach();
    }

    fn export(&mut self, fmt: ExportFormat, cx: &mut Context<Self>) {
        self.export_open = false;
        self.flush_edit(cx);
        let stem = self
            .snap
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "model".into());
        let name = format!("{stem}.{}", doc::format_ext(fmt));
        let rx = cx.prompt_for_new_path(&self.doc_dir(), Some(&name));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(p))) = rx.await {
                let _ = this.update(cx, |w, cx| w.export_to(fmt, p, cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// Write an export to `p` (the dialog's callback; the self-test calls it directly).
    fn export_to(&mut self, fmt: ExportFormat, p: PathBuf, cx: &mut Context<Self>) {
        self.push_log(LogLevel::Info, format!("Exporting {}…", p.display()));
        self.doc.send(Request::Export(fmt, p));
        cx.notify();
    }

    /// Rasterise the drawing sheets for the Drawings tab when the model changed since last time.
    fn ensure_sheets(&mut self, cx: &mut Context<Self>) {
        if self.sheets.loading || self.busy || self.sheets.rev == Some(self.snap.revision) {
            return;
        }
        let rev = self.snap.revision;
        self.sheets.loading = true;
        let engine = self.engine.clone();
        let names = self.snap.drawings.clone();
        let task = cx.background_executor().spawn(async move {
            let mut out = vec![];
            for n in names.iter().enumerate().filter_map(|(i,n)| (!names[..i].contains(n)).then_some(n)) {
                let pages = doc::lock(&engine)
                    .sheets(Some(n))
                    .map_err(|e| format!("{e:#}"))?;
                let count = pages.len();
                for (i, sheet) in pages.into_iter().enumerate() {
                    let svg = pm_sheet::to_svg(&sheet);
                    let png = pm_engine::rasterize(&svg, 2000).map_err(|e| format!("{e:#}"))?;
                    let mut buf =
                        image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                            .map_err(|e| format!("decode sheet png: {e}"))?
                            .to_rgba8();
                    let aspect = buf.width() as f32 / buf.height().max(1) as f32;
                    for px in buf.chunks_exact_mut(4) {
                        px.swap(0, 2); // gpui wants BGRA
                    }
                    let img = RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]);
                    let label = if count > 1 {
                        format!("{n} · sheet {}/{count}", i + 1)
                    } else {
                        n.clone()
                    };
                    out.push(SheetPreview { label, name: n.clone(), page: i, drawing: Arc::new(sheet.drawing), image: Arc::new(img), aspect });
                }
            }
            Ok::<_, String>(out)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |w, cx| {
                w.sheets.loading = false;
                w.sheets.rev = Some(rev);
                match res {
                    Ok(v) => {
                        w.sheets.error = None;
                        let old = std::mem::replace(&mut w.sheets.items, v);
                        w.sheets.retired.extend(old.into_iter().map(|s| s.image));
                    }
                    Err(e) => {
                        w.sheets.error = Some(e);
                        w.sheets.items.clear();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_example(&mut self, src: String, cx: &mut Context<Self>) {
        self.examples_open = false;
        self.pending_edit = false;
        self.edit_task = None;
        self.busy = false; // let the new source land in the editor
        self.refit = true;
        self.doc.send(Request::NewFrom(src));
        cx.notify();
    }

    fn toggle_side(&mut self, _: &ToggleSidePanel, _: &mut Window, cx: &mut Context<Self>) {
        self.left_open = !self.left_open;
        cx.notify();
    }
    fn toggle_chat(&mut self, _: &ToggleChat, _: &mut Window, cx: &mut Context<Self>) {
        self.right_open = !self.right_open;
        cx.notify();
    }
    fn toggle_drawer(&mut self, _: &ToggleDrawer, _: &mut Window, cx: &mut Context<Self>) {
        self.drawer_open = !self.drawer_open;
        cx.notify();
    }
    fn focus_code(&mut self, _: &FocusCode, w: &mut Window, cx: &mut Context<Self>) {
        self.drawer_open = true;
        self.drawer_tab = 0;
        w.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }

    fn jump_to(&mut self, line: u32, col: u32, w: &mut Window, cx: &mut Context<Self>) {
        self.drawer_open = true;
        self.drawer_tab = 0;
        self.editor
            .update(cx, |e, cx| e.go_to_line(line as usize, col as usize, cx));
        w.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }

    fn select_part(&mut self, i: Option<usize>, cx: &mut Context<Self>) {
        self.selected_part = i;
        self.viewport.update(cx, |v, cx| v.set_selected(i, cx));
        cx.notify();
    }

    // ---- drags (splitters + sliders) -------------------------------------------------------

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.clone() else {
            return;
        };
        if !ev.dragging() {
            self.drag = None;
            return;
        }
        let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
        match drag {
            Drag::Left { x0, w0 } => self.left_w = (w0 + x - x0).clamp(180., 600.),
            Drag::Right { x0, w0 } => self.right_w = (w0 - (x - x0)).clamp(240., 700.),
            Drag::Drawer { y0, h0 } => self.drawer_h = (h0 - (y - y0)).clamp(90., 900.),
            Drag::Slider(name) => self.slider_to(&name, x, cx),
            Drag::Scrub => self.scrub_to(x, cx),
            Drag::Joint(j) => self.joint_to(j, x, cx),
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, ev: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_drawing_drag(ev, cx);
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn slider_to(&mut self, name: &str, x: f32, cx: &mut Context<Self>) {
        let Some(p) = self.snap.params.iter().find(|p| p.name == name).cloned() else {
            return;
        };
        let Some(b) = self.slider_bounds.get(name).map(|c| c.get()) else {
            return;
        };
        let (lo, hi, step) = num_range(&p.kind, num(&p.value));
        let w = f32::from(b.size.width).max(1.0);
        let t = ((x - f32::from(b.left())) / w).clamp(0.0, 1.0) as f64;
        let v = snap_value(lo + t * (hi - lo), lo, hi, step);
        let cur = self
            .param_drafts
            .get(name)
            .map(num)
            .unwrap_or(num(&p.value));
        if (v - cur).abs() > 1e-12 {
            self.set_param(name, Value::Num(v), cx);
        }
    }

    // ---- rendering -------------------------------------------------------------------------

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let dirty = self.is_dirty();
        let export_open = self.export_open;
        let examples_open = self.examples_open;
        let theme_items = [
            Seg::icon("system", "monitor", "Match the system appearance"),
            Seg::icon("light", "sun", "Light theme"),
            Seg::icon("dark", "moon", "Dark theme"),
        ];
        let theme_now = ThemeMode::ALL
            .iter()
            .position(|m| *m == Theme::mode())
            .unwrap_or(0);
        let view = cx.entity();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(38.))
            .px(px(10.))
            .bg(Theme::bar())
            .border_b_1()
            .border_color(Theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(Theme::text())
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .mr(px(8.))
                            .child("paramod"),
                    )
                    .child(
                        ghost_button("tb-new", "New")
                            .on_click(cx.listener(|w, _, win, cx| w.new_file(&NewFile, win, cx))),
                    )
                    .child(
                        ghost_button("tb-open", "Open")
                            .on_click(cx.listener(|w, _, win, cx| w.open_file(&OpenFile, win, cx))),
                    )
                    .child(
                        ghost_button("tb-drawing", if self.drafting.open { "Model" } else { "Drawing" })
                            .on_click(cx.listener(Self::toggle_drawing)),
                    )
                    .child(
                        ghost_button("tb-save", "Save")
                            .on_click(cx.listener(|w, _, win, cx| w.save_file(&SaveFile, win, cx))),
                    )
                    .child(
                        div()
                            .relative()
                            .child(menu_button("tb-export", "Export", export_open).on_click(
                                cx.listener(|w, _, _, cx| {
                                    w.export_open = !w.export_open;
                                    cx.notify();
                                }),
                            ))
                            .when(export_open, |d| {
                                d.child(popup(
                                    menu("export-menu")
                                        .mt(px(3.))
                                        .on_mouse_down_out(cx.listener(|w, _, _, cx| {
                                            w.export_open = false;
                                            cx.notify();
                                        }))
                                        .children(EXPORTS.iter().map(|(fmt, label)| {
                                            let fmt = *fmt;
                                            let desc = match fmt {
                                                ExportFormat::Step => "Exact solids (CAD)",
                                                ExportFormat::Stl => "Mesh for printing",
                                                ExportFormat::Pdf => "Drawing sheets",
                                                ExportFormat::Svg => "Drawing sheets",
                                                ExportFormat::Png => "Shaded image",
                                            };
                                            menu_item(
                                                SharedString::from(format!("export-{label}")),
                                                false,
                                            )
                                            .on_click(
                                                cx.listener(move |w, _, _, cx| w.export(fmt, cx)),
                                            )
                                            .child(*label)
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(Theme::text_muted())
                                                    .child(desc),
                                            )
                                        })),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .relative()
                            .child(menu_button("tb-examples", "Examples", examples_open).on_click(
                                cx.listener(|w, _, _, cx| {
                                    w.examples_open = !w.examples_open;
                                    cx.notify();
                                }),
                            ))
                            .when(examples_open, |d| {
                                d.child(popup(
                                    menu("examples-menu")
                                        .mt(px(3.))
                                        .on_mouse_down_out(cx.listener(|w, _, _, cx| {
                                            w.examples_open = false;
                                            cx.notify();
                                        }))
                                        .children(pm_engine::examples().iter().map(|(name, src)| {
                                            let src = src.to_string();
                                            menu_item(
                                                SharedString::from(format!("example-{name}")),
                                                false,
                                            )
                                            .on_click(cx.listener(move |w, _, _, cx| {
                                                w.open_example(src.clone(), cx)
                                            }))
                                            .child(*name)
                                        })),
                                ))
                            }),
                    )
                    .child(self.render_create_menu(cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .child(div().text_color(Theme::text()).child(self.file_name()))
                    .when(dirty, |d| {
                        d.child(div().size(px(7.)).rounded_full().bg(Theme::text_muted()))
                    })
                    .when(self.busy, |d| {
                        d.child(div().text_color(Theme::text_muted()).child("building…"))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children(
                        [
                            ("Iso", ViewPreset::Iso),
                            ("Front", ViewPreset::Front),
                            ("Top", ViewPreset::Top),
                            ("Right", ViewPreset::Right),
                        ]
                        .map(|(l, p)| {
                            ghost_button(SharedString::from(format!("view-{l}")), l)
                                .px(px(6.))
                                .text_color(Theme::text_muted())
                                .on_click(cx.listener(move |w, _, _, cx| {
                                    w.viewport.update(cx, |v, cx| v.set_preset(p, cx));
                                }))
                        }),
                    )
                    .child(
                        ghost_button("view-fit", "Fit")
                            .px(px(6.))
                            .text_color(Theme::text_muted())
                            .on_click(cx.listener(|w, _, _, cx| {
                                w.viewport.update(cx, |v, cx| v.fit(cx));
                            })),
                    )
                    .child(
                        div()
                            .w(px(1.))
                            .h(px(16.))
                            .mx(px(8.))
                            .bg(Theme::border_strong()),
                    )
                    .child(segmented("theme", &theme_items, theme_now, move |i, _, cx| {
                        let mode = ThemeMode::ALL[i];
                        view.update(cx, |w, cx| w.set_theme_mode(mode, cx));
                    }))
                    .child(
                        div()
                            .w(px(1.))
                            .h(px(16.))
                            .mx(px(8.))
                            .bg(Theme::border_strong()),
                    )
                    .child(
                        icon_button("tg-left", "panel-left", "Side panel (Cmd+B)")
                            .on(self.left_open)
                            .on_click(cx.listener(|w, _, win, cx| {
                                w.toggle_side(&ToggleSidePanel, win, cx)
                            })),
                    )
                    .child(
                        icon_button("tg-drawer", "panel-bottom", "Drawer (Cmd+J)")
                            .on(self.drawer_open)
                            .on_click(cx.listener(|w, _, win, cx| {
                                w.toggle_drawer(&ToggleDrawer, win, cx)
                            })),
                    )
                    .child(
                        icon_button("tg-right", "panel-right", "Assistant (Cmd+L)")
                            .on(self.right_open)
                            .on_click(cx.listener(|w, _, win, cx| {
                                w.toggle_chat(&ToggleChat, win, cx)
                            })),
                    ),
            )
    }

    /// Switch the theme: applies to the next frame, is saved to settings.toml, and re-renders the
    /// 3D view on the matching backdrop.
    pub(crate) fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        Theme::set_mode(mode);
        match settings::save_theme(mode) {
            Ok(_) => {}
            Err(e) => self.push_log(LogLevel::Warn, format!("could not save the theme: {e}")),
        }
        self.viewport.update(cx, |v, cx| v.theme_changed(cx));
        cx.notify();
    }

    fn render_side(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let parts = self.render_parts_tree(cx);
        let sketches = self.render_sketches_section(cx);

        // Params.
        let mut params = div().flex().flex_col().gap(px(2.)).pb(px(10.));
        if self.snap.params.is_empty() {
            params = params.child(empty_note(
                "No params. Declare `param name = 10 [1..50] \"Doc\"`.",
            ));
        }
        let plist = self.snap.params.clone();
        for p in plist {
            params = params.child(self.render_param(&p, window, cx));
        }

        div()
            .id("side-panel")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .bg(Theme::panel())
            .child(section_header("PARTS"))
            .child(parts)
            .child(div().h(px(1.)).bg(Theme::border()))
            .child(section_header("SKETCHES"))
            .child(sketches)
            .child(div().h(px(1.)).bg(Theme::border()))
            .child(self.render_params_header(cx))
            .child(params)
    }

    fn param_input(
        &mut self,
        name: &str,
        initial: String,
        cx: &mut Context<Self>,
    ) -> Entity<TextEditor> {
        if let Some(e) = self.param_inputs.get(name) {
            return e.clone();
        }
        let e = cx.new(|cx| {
            let mut t = TextEditor::new(EditorOpts::single_line(), "", cx);
            t.set_text(initial, cx);
            t
        });
        let n = name.to_string();
        self._subs.push(
            cx.subscribe(&e, move |w: &mut Self, ed, ev: &EditorEvent, cx| {
                if let EditorEvent::Submit = ev {
                    let txt = ed.read(cx).text().trim().to_string();
                    let Some(p) = w.snap.params.iter().find(|p| p.name == n).cloned() else {
                        return;
                    };
                    let v = match p.kind {
                        ParamKind::Number { .. } => match txt.parse::<f64>() {
                            Ok(v) => Value::Num(v),
                            Err(_) => {
                                w.push_log(LogLevel::Warn, format!("{n}: '{txt}' is not a number"));
                                cx.notify();
                                return;
                            }
                        },
                        ParamKind::Text => Value::Str(txt),
                        _ => return,
                    };
                    w.set_param(&n, v, cx);
                }
            }),
        );
        self.param_inputs.insert(name.to_string(), e.clone());
        e
    }

    fn render_param(
        &mut self,
        p: &pm_core::Param,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = p.name.clone();
        let value = self
            .param_drafts
            .get(&name)
            .cloned()
            .unwrap_or(p.value.clone());
        let (head, err) = self.param_chrome(&name, cx);
        let label = div()
            .flex()
            .justify_between()
            .items_center()
            .child(head)
            .when(!p.doc.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(Theme::text_faint())
                        .overflow_hidden()
                        .child(p.doc.clone()),
                )
            });
        let control: AnyElement = match &p.kind {
            ParamKind::Number { .. } => {
                let v = num(&value);
                let (lo, hi, _) = num_range(&p.kind, num(&p.value));
                let frac = if hi > lo {
                    ((v - lo) / (hi - lo)) as f32
                } else {
                    0.0
                };
                let cell = self.slider_bounds.entry(name.clone()).or_default().clone();
                let input = self.param_input(&name, value_text(&p.value), cx);
                let n2 = name.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        slider(SharedString::from(format!("slider-{name}")), frac, cell)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |w, ev: &gpui::MouseDownEvent, _, cx| {
                                    w.drag = Some(Drag::Slider(n2.clone()));
                                    w.slider_to(&n2, f32::from(ev.position.x), cx);
                                    cx.stop_propagation();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .flex_none()
                            .rounded(px(4.))
                            .bg(Theme::well())
                            .border_1()
                            .border_color(Theme::border_strong())
                            .child(input),
                    )
                    .into_any_element()
            }
            ParamKind::Bool => {
                let on = matches!(value, Value::Bool(true));
                let n2 = name.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        toggle(SharedString::from(format!("toggle-{name}")), on).on_click(
                            cx.listener(move |w, _, _, cx| w.set_param(&n2, Value::Bool(!on), cx)),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(Theme::text_muted())
                            .child(if on { "on" } else { "off" }),
                    )
                    .into_any_element()
            }
            ParamKind::Choice(opts) => {
                let cur = match &value {
                    Value::Str(s) => opts.iter().position(|o| o == s),
                    _ => None,
                };
                let labels: Vec<SharedString> =
                    opts.iter().map(|o| SharedString::from(o.clone())).collect();
                let open = self.open_select.as_deref() == Some(name.as_str());
                let (n2, n3) = (name.clone(), name.clone());
                let opts2 = opts.clone();
                let ent = cx.entity().downgrade();
                let ent2 = ent.clone();
                select(
                    &format!("param-{name}"),
                    &labels,
                    cur,
                    open,
                    move |_, cx| {
                        let n2 = n2.clone();
                        let _ = ent.update(cx, |w, cx| {
                            w.open_select = if w.open_select.as_deref() == Some(n2.as_str()) {
                                None
                            } else {
                                Some(n2)
                            };
                            cx.notify();
                        });
                    },
                    move |i, _, cx| {
                        let n3 = n3.clone();
                        let v = Value::Str(opts2[i].clone());
                        let _ = ent2.update(cx, |w, cx| {
                            w.open_select = None;
                            w.set_param(&n3, v, cx);
                        });
                    },
                )
                .into_any_element()
            }
            ParamKind::Text => {
                let input = self.param_input(&name, value_text(&p.value), cx);
                div()
                    .rounded(px(4.))
                    .bg(Theme::well())
                    .border_1()
                    .border_color(Theme::border_strong())
                    .child(input)
                    .into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(12.))
            .py(px(5.))
            .child(label)
            .child(control)
            .when_some(err, |d, e| d.child(e))
            .into_any_element()
    }

    fn render_drawer(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let n_err = self
            .snap
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
        let n_warn = self
            .snap
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count();
        let labels: Vec<SharedString> = DRAWER_TABS
            .iter()
            .enumerate()
            .map(|(i, t)| {
                if i == 1 && n_err + n_warn > 0 {
                    SharedString::from(format!("{t} ({})", n_err + n_warn))
                } else {
                    SharedString::from(*t)
                }
            })
            .collect();
        let ent = cx.entity().downgrade();
        let strip = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(30.))
            .pl(px(4.))
            .pr(px(8.))
            .bg(Theme::bar())
            .border_b_1()
            .border_color(Theme::border())
            .child(tabs(
                "drawer-tab",
                &labels,
                self.drawer_tab,
                move |i, _, cx| {
                    let _ = ent.update(cx, |w, cx| {
                        w.drawer_tab = i;
                        if i == motion::MOTION_TAB {
                            w.motion_open(cx);
                        }
                        cx.notify();
                    });
                },
            ))
            .child(
                icon_button("drawer-close", "x", "Close the drawer").on_click(cx.listener(|w, _, _, cx| {
                    w.drawer_open = false;
                    cx.notify();
                })),
            );

        let body: AnyElement = match self.drawer_tab {
            0 => div()
                .size_full()
                .bg(Theme::well())
                .child(self.editor.clone())
                .into_any_element(),
            1 => self.render_problems(cx).into_any_element(),
            2 => self.render_drawings(cx).into_any_element(),
            motion::MOTION_TAB => self.render_motion(cx),
            _ => self.render_console(cx).into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(Theme::panel())
            .child(strip)
            .child(div().flex_1().min_h_0().child(body))
    }

    fn render_problems(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut list = widgets::scroll_list("problems").size_full().py(px(4.));
        if self.snap.diagnostics.is_empty() {
            list = list.child(empty_note("No problems."));
        }
        for (i, d) in self.snap.diagnostics.iter().enumerate() {
            let (color, label) = match d.severity {
                Severity::Error => (Theme::error(), "error"),
                Severity::Warning => (Theme::warning(), "warning"),
                Severity::Info => (Theme::info(), "info"),
            };
            let (line, col) = (d.line, d.col);
            list = list.child(
                div()
                    .id(SharedString::from(format!("diag-{i}")))
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .hover(|s| s.bg(Theme::hover()))
                    .on_click(cx.listener(move |w, _, win, cx| w.jump_to(line, col, win, cx)))
                    .child(div().w(px(56.)).flex_none().text_color(color).child(label))
                    .child(
                        div()
                            .w(px(64.))
                            .flex_none()
                            .text_color(Theme::text_faint())
                            .font_family(Theme::mono_font())
                            .child(format!("{line}:{col}")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(Theme::text())
                            .child(d.message.clone()),
                    ),
            );
        }
        list
    }

    /// The default sheet size for drawings that have no `sheet` line; remembered in
    /// settings.toml and applied to the engine.
    fn render_sheet_select(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let opts: Vec<SharedString> = pm_core::SheetSize::ALL
            .iter()
            .map(|z| {
                let (w, h) = z.mm();
                SharedString::from(format!("{} ({:.0} x {:.0} mm)", z.name(), w, h))
            })
            .collect();
        let cur = pm_core::SheetSize::ALL.iter().position(|z| *z == self.sheet_size);
        let open = self.open_select.as_deref() == Some("sheet");
        let (w1, w2) = (cx.entity().downgrade(), cx.entity().downgrade());
        div().w(px(190.)).flex().child(widgets::select(
            "sheet",
            &opts,
            cur,
            open,
            move |_, cx| {
                let _ = w1.update(cx, |w, cx| {
                    w.open_select = if w.open_select.as_deref() == Some("sheet") {
                        None
                    } else {
                        Some("sheet".into())
                    };
                    cx.notify();
                });
            },
            move |i, _, cx| {
                let _ = w2.update(cx, |w, cx| {
                    w.open_select = None;
                    w.set_sheet_size(pm_core::SheetSize::ALL[i], cx);
                });
            },
        ))
    }

    pub(crate) fn set_sheet_size(&mut self, z: pm_core::SheetSize, cx: &mut Context<Self>) {
        if self.sheet_size != z {
            self.sheet_size = z;
            self.doc.send(Request::SetSheet(z));
            match settings::save_sheet(z) {
                Ok(p) => self.push_log(
                    LogLevel::Info,
                    format!("Default sheet is now {} (saved to {})", z.name(), p.display()),
                ),
                Err(e) => self.push_log(
                    LogLevel::Warn,
                    format!("Default sheet is now {}, but settings.toml was not written: {e}", z.name()),
                ),
            }
        }
        cx.notify();
    }

    fn render_drawings(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.ensure_sheets(cx);
        let mut list = widgets::scroll_list("drawings")
            .size_full()
            .p(px(10.))
            .gap(px(10.));
        let stale = self.sheets.rev != Some(self.snap.revision);
        let fit_h = self.sheet_fit_height;
        // drawer height minus tab strip, padding, button row and caption
        let fit_h_px = (self.drawer_h - 30. - 20. - 34. - 30.).max(60.);
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    button("dr-pdf", "Export PDF…")
                        .on_click(cx.listener(|w, _, _, cx| w.export(ExportFormat::Pdf, cx))),
                )
                .child(
                    button("dr-svg", "Export SVG…")
                        .on_click(cx.listener(|w, _, _, cx| w.export(ExportFormat::Svg, cx))),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(Theme::text_faint())
                        .ml(px(6.))
                        .child("Sheet"),
                )
                .child(self.render_sheet_select(cx))
                .child(
                    button(
                        "dr-fit",
                        if self.sheet_fit_height {
                            "Fit width"
                        } else {
                            "Fit height"
                        },
                    )
                    .on_click(cx.listener(|w, _, _, cx| {
                        w.sheet_fit_height = !w.sheet_fit_height;
                        cx.notify();
                    })),
                )
                .child(primary_button("dr-edit", "Edit drawing").on_click(cx.listener(Self::toggle_drawing)))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(Theme::text_faint())
                        .child(if self.sheets.loading || stale {
                            "updating…".to_string()
                        } else {
                            format!(
                                "{} sheet(s), rev {}",
                                self.sheets.items.len(),
                                self.snap.revision
                            )
                        }),
                ),
        );
        if let Some(e) = &self.sheets.error {
            list = list.child(empty_note(format!("Could not draw sheets: {e}")));
        } else if self.sheets.items.is_empty() {
            list = list.child(empty_note(
                if self.sheets.loading || stale && !self.snap.parts.is_empty() {
                    "Drawing…"
                } else {
                    "No geometry to draw yet."
                },
            ));
        }
        for (i, sh) in self.sheets.items.iter().enumerate() {
            list = list.child(
                div()
                    .id(SharedString::from(format!("drawing-{i}")))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(Theme::text_muted())
                            .child(sh.label.clone()),
                    )
                    .child({
                        let img = sh.image.clone();
                        div()
                            .relative()
                            .when(!fit_h, |d| {
                                d.w_full().max_w(px(1100.)).aspect_ratio(sh.aspect)
                            })
                            .when(fit_h, |d| d.h(px(fit_h_px)).w(px(fit_h_px * sh.aspect)))
                            .border_1()
                            .border_color(Theme::border_strong())
                            .child(
                                canvas(
                                    |_, _, _| (),
                                    move |b, _, window, _| {
                                        let _ = window.paint_image(
                                            b,
                                            b,
                                            gpui::Corners::default(),
                                            img.clone(),
                                            0,
                                            false,
                                        );
                                    },
                                )
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full(),
                            )
                    }),
            );
        }
        list
    }

    fn render_console(&mut self, _cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut list = widgets::scroll_list("console")
            .size_full()
            .p(px(8.))
            .font_family(Theme::mono_font())
            .text_size(px(11.5));
        if self.log.is_empty() {
            list = list.child(empty_note("Nothing yet."));
        }
        for (i, l) in self
            .log
            .iter()
            .enumerate()
            .rev()
            .take(300)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let color = match l.level {
                LogLevel::Info => Theme::text_muted(),
                LogLevel::Warn => Theme::warning(),
                LogLevel::Error => Theme::error(),
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("log-{i}")))
                    .flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .w(px(60.))
                            .flex_none()
                            .text_color(Theme::text_faint())
                            .child(format!("{:>7.1}s", l.at)),
                    )
                    .child(div().flex_1().text_color(color).child(l.text.clone())),
            );
        }
        list
    }

    fn render_status(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let n_err = self
            .snap
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
        let n_warn = self
            .snap
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count();
        let s = &self.snap.summary;
        let unit = if s.unit.is_empty() {
            "mm".to_string()
        } else {
            s.unit.clone()
        };
        let size = [
            s.bounds_max[0] - s.bounds_min[0],
            s.bounds_max[1] - s.bounds_min[1],
            s.bounds_max[2] - s.bounds_min[2],
        ];
        let tris: usize = self
            .snap
            .meshes
            .iter()
            .map(|m| m.mesh.indices.len() / 3)
            .sum();
        let mcp: AnyElement = match &self.mcp_url {
            Ok(u) => {
                let u2 = u.clone();
                div()
                    .id("mcp-url")
                    .cursor_pointer()
                    .hover(|s| s.text_color(Theme::text()))
                    .on_click(cx.listener(move |w, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(u2.clone()));
                        w.push_log(LogLevel::Info, format!("Copied {u2}"));
                        cx.notify();
                    }))
                    .child(format!("MCP {u}"))
                    .into_any_element()
            }
            Err(e) => div()
                .text_color(Theme::text_faint())
                .child(format!(
                    "MCP unavailable: {}",
                    e.lines().next().unwrap_or("")
                ))
                .into_any_element(),
        };
        let sel = self
            .selected_part
            .and_then(|i| self.snap.parts.get(i))
            .map(|p| p.name.clone());
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(24.))
            .px(px(10.))
            .bg(Theme::bar())
            .border_t_1()
            .border_color(Theme::border())
            .text_size(px(11.))
            .text_color(Theme::text_muted())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(div().size(px(7.)).rounded(px(4.)).bg(if self.busy {
                                Theme::warning()
                            } else if n_err > 0 {
                                Theme::error()
                            } else {
                                Theme::ok()
                            }))
                            .child(if self.busy { "Building" } else { "Ready" }),
                    )
                    .child(
                        div()
                            .id("status-problems")
                            .cursor_pointer()
                            .hover(|s| s.text_color(Theme::text()))
                            .on_click(cx.listener(|w, _, _, cx| {
                                w.drawer_open = true;
                                w.drawer_tab = 1;
                                cx.notify();
                            }))
                            .child(format!(
                                "{n_err} error{}  {n_warn} warning{}",
                                if n_err == 1 { "" } else { "s" },
                                if n_warn == 1 { "" } else { "s" }
                            )),
                    )
                    .child(format!("rev {}", self.snap.revision))
                    .when_some(sel, |d, n| {
                        d.child(
                            div()
                                .text_color(Theme::accent())
                                .child(format!("selected: {n}")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .when(size.iter().any(|v| *v > 0.0), |d| {
                        d.child(format!(
                            "{:.1} × {:.1} × {:.1} {unit}",
                            size[0], size[1], size[2]
                        ))
                    })
                    .child(format!("{} parts  {} tris", self.snap.parts.len(), tris))
                    .child(mcp),
            )
    }
}

impl Workspace {
    fn model_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let mut middle = div().flex().flex_row().flex_1().min_h_0();
        if self.left_open {
            middle = middle
                .child(
                    div()
                        .w(px(self.left_w))
                        .flex_none()
                        .h_full()
                        .child(self.render_side(window, cx)),
                )
                .child(splitter("split-left", true).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|w, ev: &gpui::MouseDownEvent, _, cx| {
                        w.drag = Some(Drag::Left {
                            x0: f32::from(ev.position.x),
                            w0: w.left_w,
                        });
                        cx.stop_propagation();
                    }),
                ));
        }
        // Centre column: viewport over drawer.
        let mut centre = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child({
                let area = div().flex_1().min_h_0();
                if self.tools.sketch.is_some() {
                    area.child(self.render_sketch_area(cx))
                } else {
                    area.child(self.viewport.clone())
                }
            });
        if self.drawer_open {
            centre = centre
                .child(splitter("split-drawer", false).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|w, ev: &gpui::MouseDownEvent, _, cx| {
                        w.drag = Some(Drag::Drawer {
                            y0: f32::from(ev.position.y),
                            h0: w.drawer_h,
                        });
                        cx.stop_propagation();
                    }),
                ))
                .child(
                    div()
                        .h(px(self.drawer_h))
                        .flex_none()
                        .child(self.render_drawer(cx)),
                );
        }
        middle = middle.child(centre);
        if self.right_open {
            middle = middle
                .child(splitter("split-right", true).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|w, ev: &gpui::MouseDownEvent, _, cx| {
                        w.drag = Some(Drag::Right {
                            x0: f32::from(ev.position.x),
                            w0: w.right_w,
                        });
                        cx.stop_propagation();
                    }),
                ))
                .child(
                    div()
                        .w(px(self.right_w))
                        .flex_none()
                        .h_full()
                        .child(self.chat.clone()),
                );
        }
        middle
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for im in self.sheets.retired.drain(..) {
            let _ = window.drop_image(im);
        }
        let title = format!(
            "{}{} — paramod",
            self.file_name(),
            if self.is_dirty() { " •" } else { "" }
        );
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let drag_cursor = match &self.drag {
            Some(Drag::Left { .. } | Drag::Right { .. }) => Some(CursorStyle::ResizeLeftRight),
            Some(Drag::Drawer { .. }) => Some(CursorStyle::ResizeUpDown),
            _ => None,
        };

        if std::mem::take(&mut self.tools.focus_sketch) && self.tools.sketch.is_some() {
            window.focus(&self.sketch_ed.focus_handle(cx), cx);
        }
        let toolbar = self.render_toolbar(cx);
        let middle = if self.drafting.open {
            div().flex_1().min_h_0().child(self.drawing_workspace(cx))
        } else {
            self.model_workspace(window, cx)
        };
        let status = self.render_status(cx);
        let dialog = self.render_dialog(cx);

        div()
            .id("workspace")
            .relative()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|w, ev: &gpui::KeyDownEvent, _, cx| {
                if w.drafting.open && ev.keystroke.key == "escape" {
                    w.drafting.clear();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::save_file))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(|w, _: &ExportStep, _, cx| w.export(ExportFormat::Step, cx)))
            .on_action(cx.listener(|w, _: &ExportStl, _, cx| w.export(ExportFormat::Stl, cx)))
            .on_action(cx.listener(|w, _: &ExportPdf, _, cx| w.export(ExportFormat::Pdf, cx)))
            .on_action(cx.listener(|w, _: &ExportSvg, _, cx| w.export(ExportFormat::Svg, cx)))
            .on_action(cx.listener(|w, _: &ExportPng, _, cx| w.export(ExportFormat::Png, cx)))
            .on_action(cx.listener(Self::toggle_side))
            .on_action(cx.listener(Self::toggle_chat))
            .on_action(cx.listener(Self::toggle_drawer))
            .on_action(cx.listener(Self::focus_code))
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrev, window, cx| window.focus_prev(cx)))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .when_some(drag_cursor, |d, c| d.cursor(c))
            .size_full()
            .flex()
            .flex_col()
            .bg(Theme::bg())
            .text_color(Theme::text())
            .text_size(px(12.))
            .child(widgets::frame())
            .child(toolbar)
            .child(middle)
            .child(status)
            .children(dialog)
    }
}

// ---- helpers ---------------------------------------------------------------------------------

fn num(v: &Value) -> f64 {
    match v {
        Value::Num(n) => *n,
        Value::Bool(b) => *b as i32 as f64,
        Value::Str(s) => s.parse().unwrap_or(0.0),
    }
}

fn value_text(v: &Value) -> String {
    match v {
        Value::Num(n) => fmt_num(*n),
        Value::Bool(b) => b.to_string(),
        Value::Str(s) => s.clone(),
    }
}

fn fmt_num(n: f64) -> String {
    if (n - n.round()).abs() < 1e-9 {
        format!("{}", n.round() as i64)
    } else {
        let s = format!("{n:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Slider range: declared `[min..max]`, else a range around the current value.
fn num_range(kind: &ParamKind, v: f64) -> (f64, f64, Option<f64>) {
    let (min, max, step) = match kind {
        ParamKind::Number { min, max, step } => (*min, *max, *step),
        _ => (None, None, None),
    };
    let lo = min.unwrap_or(if v >= 0.0 { 0.0 } else { v * 2.0 });
    let hi = max
        .unwrap_or_else(|| if v > 0.0 { v * 2.0 } else { lo.abs().max(1.0) })
        .max(lo + 1e-9);
    (lo, hi, step)
}

fn snap_value(v: f64, lo: f64, hi: f64, step: Option<f64>) -> f64 {
    let v = match step {
        Some(s) if s > 0.0 => lo + ((v - lo) / s).round() * s,
        _ => {
            // About 3 significant digits of the range.
            let span = (hi - lo).abs().max(1e-9);
            let q = 10f64.powf((span.log10() - 2.5).floor());
            (v / q).round() * q
        }
    };
    let v = v.clamp(lo, hi);
    (v * 1e6).round() / 1e6
}

fn srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_math() {
        let k = ParamKind::Number {
            min: Some(1.0),
            max: Some(12.0),
            step: Some(1.0),
        };
        let (lo, hi, st) = num_range(&k, 4.0);
        assert_eq!(snap_value(lo + 0.5 * (hi - lo), lo, hi, st), 7.0);
        let k = ParamKind::Number {
            min: None,
            max: None,
            step: None,
        };
        let (lo, hi, _) = num_range(&k, 40.0);
        assert_eq!((lo, hi), (0.0, 80.0));
        assert_eq!(fmt_num(2.50), "2.5");
        assert_eq!(fmt_num(3.0), "3");
        assert_eq!(doc::line_col("ab\ncd", 4), (2, 2));
    }
}
