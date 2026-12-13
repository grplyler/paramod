//! 3D viewport (T12). Frames come from `pm_render::Renderer` running on its own thread (its own
//! wgpu device); the UI thread only paints the latest finished frame as a `RenderImage` and sends
//! camera/option/size changes to the render thread, which coalesces them (newest wins).
//!
//! Interface used by the workspace (signatures fixed by T11): `new`, `set_meshes`, `set_selected`,
//! `selected`, `set_preset`, `fit`, `display`, `set_display`, and `ViewportEvent`.
#![allow(dead_code)]
use futures::StreamExt;
use gpui::{
    Bounds, Context, Corners, Entity, EventEmitter, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PinchEvent, Pixels, Point, RenderImage, ScrollDelta, ScrollEvent, SharedString,
    Task, Window, canvas, div, prelude::*, px, rgba,
};
use pm_core::glam::{Mat4, Vec3};
use pm_core::{Aabb, PartMesh};
use pm_render::{Backdrop, Camera, Frame, RenderOptions, Renderer, SectionPlane, ViewPreset};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::editor::{EditorEvent, EditorOpts, TextEditor};
use crate::theme::Theme;

/// Events the viewport sends to the workspace.
#[derive(Clone, Debug)]
pub enum ViewportEvent {
    /// Part clicked in the view (`None` = clicked empty space). Index into `Scene::parts`.
    Selected(Option<usize>),
    /// Part under the mouse changed.
    Hovered(Option<usize>),
}

/// Display toggles shown in the viewport toolbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayOptions {
    pub edges: bool,
    pub grid: bool,
    pub shadows: bool,
    pub ao: bool,
    pub ortho: bool,
    pub backdrop: Backdrop,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            edges: true,
            grid: true,
            shadows: true,
            ao: true,
            ortho: false,
            backdrop: Backdrop::Dark,
        }
    }
}

/// Section view settings (docs/section.md): the viewport overlay edits this and the plane goes
/// out with every render request, so dragging and motion playback both stay live.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionState {
    pub on: bool,
    /// 0 = X, 1 = Y, 2 = Z.
    pub axis: usize,
    /// Offset per axis in model units; `None` = the middle of the model on that axis.
    pub offsets: [Option<f32>; 3],
    pub flip: bool,
    pub caps: bool,
    pub hatch: bool,
}

impl Default for SectionState {
    fn default() -> Self {
        Self { on: false, axis: 0, offsets: [None; 3], flip: false, caps: true, hatch: false }
    }
}

// ---- render thread --------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PickKind {
    Hover,
    Click,
}

enum Cmd {
    Meshes(Arc<Vec<PartMesh>>),
    /// Extra world transform per part id (`PartMesh::part`); parts not listed stay as built. The
    /// render thread aligns it with whatever mesh set is uploaded, so hidden parts need no care.
    Transforms(Arc<Vec<(usize, Mat4)>>),
    Render {
        camera: Camera,
        opts: RenderOptions,
        w: u32,
        h: u32,
    },
    Pick {
        x: u32,
        y: u32,
        kind: PickKind,
    },
}

enum Msg {
    Frame(Arc<RenderImage>, u32, u32),
    Picked(PickKind, Option<usize>),
    Failed(String),
}

/// RGBA frame (straight alpha) -> gpui's BGRA, premultiplied when the backdrop is transparent.
fn to_image(frame: Frame, premultiply: bool) -> Option<Arc<RenderImage>> {
    let Frame {
        width,
        height,
        mut rgba,
    } = frame;
    for px in rgba.chunks_exact_mut(4) {
        if premultiply && px[3] != 255 {
            let a = px[3] as u32;
            px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
            px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
            px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
        }
        px.swap(0, 2);
    }
    let buf = image::RgbaImage::from_raw(width, height, rgba)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(buf)
    ])))
}

