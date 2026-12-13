//! 3D viewport (T12). Frames come from `pm_render::Renderer` running on its own thread (its own
//! wgpu device); the UI thread only paints the latest finished frame as a `RenderImage` and sends
//! camera/option/size changes to the render thread, which coalesces them (newest wins).
//!
//! Interface used by the workspace (signatures fixed by T11): `new`, `set_meshes`, `set_selected`,
//! `selected`, `set_preset`, `fit`, `display`, `set_display`, and `ViewportEvent`.
#![allow(dead_code)]
use futures::StreamExt;
use gpui::{
    App, Bounds, Context, Corners, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, PinchEvent, Pixels,
    Point, RenderImage, ScrollDelta, ScrollEvent, SharedString, Task, Window, canvas, div,
    point, prelude::*, px, rgba,
};
use pm_core::glam::{Mat4, Vec3};
use pm_core::{Aabb, PartMesh};
use pm_render::{Backdrop, Camera, Frame, RenderOptions, Renderer, SectionPlane, ViewPreset};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::editor::{EditorEvent, EditorOpts, TextEditor};
use crate::theme::Theme;

pub mod nav;
use nav::Ball;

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
    /// Ctrl+middle-drag: zoom about the view centre.
    Zoom,
    /// Dragging the navigation gizmo: orbit, or a click on a ball when it did not move.
    Gizmo,
}

struct Drag {
    kind: DragKind,
    last: Point<Pixels>,
    /// Total travelled distance, to tell a click from a drag.
    moved: f32,
    /// What orbiting turns about (selection or model centre), fixed for the whole drag.
    pivot: Vec3,
}

/// A view change in progress (camera drives from `from` to `to`).
#[derive(Clone, Copy)]
struct Anim {
    from: Camera,
    to: Camera,
    start: Instant,
}

/// Gizmo geometry in pixels, top right under the view buttons.
const GIZMO: f32 = 96.0;
const GIZMO_TOP: f32 = 38.0;
const GIZMO_RIGHT: f32 = 8.0;
const GIZMO_R: f32 = 30.0;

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
    focus: FocusHandle,
    anim: Option<Anim>,
    /// The projection went orthographic because of an axis view; orbiting returns to perspective.
    auto_ortho: bool,
    /// Laid-out bounds of the navigation gizmo (self-test).
    gizmo_bounds: Rc<Cell<Bounds<Pixels>>>,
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

