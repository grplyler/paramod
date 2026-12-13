//! Offscreen wgpu renderer. CONTRACT (T0): signatures fixed, bodies owned by the render thread.
//! The renderer owns its own wgpu device and renders to a texture it reads back, so the same code
//! serves the gpui viewport, PNG export and MCP screenshots on every platform.
use pm_core::{
    Aabb, PartMesh,
    glam::{Mat4, Vec3, camera::rh},
};

mod gpu;

/// Orbit camera, Z up. Angles in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: Vec3,
    pub distance: f32,
    /// Around Z, 0 = looking along +Y (front view).
    pub yaw: f32,
    /// Above the horizon, clamped to +-89 degrees.
    pub pitch: f32,
    pub fov_y: f32,
    pub ortho: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPreset {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    Iso,
}

impl Camera {
    pub fn preset(preset: ViewPreset, bounds: Aabb) -> Self {
        use std::f32::consts::{FRAC_PI_2, PI};
        let (yaw, pitch) = match preset {
            ViewPreset::Front => (0.0, 0.0),
            ViewPreset::Back => (PI, 0.0),
            ViewPreset::Right => (FRAC_PI_2, 0.0),
            ViewPreset::Left => (-FRAC_PI_2, 0.0),
            ViewPreset::Top => (0.0, FRAC_PI_2),
            ViewPreset::Bottom => (0.0, -FRAC_PI_2),
            ViewPreset::Iso => (0.75, 0.55),
        };
        let mut c = Self { target: Vec3::ZERO, distance: 10.0, yaw, pitch, fov_y: 0.6, ortho: false };
        c.fit(bounds);
        c
    }
    /// Centre on the bounds and back off until its bounding sphere fits the vertical field of view
    /// (with a small margin). Keeps yaw, pitch and projection.
    pub fn fit(&mut self, bounds: Aabb) {
        let (min, max) = (Vec3::from(bounds.min), Vec3::from(bounds.max));
        self.target = (min + max) * 0.5;
        let radius = ((max - min).length() * 0.5).max(1e-3);
        self.distance = radius / (self.fov_y * 0.5).sin().max(0.05) * 1.1;
    }
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx;
        self.pitch = (self.pitch + dy).clamp(-1.553, 1.553);
    }
    /// Pan by a screen-space delta given as a fraction of the viewport height. Dragging right
    /// (dx > 0) moves the scene right; dragging down (dy > 0) moves it down.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let (right, up, _) = self.basis();
        let h = self.view_height();
        self.target += -right * dx * h + up * dy * h;
    }
    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).max(1e-4);
    }

    /// World height visible at the target distance (both projections).
    pub fn view_height(&self) -> f32 {
        2.0 * self.distance * (self.fov_y * 0.5).tan()
    }
    /// Unit offset from the target to the eye.
    fn offset(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, -cy * cp, sp)
    }
    pub fn position(&self) -> Vec3 {
        self.target + self.offset() * self.distance
    }
    /// (right, up, forward) unit vectors; well defined at +-90 degrees pitch.
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let fwd = -self.offset();
        let right = Vec3::new(self.yaw.cos(), self.yaw.sin(), 0.0);
        let up = right.cross(fwd).normalize_or_zero();
        (right, up, fwd)
    }
    pub fn view_matrix(&self) -> Mat4 {
        let (_, up, fwd) = self.basis();
        rh::view::look_to_mat4(self.position(), fwd, up)
    }
    pub fn proj_matrix(&self, aspect: f32, near: f32, far: f32) -> Mat4 {
        if self.ortho {
            let hh = self.view_height() * 0.5;
            rh::proj::directx::orthographic(-hh * aspect, hh * aspect, -hh, hh, near, far)
        } else {
            rh::proj::directx::perspective(self.fov_y, aspect, near.max(1e-5), far)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Backdrop {
    #[default]
    Dark,
    Light,
    Transparent,
}

/// A cut through the scene, see docs/section.md. Hides the half-space `dot(p, normal) > offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionPlane {
    /// Need not be unit length; a zero normal disables the section.
    pub normal: Vec3,
    pub offset: f32,
    /// Fill the cut faces of every opaque part.
    pub caps: bool,
    /// Screen-space 45 degree hatching on the caps, alternating direction between parts.
    pub hatch: bool,
}

impl SectionPlane {
    /// A plane perpendicular to `axis` (0 = X, 1 = Y, 2 = Z) at `offset` along it, with caps on.
    pub fn axis(axis: usize, offset: f32) -> Self {
        let mut normal = Vec3::ZERO;
        normal[axis.min(2)] = 1.0;
        Self { normal, offset, caps: true, hatch: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderOptions {
    pub edges: bool,
    pub grid: bool,
    pub shadows: bool,
    pub ao: bool,
    pub backdrop: Backdrop,
    /// Highlighted part (index into the scene's parts).
    pub selected: Option<usize>,
    pub hovered: Option<usize>,
    /// Cut the scene along a plane (None = whole model).
    pub section: Option<SectionPlane>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self { edges: true, grid: true, shadows: true, ao: true, backdrop: Backdrop::Dark, selected: None, hovered: None, section: None }
    }
}

/// Tightly packed RGBA8 (sRGB), top row first.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct Renderer {
    gpu: gpu::Gpu,
}

impl Renderer {
    /// Blocking; picks the best adapter and falls back to a software one.
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self { gpu: gpu::Gpu::new()? })
    }
    /// Upload geometry. Call when the model changes, not per frame.
    pub fn set_meshes(&mut self, meshes: &[PartMesh]) {
        self.gpu.set_meshes(meshes);
    }
    /// Extra world transform per part, same order as `set_meshes` (applied on the GPU to faces,
    /// edges, shadows, picking and section caps; no geometry is re-uploaded). Missing entries and
    /// an empty slice mean identity. Transforms should be rigid (rotation + translation).
    pub fn set_part_transforms(&mut self, transforms: &[pm_core::glam::Mat4]) {
        self.gpu.set_part_transforms(transforms);
    }
    /// Render and read back. Blocking; a few ms at viewport sizes. On a GPU failure the frame is
    /// blank (and the cause is printed to stderr), never a panic.
    pub fn render(&mut self, camera: &Camera, opts: &RenderOptions, width: u32, height: u32) -> Frame {
        let (width, height) = (width.clamp(1, 8192), height.clamp(1, 8192));
        match self.gpu.render(camera, opts, width, height) {
            Ok(rgba) => Frame { width, height, rgba },
            Err(e) => {
                eprintln!("pm-render: {e}");
                Frame { width, height, rgba: vec![0; (width * height * 4) as usize] }
            }
        }
    }
    /// Part index (`PartMesh::part`) under pixel (x, y) of the last rendered frame.
    pub fn pick(&mut self, x: u32, y: u32) -> Option<usize> {
        self.gpu.pick(x, y)
    }
}

pub fn encode_png(frame: &Frame) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(
        frame.rgba.len() == (frame.width as usize) * (frame.height as usize) * 4 && frame.width > 0 && frame.height > 0,
        "frame size does not match its pixel data"
    );
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, frame.width, frame.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header()?;
        w.write_image_data(&frame.rgba)?;
    }
    Ok(out)
}