fn render_thread(rx: Receiver<Cmd>, tx: futures::channel::mpsc::UnboundedSender<Msg>) {
    let mut renderer = match Renderer::new() {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.unbounded_send(Msg::Failed(format!("{e:#}")));
            return;
        }
    };
    let mut part_ids: Vec<usize> = vec![];
    let mut xforms: Arc<Vec<(usize, Mat4)>> = Arc::new(vec![]);
    let mut last_aligned: Vec<Mat4> = vec![];
    while let Ok(first) = rx.recv() {
        // Drain everything queued: newest mesh set and render win; keep every click, newest hover.
        let mut meshes = None;
        let mut xf = None;
        let mut render = None;
        let mut picks: Vec<(u32, u32, PickKind)> = vec![];
        let mut handle = |c: Cmd| match c {
            Cmd::Meshes(m) => meshes = Some(m),
            Cmd::Transforms(t) => xf = Some(t),
            Cmd::Render { camera, opts, w, h } => render = Some((camera, opts, w, h)),
            Cmd::Pick { x, y, kind } => {
                if kind == PickKind::Hover {
                    picks.retain(|p| p.2 != PickKind::Hover);
                }
                picks.push((x, y, kind));
            }
        };
        handle(first);
        while let Ok(c) = rx.try_recv() {
            handle(c);
        }
        let mesh_set = meshes.is_some();
        if let Some(m) = meshes {
            part_ids = m.iter().map(|p| p.part).collect();
            renderer.set_meshes(&m);
        }
        let xf_new = xf.is_some();
        if let Some(t) = xf {
            xforms = t;
        }
        if mesh_set || xf_new {
            // Meshes before transforms: a new mesh set resets the renderer's view of both.
            let by_part: std::collections::HashMap<usize, Mat4> = xforms.iter().copied().collect();
            let aligned: Vec<Mat4> = part_ids.iter().map(|p| by_part.get(p).copied().unwrap_or(Mat4::IDENTITY)).collect();
            if mesh_set || last_aligned != aligned {
                renderer.set_part_transforms(&aligned);
                last_aligned = aligned;
            }
        }
        if let Some((camera, opts, w, h)) = render {
            let frame = renderer.render(&camera, &opts, w, h);
            if let Some(img) = to_image(frame, opts.backdrop == Backdrop::Transparent) {
                if tx.unbounded_send(Msg::Frame(img, w, h)).is_err() {
                    return;
                }
            }
        }
        for (x, y, kind) in picks {
            let part = renderer.pick(x, y);
            if tx.unbounded_send(Msg::Picked(kind, part)).is_err() {
                return;
            }
        }
    }
}

// ---- view ----------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum DragKind {
    Orbit,
    Pan,
}

struct Drag {
    kind: DragKind,
    last: Point<Pixels>,
    /// Total travelled distance, to tell a click from a drag.
    moved: f32,
}

pub struct Viewport {
    meshes: Arc<Vec<PartMesh>>,
    revision: u64,
    bounds: Option<Aabb>,
    camera: Camera,
    selected: Option<usize>,
    hovered: Option<usize>,
    display: DisplayOptions,
    preset: ViewPreset,

    tx: Sender<Cmd>,
    _recv: Task<()>,
    image: Option<Arc<RenderImage>>,
    image_size: (u32, u32),
    failed: Option<String>,
    /// What the render thread was last asked to draw; a new request goes out when this changes.
    requested: Option<(Camera, RenderOptions, u32, u32, u64, u64)>,
    mesh_gen: u64,
    /// Laid-out bounds of the paint area (written during prepaint).
    area: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    last_hover_px: Option<(u32, u32)>,

    /// Bumped when the part transforms change, so the render request key changes.
    xform_gen: u64,
    /// Latest transforms pushed (by part id), for the self-test and for re-sending.
    xforms: Arc<Vec<(usize, Mat4)>>,
    /// How many mesh sets were uploaded; playback must not move it.
    mesh_sets: u64,
    section: SectionState,
    section_bounds: Rc<Cell<Bounds<Pixels>>>,
    section_drag: bool,
    section_field: Entity<TextEditor>,
    _subs: Vec<gpui::Subscription>,
}

impl EventEmitter<ViewportEvent> for Viewport {}

fn union_bounds(meshes: &[PartMesh]) -> Option<Aabb> {
    let mut out: Option<Aabb> = None;
    for m in meshes {
        let Some(b) = m.mesh.aabb() else { continue };
        out = Some(match out {
            None => b,
            Some(a) => Aabb {
                min: [
                    a.min[0].min(b.min[0]),
                    a.min[1].min(b.min[1]),
                    a.min[2].min(b.min[2]),
                ],
                max: [
                    a.max[0].max(b.max[0]),
                    a.max[1].max(b.max[1]),
                    a.max[2].max(b.max[2]),
                ],
            },
        });
    }
    out
}