impl Focusable for Viewport {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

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
            focus: cx.focus_handle(),
            anim: None,
            auto_ortho: false,
            gizmo_bounds: Rc::new(Cell::new(Bounds::default())),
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
                self.anim = None;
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
    /// Jump to a standard view and frame the model (the view buttons).
    pub fn set_preset(&mut self, preset: ViewPreset, cx: &mut Context<Self>) {
        self.preset = preset;
        let bounds = self.bounds.unwrap_or(UNIT_BOUNDS);
        let mut goal = Camera::preset(preset, bounds);
        goal.ortho = if preset == ViewPreset::Iso { self.display.ortho && !self.auto_ortho } else { true };
        self.go(goal, cx);
    }
    /// Look from an axis view keeping the pivot and zoom (the numpad keys and the gizmo).
    pub fn snap_view(&mut self, preset: ViewPreset, cx: &mut Context<Self>) {
        self.preset = preset;
        let goal = nav::snap_view(&self.goal_camera(), preset);
        self.go(goal, cx);
    }
    /// Frame the whole model.
    pub fn fit(&mut self, cx: &mut Context<Self>) {
        let b = self.bounds.unwrap_or(UNIT_BOUNDS);
        let goal = nav::frame(&self.goal_camera(), b);
        self.go(goal, cx);
    }
    /// Frame the selected part, or the whole model when nothing is selected.
    pub fn frame_selected(&mut self, cx: &mut Context<Self>) {
        let b = self.selected_bounds().or(self.bounds).unwrap_or(UNIT_BOUNDS);
        let goal = nav::frame(&self.goal_camera(), b);
        self.go(goal, cx);
    }
    pub fn display(&self) -> DisplayOptions {
        self.display
    }
    pub fn set_display(&mut self, d: DisplayOptions, cx: &mut Context<Self>) {
        self.display = d;
        self.auto_ortho = false;
        self.camera.ortho = d.ortho;
        if let Some(a) = self.anim.as_mut() {
            a.to.ortho = d.ortho;
        }
        cx.notify();
    }
    /// Put keyboard focus in the section offset field (self-test).
    pub fn focus_section_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        let h = self.section_field.read(cx).focus_handle(cx);
        window.focus(&h, cx);
    }
    /// Where the camera is heading (the camera itself when no transition runs).
    pub fn goal_camera(&self) -> Camera {
        self.anim.map(|a| a.to).unwrap_or(self.camera)
    }
    /// A view transition is still running.
    pub fn animating(&self) -> bool {
        self.anim.is_some()
    }
    /// Laid-out bounds of the navigation gizmo (self-test).
    pub fn gizmo_bounds(&self) -> Bounds<Pixels> {
        self.gizmo_bounds.get()
    }
    /// The gizmo balls for the current camera, with window positions of their centres.
    pub fn gizmo_probe(&self) -> Vec<(Ball, (f32, f32))> {
        let b = self.gizmo_bounds.get();
        let (cx0, cy0) = (b.origin.x.as_f32() + b.size.width.as_f32() * 0.5, b.origin.y.as_f32() + b.size.height.as_f32() * 0.5);
        nav::gizmo_balls(&self.camera).into_iter().map(|k| (k, (cx0 + k.x * GIZMO_R, cy0 - k.y * GIZMO_R))).collect()
    }

    // ---- camera control ----------------------------------------------------------------------

    /// Head for `goal` with a short transition; the projection follows the goal's right away in
    /// the toolbar (and `auto_ortho` remembers an axis view switched it on).
    fn go(&mut self, goal: Camera, cx: &mut Context<Self>) {
        if goal.ortho && !self.goal_camera().ortho {
            self.auto_ortho = true;
        }
        if !goal.ortho {
            self.auto_ortho = false;
        }
        self.display.ortho = goal.ortho;
        self.anim = Some(Anim { from: self.camera, to: goal, start: Instant::now() });
        cx.notify();
    }

    /// Direct camera change from the user (drag, scroll, key): cancels any transition.
    fn set_camera(&mut self, c: Camera, cx: &mut Context<Self>) {
        self.anim = None;
        self.camera = c;
        cx.notify();
    }

    /// Orbiting leaves an axis view's automatic orthographic projection, as in Blender.
    fn leave_auto_ortho(&mut self) {
        if self.auto_ortho {
            self.auto_ortho = false;
            self.camera.ortho = false;
            self.display.ortho = false;
        }
    }

    /// The camera to start a user gesture from: a running transition is dropped and its
    /// projection kept.
    fn user_cam(&mut self) -> Camera {
        if let Some(a) = self.anim.take() {
            self.camera.ortho = a.to.ortho;
        }
        self.camera
    }

    fn orbit(&mut self, pivot: Vec3, dyaw: f32, dpitch: f32, cx: &mut Context<Self>) {
        self.user_cam();
        self.leave_auto_ortho();
        let c = nav::orbit_about(&self.camera, pivot, dyaw, dpitch);
        self.set_camera(c, cx);
    }

    /// Bounds of the selected part (with its playback transform), if any.
    fn selected_bounds(&self) -> Option<Aabb> {
        let sel = self.selected?;
        let m = self.meshes.iter().find(|m| m.part == sel)?;
        let b = m.mesh.aabb()?;
        Some(nav::transformed_bounds(b, self.part_transform(sel)))
    }

    /// What orbits turn about: the selection when there is one, else the model centre.
    fn pivot(&self) -> Vec3 {
        self.selected_bounds().or(self.bounds).map(nav::centre).unwrap_or(self.camera.target)
    }

    /// Cursor position as x right / y up in -1..1 over the viewport, and its aspect ratio.
    fn ndc(&self, pos: Point<Pixels>) -> ((f32, f32), f32) {
        let b = self.area.get();
        let (w, h) = (b.size.width.as_f32().max(1.0), b.size.height.as_f32().max(1.0));
        let x = (pos.x - b.origin.x).as_f32() / w * 2.0 - 1.0;
        let y = 1.0 - (pos.y - b.origin.y).as_f32() / h * 2.0;
        ((x.clamp(-1.0, 1.0), y.clamp(-1.0, 1.0)), w / h)
    }

    fn zoom_cursor(&mut self, pos: Point<Pixels>, factor: f32, cx: &mut Context<Self>) {
        let (ndc, aspect) = self.ndc(pos);
        let c = nav::zoom_at(&self.user_cam(), ndc, factor, aspect);
        self.set_camera(c, cx);
    }

    fn pan_px(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let c = nav::pan_px(&self.user_cam(), dx, dy, self.area_height());
        self.set_camera(c, cx);
    }

    /// Blender's numpad (and number row) keys. Returns false for keys that are not ours.
    fn nav_key(&mut self, key: &str, ctrl: bool, cx: &mut Context<Self>) -> bool {
        use ViewPreset::*;
        match (key, ctrl) {
            ("1", false) => self.snap_view(Front, cx),
            ("1", true) => self.snap_view(Back, cx),
            ("3", false) => self.snap_view(Right, cx),
            ("3", true) => self.snap_view(Left, cx),
            ("7", false) => self.snap_view(Top, cx),
            ("7", true) => self.snap_view(Bottom, cx),
            ("9", false) => {
                let goal = nav::opposite(&self.goal_camera());
                self.go(Camera { ortho: self.goal_camera().ortho, ..goal }, cx);
            }
            ("5", false) => {
                let mut d = self.display;
                d.ortho = !self.goal_camera().ortho;
                self.set_display(d, cx);
            }
            ("4" | "6" | "8" | "2", false) => {
                let (dy, dp) = match key {
                    "4" => (nav::ORBIT_STEP, 0.0),
                    "6" => (-nav::ORBIT_STEP, 0.0),
                    "8" => (0.0, -nav::ORBIT_STEP),
                    _ => (0.0, nav::ORBIT_STEP),
                };
                self.camera = self.goal_camera();
                self.anim = None;
                self.orbit(self.pivot(), dy, dp, cx);
            }
            ("4" | "6" | "8" | "2", true) => {
                let (r, u) = match key {
                    "4" => (-0.1, 0.0),
                    "6" => (0.1, 0.0),
                    "8" => (0.0, 0.1),
                    _ => (0.0, -0.1),
                };
                let c = nav::pan_steps(&self.goal_camera(), r, u);
                self.set_camera(c, cx);
            }
            ("+" | "=" | "plus", _) => {
                let c = nav::zoom_centre(&self.goal_camera(), 0.8);
                self.set_camera(c, cx);
            }
            ("-" | "minus", _) => {
                let c = nav::zoom_centre(&self.goal_camera(), 1.25);
                self.set_camera(c, cx);
            }
            (".", false) => self.frame_selected(cx),
            ("home", false) => self.fit(cx),
            _ => return false,
        }
        true
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Only when the viewport itself has focus: a text field inside it (the section offset)
        // or elsewhere keeps its own digits.
        if !self.focus.is_focused(window) {
            return;
        }
        let m = e.keystroke.modifiers;
        if m.platform || m.alt || m.function {
            return;
        }
        let key = e.keystroke.key.as_str();
        if m.shift && key != "=" && key != "+" {
            return;
        }
        if self.nav_key(key, m.control, cx) {
            cx.stop_propagation();
        }
    }

    /// Advance a running transition to `now`; true while one is still running.
    fn step_anim(&mut self) -> bool {
        let Some(a) = self.anim else { return false };
        let t = a.start.elapsed().as_secs_f32() / nav::TRANSITION;
        if t >= 1.0 {
            self.camera = a.to;
            self.anim = None;
            return false;
        }
        self.camera = nav::lerp(&a.from, &a.to, nav::ease(t));
        true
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

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let m = e.modifiers;
        // Blender: middle orbits, Shift pans, Ctrl zooms. Alt+left stands in for the middle
        // button. Extras: plain left-drag orbits, Shift+left and right-drag pan.
        let kind = match e.button {
            MouseButton::Middle | MouseButton::Left if m.alt || e.button == MouseButton::Middle => {
                if m.control {
                    DragKind::Zoom
                } else if m.shift {
                    DragKind::Pan
                } else {
                    DragKind::Orbit
                }
            }
            MouseButton::Left if m.shift => DragKind::Pan,
            MouseButton::Left => DragKind::Orbit,
            MouseButton::Right => DragKind::Pan,
            _ => return,
        };
        self.start_drag(kind, e.position, cx);
    }

    fn start_drag(&mut self, kind: DragKind, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag = Some(Drag { kind, last: at, moved: 0.0, pivot: self.pivot() });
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
            let (kind, pivot, moved) = (d.kind, d.pivot, d.moved);
            match kind {
                DragKind::Orbit => self.orbit(pivot, -dx * nav::ORBIT_PX, dy * nav::ORBIT_PX, cx),
                DragKind::Gizmo if moved >= 4.0 => {
                    self.orbit(pivot, -dx * nav::ORBIT_PX, dy * nav::ORBIT_PX, cx)
                }
                DragKind::Gizmo => {}
                DragKind::Pan => self.pan_px(dx, dy, cx),
                // Drag up zooms in, down zooms out.
                DragKind::Zoom => {
                    let c = nav::zoom_centre(&self.user_cam(), (dy * 0.01).exp());
                    self.set_camera(c, cx);
                }
            }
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

    fn mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.section_drag = false;
        let Some(d) = self.drag.take() else { return };
        if d.moved >= 4.0 {
            return;
        }
        match d.kind {
            DragKind::Gizmo => self.gizmo_click(e.position, cx),
            _ if e.button == MouseButton::Left => {
                if let Some((x, y)) = self.frame_pixel(e.position) {
                    let _ = self.tx.send(Cmd::Pick {
                        x,
                        y,
                        kind: PickKind::Click,
                    });
                }
            }
            _ => {}
        }
    }

    /// A click on the gizmo: snap to the ball under the cursor (front balls win).
    fn gizmo_click(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (x, y) = (at.x.as_f32(), at.y.as_f32());
        let hit = self
            .gizmo_probe()
            .into_iter()
            .rev()
            .find(|(b, (bx, by))| {
                let r = if b.positive { 9.5 } else { 7.5 };
                (x - bx).powi(2) + (y - by).powi(2) <= r * r
            });
        if let Some((ball, _)) = hit {
            let v = nav::gizmo_target(&self.goal_camera(), &ball);
            self.snap_view(v, cx);
        }
    }

    fn scroll(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.modifiers;
        match e.delta {
            // Trackpad (precise): two-finger scroll orbits, Shift pans, Ctrl/Cmd zooms.
            ScrollDelta::Pixels(p) => {
                let (dx, dy) = (p.x.as_f32(), p.y.as_f32());
                if m.control || m.platform {
                    self.zoom_cursor(e.position, (-dy * 0.005).exp(), cx);
                } else if m.shift || m.alt {
                    self.pan_px(dx, dy, cx);
                } else {
                    self.orbit(self.pivot(), dx * 0.006, -dy * 0.006, cx);
                }
            }
            // Mouse wheel: zoom toward the cursor; Ctrl pans sideways and Shift up and down.
            ScrollDelta::Lines(l) => {
                if m.control {
                    self.pan_px(l.y * 40.0, 0.0, cx);
                } else if m.shift {
                    self.pan_px(0.0, l.y * 40.0, cx);
                } else {
                    self.zoom_cursor(e.position, (-l.y * 0.12).exp(), cx);
                }
            }
        }
        let _ = window;
    }

    fn pinch(&mut self, e: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom_cursor(e.position, (-e.delta).exp(), cx);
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

    /// The navigation gizmo: axis balls that follow the camera. Click a ball to look along that
    /// axis (again for the opposite side), drag anywhere on it to orbit.
    fn gizmo_element(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let balls = nav::gizmo_balls(&self.camera);
        let c = GIZMO * 0.5;
        let bounds = self.gizmo_bounds.clone();
        let centre_pts: Vec<(f32, f32, bool)> =
            balls.iter().filter(|b| b.positive).map(|b| (b.x, b.y, b.depth >= 0.0)).collect();
        let lines = canvas(
            move |b, _, _| {
                bounds.set(b);
                b
            },
            move |_, b, window, _| {
                let mid = point(b.origin.x + b.size.width * 0.5, b.origin.y + b.size.height * 0.5);
                for (x, y, _) in &centre_pts {
                    let mut pb = PathBuilder::stroke(px(1.5));
                    pb.move_to(mid);
                    pb.line_to(point(mid.x + px(x * GIZMO_R), mid.y - px(y * GIZMO_R)));
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, rgba(0xc8ccd466));
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let mut g = div()
            .id("vp-gizmo")
            .relative()
            .w(px(GIZMO))
            .h(px(GIZMO))
            .rounded_full()
            .bg(rgba(0x22262c55))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &MouseDownEvent, window, cx| {
                    window.focus(&v.focus, cx);
                    v.start_drag(DragKind::Gizmo, e.position, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(lines);
        for b in balls {
            let (hue, label) = match b.axis {
                0 => (0xe5484du32, "X"),
                1 => (0x7dc83a, "Y"),
                _ => (0x3b82f6, "Z"),
            };
            let r = if b.positive { 9.0 } else { 6.5 };
            let behind = b.depth < -0.2;
            let mut d = div()
                .id(format!("vp-ball-{label}{}", if b.positive { '+' } else { '-' }))
                .absolute()
                .left(px(c + b.x * GIZMO_R - r))
                .top(px(c - b.y * GIZMO_R - r))
                .w(px(2.0 * r))
                .h(px(2.0 * r))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .text_size(px(10.))
                .hover(|s| s.border_color(rgba(0xffffffff)));
            if b.positive {
                d = d.bg(rgba((hue << 8) | if behind { 0xaa } else { 0xff })).border_color(rgba((hue << 8) | 0xff)).text_color(rgba(0x14161aff)).child(label);
            } else {
                d = d.bg(rgba((hue << 8) | if behind { 0x30 } else { 0x66 })).border_color(rgba((hue << 8) | 0xaa));
            }
            g = g.child(d);
        }
        g
    }

    fn toggle_display(&mut self, f: impl FnOnce(&mut DisplayOptions), cx: &mut Context<Self>) {
        let mut d = self.display;
        f(&mut d);
        self.set_display(d, cx);
    }
}

impl Render for Viewport {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(a) = self.anim {
            if cx.reduce_motion() {
                self.camera = a.to;
                self.anim = None;
            } else if self.step_anim() {
                window.request_animation_frame();
            }
        }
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

        let gizmo = self.gizmo_element(cx);

        let note = if let Some(e) = &self.failed {
            Some(format!("3D view unavailable: {e}"))
        } else if self.image.is_none() {
            Some("Rendering…".to_string())
        } else {
            None
        };

        div()
            .id("viewport")
            .key_context("Viewport")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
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
            .child(div().absolute().top(px(GIZMO_TOP)).right(px(GIZMO_RIGHT)).child(gizmo))
            .child(div().absolute().bottom(px(8.)).left(px(8.)).child(section))
    }
}