const UNIT_BOUNDS: Aabb = Aabb {
    min: [-50.0, -50.0, 0.0],
    max: [50.0, 50.0, 50.0],
};

impl Viewport {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = channel::<Cmd>();
        let (mtx, mut mrx) = futures::channel::mpsc::unbounded::<Msg>();
        std::thread::Builder::new()
            .name("pm-viewport-render".into())
            .spawn(move || render_thread(rx, mtx))
            .ok();
        let recv = cx.spawn_in(window, async move |this, cx| {
            while let Some(msg) = mrx.next().await {
                if this
                    .update_in(cx, |this, window, cx| this.on_msg(msg, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let section_field = cx.new(|cx| TextEditor::new(EditorOpts::single_line(), "", cx));
        let field_sub = cx.subscribe(&section_field, |v: &mut Self, ed, ev: &EditorEvent, cx| {
            if let EditorEvent::Submit = ev {
                if let Ok(x) = ed.read(cx).text().trim().parse::<f32>() {
                    v.set_section_offset(x, cx);
                }
                v.sync_field(cx);
            }
        });
        let display = DisplayOptions::default();
        let mut camera = Camera::preset(ViewPreset::Iso, UNIT_BOUNDS);
        camera.ortho = display.ortho;
        Self {
            meshes: Arc::new(vec![]),
            revision: 0,
            bounds: None,
            camera,
            selected: None,
            hovered: None,
            display,
            preset: ViewPreset::Iso,
            tx,
            _recv: recv,
            image: None,
            image_size: (0, 0),
            failed: None,
            requested: None,
            mesh_gen: 0,
            area: Rc::new(Cell::new(Bounds::default())),
            drag: None,
            last_hover_px: None,
            xform_gen: 0,
            xforms: Arc::new(vec![]),
            mesh_sets: 0,
            section: SectionState::default(),
            section_bounds: Rc::new(Cell::new(Bounds::default())),
            section_drag: false,
            section_field,
            _subs: vec![field_sub],
        }
    }

    // ---- public interface --------------------------------------------------------------------

    /// New model geometry. `revision` is the engine revision; the first set (and `fit`) frames it.
    pub fn set_meshes(
        &mut self,
        meshes: Arc<Vec<PartMesh>>,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        let was_empty = self.bounds.is_none();
        self.bounds = union_bounds(&meshes);
        if was_empty {
            if let Some(b) = self.bounds {
                self.camera.fit(b);
            }
        }
        if self
            .selected
            .is_some_and(|s| !meshes.iter().any(|m| m.part == s))
        {
            self.selected = None;
        }
        if self
            .hovered
            .is_some_and(|s| !meshes.iter().any(|m| m.part == s))
        {
            self.hovered = None;
        }
        self.meshes = meshes.clone();
        self.revision = revision;
        self.mesh_gen += 1;
        self.mesh_sets += 1;
        let _ = self.tx.send(Cmd::Meshes(meshes));
        self.sync_field(cx);
        cx.notify();
    }
    /// Extra world transform per part id (motion playback and hand poses): nothing is re-meshed,
    /// the renderer applies them on the GPU. An empty list puts every part back as built.
    pub fn set_part_transforms(&mut self, xf: Arc<Vec<(usize, Mat4)>>, cx: &mut Context<Self>) {
        if *self.xforms == *xf {
            return;
        }
        self.xforms = xf.clone();
        self.xform_gen += 1;
        let _ = self.tx.send(Cmd::Transforms(xf));
        cx.notify();
    }
    /// The transform currently applied to a part (identity when none), for the self-test.
    pub fn part_transform(&self, part: usize) -> Mat4 {
        self.xforms.iter().find(|(p, _)| *p == part).map(|(_, m)| *m).unwrap_or(Mat4::IDENTITY)
    }
    /// Number of mesh sets uploaded so far.
    pub fn mesh_sets(&self) -> u64 {
        self.mesh_sets
    }
    /// Laid-out bounds of the section slider track (self-test).
    pub fn section_slider_bounds(&self) -> Bounds<Pixels> {
        self.section_bounds.get()
    }
    /// The plane the newest render request carried (self-test).
    pub fn requested_section(&self) -> Option<SectionPlane> {
        self.requested.and_then(|k| k.1.section)
    }
    pub fn section(&self) -> SectionState {
        self.section
    }
    /// The plane the next frame is cut with.
    pub fn section_plane(&self) -> Option<SectionPlane> {
        self.section_plane_of(&self.section)
    }
    pub fn set_section(&mut self, s: SectionState, cx: &mut Context<Self>) {
        self.section = s;
        self.sync_field(cx);
        cx.notify();
    }
    pub fn section_range(&self) -> (f32, f32) {
        let b = self.bounds.unwrap_or(UNIT_BOUNDS);
        (b.min[self.section.axis], b.max[self.section.axis])
    }
    pub fn section_offset(&self) -> f32 {
        let (lo, hi) = self.section_range();
        self.section.offsets[self.section.axis].unwrap_or((lo + hi) * 0.5).clamp(lo, hi.max(lo))
    }
    /// Move the cut to window x over the slider track.
    fn section_to(&mut self, x: f32, cx: &mut Context<Self>) {
        let b = self.section_bounds.get();
        let w = b.size.width.as_f32().max(1.0);
        let t = ((x - b.left().as_f32()) / w).clamp(0.0, 1.0);
        let (lo, hi) = self.section_range();
        self.set_section_offset(lo + t * (hi - lo), cx);
    }
    pub fn set_section_offset(&mut self, x: f32, cx: &mut Context<Self>) {
        let (lo, hi) = self.section_range();
        if x.is_finite() {
            self.section.offsets[self.section.axis] = Some(x.clamp(lo, hi));
        }
        self.sync_field(cx);
        cx.notify();
    }
    fn section_plane_of(&self, s: &SectionState) -> Option<SectionPlane> {
        if !s.on || self.bounds.is_none() {
            return None;
        }
        let off = self.section_offset();
        let mut n = Vec3::ZERO;
        n[s.axis.min(2)] = 1.0;
        let (normal, offset) = if s.flip { (-n, -off) } else { (n, off) };
        Some(SectionPlane { normal, offset, caps: s.caps, hatch: s.hatch })
    }
    /// Show the offset in the numeric field (a focused field is the user's, leave it).
    fn sync_field(&mut self, cx: &mut Context<Self>) {
        let t = format!("{:.2}", self.section_offset());
        let t = t.trim_end_matches('0').trim_end_matches('.').to_string();
        self.section_field.update(cx, |e, cx| {
            if e.text() != t {
                e.set_text(t, cx);
            }
        });
    }
    /// Highlight a part (from the parts tree).
    pub fn set_selected(&mut self, part: Option<usize>, cx: &mut Context<Self>) {
        if self.selected != part {
            self.selected = part;
            cx.notify();
        }
    }
    /// For the self-test: camera, painted area, hovered part and the size of the last frame.
    pub fn probe(&self) -> (Camera, Bounds<Pixels>, Option<usize>, (u32, u32)) {
        (self.camera, self.area.get(), self.hovered, self.image_size)
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }
    /// Jump to a standard view and frame the model.
    pub fn set_preset(&mut self, preset: ViewPreset, cx: &mut Context<Self>) {
        self.preset = preset;
        self.camera = Camera::preset(preset, self.bounds.unwrap_or(UNIT_BOUNDS));
        self.camera.ortho = self.display.ortho;
        cx.notify();
    }
    /// Frame the whole model.
    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.camera.fit(self.bounds.unwrap_or(UNIT_BOUNDS));
        cx.notify();
    }
    pub fn display(&self) -> DisplayOptions {
        self.display
    }
    pub fn set_display(&mut self, d: DisplayOptions, cx: &mut Context<Self>) {
        self.display = d;
        self.camera.ortho = d.ortho;
        cx.notify();
    }

    // ---- internals ---------------------------------------------------------------------------

    fn on_msg(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            Msg::Frame(img, w, h) => {
                if let Some(old) = self.image.replace(img) {
                    let _ = window.drop_image(old);
                }
                self.image_size = (w, h);
                self.failed = None;
                cx.notify();
            }
            Msg::Picked(PickKind::Hover, part) => {
                if part != self.hovered {
                    self.hovered = part;
                    cx.emit(ViewportEvent::Hovered(part));
                    cx.notify();
                }
            }
            Msg::Picked(PickKind::Click, part) => {
                self.selected = part;
                cx.emit(ViewportEvent::Selected(part));
                cx.notify();
            }
            Msg::Failed(e) => {
                self.failed = Some(e);
                cx.notify();
            }
        }
    }

    fn render_options(&self) -> RenderOptions {
        RenderOptions {
            edges: self.display.edges,
            grid: self.display.grid,
            shadows: self.display.shadows,
            ao: self.display.ao,
            backdrop: self.display.backdrop,
            selected: self.selected,
            hovered: self.hovered,
            section: self.section_plane(),
        }
    }

    /// Send a render request if anything it depends on changed since the last one.
    fn request_if_needed(&mut self, window: &Window) {
        let b = self.area.get();
        let scale = window.scale_factor();
        let w = (b.size.width.as_f32() * scale).round() as u32;
        let h = (b.size.height.as_f32() * scale).round() as u32;
        if w < 2 || h < 2 {
            return;
        }
        let key = (self.camera, self.render_options(), w, h, self.mesh_gen, self.xform_gen);
        if self.requested != Some(key) {
            let _ = self.tx.send(Cmd::Render {
                camera: key.0,
                opts: key.1,
                w,
                h,
            });
            self.requested = Some(key);
        }
    }

    /// Window position -> pixel of the last drawn frame.
    fn frame_pixel(&self, pos: Point<Pixels>) -> Option<(u32, u32)> {
        let b = self.area.get();
        let (iw, ih) = self.image_size;
        if iw == 0 || ih == 0 || b.size.width <= px(0.) || b.size.height <= px(0.) {
            return None;
        }
        let fx = (pos.x - b.origin.x) / b.size.width;
        let fy = (pos.y - b.origin.y) / b.size.height;
        if !(0.0..1.0).contains(&fx) || !(0.0..1.0).contains(&fy) {
            return None;
        }
        Some((
            ((fx * iw as f32) as u32).min(iw - 1),
            ((fy * ih as f32) as u32).min(ih - 1),
        ))
    }

    fn area_height(&self) -> f32 {
        self.area.get().size.height.as_f32().max(1.0)
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let kind = match e.button {
            MouseButton::Left if e.modifiers.shift || e.modifiers.alt => DragKind::Pan,
            MouseButton::Left => DragKind::Orbit,
            MouseButton::Middle | MouseButton::Right => DragKind::Pan,
            _ => return,
        };
        self.drag = Some(Drag {
            kind,
            last: e.position,
            moved: 0.0,
        });
        // Interrupt hover highlight while dragging.
        if self.hovered.take().is_some() {
            cx.emit(ViewportEvent::Hovered(None));
            cx.notify();
        }
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.section_drag {
            if e.pressed_button.is_none() {
                self.section_drag = false;
            } else {
                self.section_to(e.position.x.as_f32(), cx);
            }
            return;
        }
        if let Some(d) = self.drag.as_mut() {
            if e.pressed_button.is_none() {
                self.drag = None;
                return;
            }
            let (dx, dy) = (
                (e.position.x - d.last.x).as_f32(),
                (e.position.y - d.last.y).as_f32(),
            );
            d.last = e.position;
            d.moved += dx.abs() + dy.abs();
            let kind = d.kind;
            match kind {
                DragKind::Orbit => self.camera.orbit(dx * 0.008, dy * 0.008),
                DragKind::Pan => {
                    let h = self.area_height();
                    self.camera.pan(dx / h, dy / h);
                }
            }
            cx.notify();
        } else if e.pressed_button.is_none() {
            if let Some(p) = self.frame_pixel(e.position) {
                if self.last_hover_px != Some(p) {
                    self.last_hover_px = Some(p);
                    let _ = self.tx.send(Cmd::Pick {
                        x: p.0,
                        y: p.1,
                        kind: PickKind::Hover,
                    });
                }
            }
        }
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, _cx: &mut Context<Self>) {
        self.section_drag = false;
        let Some(d) = self.drag.take() else { return };
        if e.button == MouseButton::Left && d.moved < 4.0 {
            if let Some((x, y)) = self.frame_pixel(e.position) {
                let _ = self.tx.send(Cmd::Pick {
                    x,
                    y,
                    kind: PickKind::Click,
                });
            }
        }
    }

    fn scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        match e.delta {
            // Trackpad (precise): two-finger scroll orbits, shift pans, ctrl/cmd zooms.
            ScrollDelta::Pixels(p) => {
                let (dx, dy) = (p.x.as_f32(), p.y.as_f32());
                if e.modifiers.control || e.modifiers.platform {
                    self.camera.zoom((-dy * 0.005).exp());
                } else if e.modifiers.shift || e.modifiers.alt {
                    let h = self.area_height();
                    self.camera.pan(dx / h, dy / h);
                } else {
                    self.camera.orbit(-dx * 0.006, -dy * 0.006);
                }
            }
            // Mouse wheel notches zoom.
            ScrollDelta::Lines(l) => self.camera.zoom((-l.y * 0.12).exp()),
        }
        cx.notify();
    }

    fn pinch(&mut self, e: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.camera.zoom((-e.delta).exp());
        cx.notify();
    }

    // ---- overlay widgets ---------------------------------------------------------------------

    fn pill(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        on: bool,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id.into())
            .flex()
            .items_center()
            .justify_center()
            .h(px(20.))
            .px(px(7.))
            .rounded(px(3.))
            .text_size(px(11.))
            .cursor_pointer()
            .text_color(if on {
                Theme::text()
            } else {
                Theme::text_faint()
            })
            .when(on, |d| d.bg(Theme::accent_soft()))
            .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
            .child(label.into())
    }

    fn overlay_bar() -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(px(1.))
            .p(px(2.))
            .rounded(px(5.))
            .border_1()
            .border_color(Theme::border())
            .bg(rgba(0x22262ce6))
            // Keep the viewport from starting a drag under the overlay.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
    }

    fn toggle_display(&mut self, f: impl FnOnce(&mut DisplayOptions), cx: &mut Context<Self>) {
        let mut d = self.display;
        f(&mut d);
        self.set_display(d, cx);
    }
}

impl Render for Viewport {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.request_if_needed(window);

        let id = cx.entity_id();
        let area = self.area.clone();
        let img = self.image.clone();
        let surface = canvas(
            move |b, _, cx| {
                let old = area.replace(b);
                if old.size != b.size {
                    cx.notify(id);
                }
            },
            move |b, _, window, _| {
                if let Some(img) = img {
                    let _ = window.paint_image(b, b, Corners::default(), img, 0, false);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let d = self.display;
        let toggles =
            Self::overlay_bar()
                .child(Self::pill("vp-edges", "Edges", d.edges).on_click(
                    cx.listener(|v, _, _, cx| v.toggle_display(|d| d.edges = !d.edges, cx)),
                ))
                .child(Self::pill("vp-grid", "Grid", d.grid).on_click(
                    cx.listener(|v, _, _, cx| v.toggle_display(|d| d.grid = !d.grid, cx)),
                ))
                .child(Self::pill("vp-shadows", "Shadows", d.shadows).on_click(
                    cx.listener(|v, _, _, cx| v.toggle_display(|d| d.shadows = !d.shadows, cx)),
                ))
                .child(
                    Self::pill("vp-ao", "AO", d.ao).on_click(
                        cx.listener(|v, _, _, cx| v.toggle_display(|d| d.ao = !d.ao, cx)),
                    ),
                )
                .child(Self::pill("vp-ortho", "Ortho", d.ortho).on_click(
                    cx.listener(|v, _, _, cx| v.toggle_display(|d| d.ortho = !d.ortho, cx)),
                ))
                .child(
                    div()
                        .w(px(1.))
                        .h(px(14.))
                        .mx(px(3.))
                        .bg(Theme::border_strong()),
                )
                .child(
                    Self::pill(
                        "vp-backdrop",
                        match d.backdrop {
                            Backdrop::Dark => "Dark",
                            Backdrop::Light => "Light",
                            Backdrop::Transparent => "Clear",
                        },
                        false,
                    )
                    .w(px(44.))
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.toggle_display(
                            |d| {
                                d.backdrop = match d.backdrop {
                                    Backdrop::Dark => Backdrop::Light,
                                    Backdrop::Light => Backdrop::Transparent,
                                    Backdrop::Transparent => Backdrop::Dark,
                                }
                            },
                            cx,
                        )
                    })),
                );

        let presets = [
            ("Front", ViewPreset::Front),
            ("Back", ViewPreset::Back),
            ("Left", ViewPreset::Left),
            ("Right", ViewPreset::Right),
            ("Top", ViewPreset::Top),
            ("Bottom", ViewPreset::Bottom),
            ("Iso", ViewPreset::Iso),
        ];
        let views = Self::overlay_bar()
            .children(presets.map(|(l, p)| {
                Self::pill(format!("vp-view-{l}"), l, false)
                    .on_click(cx.listener(move |v, _, _, cx| v.set_preset(p, cx)))
            }))
            .child(
                Self::pill("vp-fit", "Fit", false).on_click(cx.listener(|v, _, _, cx| v.fit(cx))),
            );

        let sec = self.section;
        let mut section = Self::overlay_bar().child(
            Self::pill("vp-section", "Section", sec.on)
                .on_click(cx.listener(|v, _, _, cx| {
                    let mut s = v.section;
                    s.on = !s.on;
                    v.set_section(s, cx);
                })),
        );
        if sec.on {
            let (lo, hi) = self.section_range();
            let off = self.section_offset();
            let frac = if hi > lo { (off - lo) / (hi - lo) } else { 0.5 };
            section = section
                .child(div().w(px(1.)).h(px(14.)).mx(px(3.)).bg(Theme::border_strong()))
                .children(["X", "Y", "Z"].into_iter().enumerate().map(|(i, l)| {
                    Self::pill(format!("vp-sec-axis-{l}"), l, sec.axis == i).on_click(cx.listener(
                        move |v, _, _, cx| {
                            let mut s = v.section;
                            s.axis = i;
                            v.set_section(s, cx);
                        },
                    ))
                }))
                .child(
                    div().w(px(150.)).mx(px(6.)).flex().child(
                        crate::widgets::slider("vp-sec-slider", frac, self.section_bounds.clone())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|v, ev: &MouseDownEvent, _, cx| {
                                    v.section_drag = true;
                                    v.section_to(ev.position.x.as_f32(), cx);
                                    cx.stop_propagation();
                                }),
                            ),
                    ),
                )
                .child(
                    div()
                        .w(px(58.))
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .px(px(4.))
                        .rounded(px(3.))
                        .bg(Theme::well())
                        .border_1()
                        .border_color(Theme::border())
                        .child(self.section_field.clone()),
                )
                .child(div().w(px(1.)).h(px(14.)).mx(px(3.)).bg(Theme::border_strong()))
                .child(Self::pill("vp-sec-flip", "Flip", sec.flip).on_click(cx.listener(|v, _, _, cx| {
                    let mut s = v.section;
                    s.flip = !s.flip;
                    v.set_section(s, cx);
                })))
                .child(Self::pill("vp-sec-caps", "Caps", sec.caps).on_click(cx.listener(|v, _, _, cx| {
                    let mut s = v.section;
                    s.caps = !s.caps;
                    v.set_section(s, cx);
                })))
                .child(Self::pill("vp-sec-hatch", "Hatch", sec.hatch).on_click(cx.listener(|v, _, _, cx| {
                    let mut s = v.section;
                    s.hatch = !s.hatch;
                    v.set_section(s, cx);
                })));
        }

        let note = if let Some(e) = &self.failed {
            Some(format!("3D view unavailable: {e}"))
        } else if self.image.is_none() {
            Some("Rendering…".to_string())
        } else {
            None
        };

        div()
            .id("viewport")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(Theme::bg())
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
                    v.last_hover_px = None;
                    if v.hovered.take().is_some() {
                        cx.emit(ViewportEvent::Hovered(None));
                        cx.notify();
                    }
                }
            }))
            .on_scroll(cx.listener(Self::scroll))
            .on_pinch(cx.listener(Self::pinch))
            .child(surface)
            .when_some(note, |d, n| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(Theme::text_faint())
                        .child(n),
                )
            })
            .child(div().absolute().top(px(8.)).left(px(8.)).child(toggles))
            .child(div().absolute().top(px(8.)).right(px(8.)).child(views))
            .child(div().absolute().bottom(px(8.)).left(px(8.)).child(section))
    }
}
