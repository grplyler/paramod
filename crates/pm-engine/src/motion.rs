//! Motion wiring (docs/motion.md "Engine API"): part-to-body map, mass properties, kinematic and
//! dynamic runs cached per revision, hand poses, per-part transforms, and renders at a motion time
//! with an optional section plane.
use crate::{Engine, ViewPreset};
use glam::{DMat3, DMat4, DVec3, Mat4};
use pm_core::{Aabb, Mechanism, MassProps, Material, MotionFrame, MotionStudy, StudyKind};
use pm_render::SectionPlane;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// A solved study: every frame plus what the engine derived from it.
#[derive(Clone, Debug)]
pub struct MotionResult {
    pub mechanism: String,
    pub study: MotionStudy,
    pub frames: Vec<MotionFrame>,
    /// Effort each driver supplies per frame (`efforts[driver][frame]`, N·m or N). Kinematic
    /// studies only; empty for dynamic ones (their drivers are motors).
    pub efforts: Vec<Vec<f64>>,
    /// Free degrees of freedom of the mechanism as built.
    pub mobility: usize,
    pub solve_ms: f64,
    /// Largest constraint residual over all frames (model units).
    pub max_residual: f64,
    /// Per `Engine::meshes()` entry: the body that carries it (None = ground).
    pub part_body: Vec<Option<usize>>,
    /// Things the engine had to assume (zero-volume bodies, skipped colliders).
    pub notes: Vec<String>,
}

impl MotionResult {
    /// Frame index nearest to `t` seconds (clamped).
    pub fn frame_at(&self, t: f64) -> usize {
        let i = (t * self.study.fps).round();
        if !i.is_finite() || i < 0.0 { 0 } else { (i as usize).min(self.frames.len().saturating_sub(1)) }
    }
    /// One transform per `Engine::meshes()` entry for frame `frame` (identity for the ground).
    pub fn part_transforms(&self, frame: usize) -> Vec<Mat4> {
        let Some(f) = self.frames.get(frame.min(self.frames.len().saturating_sub(1))) else { return vec![Mat4::IDENTITY; self.part_body.len()] };
        body_transforms(&self.part_body, f)
    }
}

fn body_transforms(part_body: &[Option<usize>], f: &MotionFrame) -> Vec<Mat4> {
    part_body
        .iter()
        .map(|b| match b.and_then(|b| f.bodies.get(b)) {
            Some(a) => DMat4::from(*a).as_mat4(),
            None => Mat4::IDENTITY,
        })
        .collect()
}

/// A hand-posed mechanism (`Engine::pose`).
#[derive(Clone, Debug)]
pub struct Pose {
    pub frame: MotionFrame,
    /// One transform per `Engine::meshes()` entry.
    pub part_transforms: Vec<Mat4>,
}

/// Motion cache: results of this revision by study name.
#[derive(Default)]
pub(crate) struct MotionCache {
    revision: u64,
    map: HashMap<String, Arc<MotionResult>>,
}

fn default_density(m: Material) -> f64 {
    match m {
        Material::Metal => 7850.0,
        Material::Plastic => 1200.0,
        Material::Wood => 600.0,
        Material::Glass => 2500.0,
        Material::Matte => 1000.0,
    }
}

/// Parse `x=12.5`, `-y=3` is not needed: `axis=offset` plus optional `,flip`, `,nocaps`, `,hatch`.
/// The offset is in model units; the half-space beyond it (along the axis) is hidden.
pub fn parse_section(s: &str) -> anyhow::Result<SectionPlane> {
    let mut it = s.split(',').map(str::trim);
    let head = it.next().unwrap_or("");
    let (axis, off) = head.split_once('=').ok_or_else(|| anyhow::anyhow!("section `{s}`: expected AXIS=OFFSET, like x=12.5"))?;
    let axis = match axis.trim().to_ascii_lowercase().as_str() {
        "x" => 0,
        "y" => 1,
        "z" => 2,
        o => anyhow::bail!("section axis `{o}`: use x, y or z"),
    };
    let off: f32 = off.trim().parse().map_err(|_| anyhow::anyhow!("section offset `{off}` is not a number"))?;
    let mut p = SectionPlane::axis(axis, off);
    for flag in it {
        match flag {
            "flip" => {
                p.normal = -p.normal;
                p.offset = -p.offset;
            }
            "nocaps" => p.caps = false,
            "hatch" => p.hatch = true,
            "" => {}
            o => anyhow::bail!("section flag `{o}`: use flip, nocaps or hatch"),
        }
    }
    Ok(p)
}

/// Volume, first moment and second moment (all about the origin) of a closed triangle mesh.
fn mesh_moments(m: &pm_core::Mesh, scale: f64) -> (f64, DVec3, DMat3) {
    let p = |i: u32| m.positions.get(i as usize).map(|v| DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64) * scale).unwrap_or(DVec3::ZERO);
    let (mut vol, mut first, mut second) = (0.0, DVec3::ZERO, DMat3::ZERO);
    for t in m.indices.chunks_exact(3) {
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let v = a.dot(b.cross(c)) / 6.0;
        let s = a + b + c;
        vol += v;
        first += s * (v / 4.0);
        let outer = |u: DVec3, w: DVec3| DMat3::from_cols(u * w.x, u * w.y, u * w.z);
        second += (outer(a, a) + outer(b, b) + outer(c, c) + outer(s, s)) * (v / 20.0);
    }
    (vol, first, second)
}

impl Engine {
    pub fn mechanisms(&self) -> &[Mechanism] {
        &self.built_scene.mechanisms
    }
    /// `(mechanism name, study)` of the built scene.
    pub fn motions(&self) -> &[(String, MotionStudy)] {
        &self.built_scene.motions
    }
    fn mechanism_named(&self, name: &str) -> anyhow::Result<&Mechanism> {
        let ms = self.mechanisms();
        if name.is_empty() && ms.len() == 1 {
            return Ok(&ms[0]);
        }
        ms.iter().find(|m| m.name == name).ok_or_else(|| {
            let known: Vec<&str> = ms.iter().map(|m| m.name.as_str()).collect();
            if known.is_empty() { anyhow::anyhow!("the model has no `mechanism` block") } else { anyhow::anyhow!("no mechanism named `{name}`; available: {}", known.join(", ")) }
        })
    }
    fn study_named(&self, name: &str) -> anyhow::Result<(&Mechanism, &MotionStudy)> {
        let ms = self.motions();
        let hit = if name.is_empty() { ms.first() } else { ms.iter().find(|(_, s)| s.name == name) };
        match hit {
            Some((mech, st)) => Ok((self.mechanism_named(mech)?, st)),
            None if ms.is_empty() => anyhow::bail!("the model has no `motion` block"),
            None => anyhow::bail!("no motion study named `{name}`; available: {}", ms.iter().map(|(_, s)| s.name.as_str()).collect::<Vec<_>>().join(", ")),
        }
    }
    /// Free degrees of freedom of a mechanism (empty name = the only one).
    pub fn mobility(&self, mechanism: &str) -> anyhow::Result<usize> {
        Ok(pm_motion::mobility(self.mechanism_named(mechanism)?))
    }
    fn unit_m(&self) -> f64 {
        self.built_scene.unit.to_mm() / 1000.0
    }
    /// Per `meshes()` entry: the body that carries it.
    fn part_body(&self, mech: &Mechanism) -> Vec<Option<usize>> {
        self.meshes.iter().map(|m| mech.bodies.iter().position(|b| b.parts.contains(&m.part))).collect()
    }
    /// Mass properties per body from mesh volume, density and unit. Bodies with no usable volume
    /// get a token mass (and a note) so that dynamics stay well posed.
    pub fn mass_props(&self, mech: &Mechanism) -> (Vec<MassProps>, Vec<String>) {
        let um = self.unit_m();
        let mut notes = vec![];
        let props = mech
            .bodies
            .iter()
            .map(|b| {
                let (mut mass, mut first, mut second) = (0.0, DVec3::ZERO, DMat3::ZERO);
                let (mut sum, mut n) = (DVec3::ZERO, 0usize);
                for pm in self.meshes.iter().filter(|m| b.parts.contains(&m.part)) {
                    let (v, f, s) = mesh_moments(&pm.mesh, um);
                    let rho = self.built_scene.densities.get(pm.part).copied().filter(|d| *d > 0.0).unwrap_or_else(|| default_density(pm.material));
                    let k = if v < 0.0 { -rho } else { rho };
                    mass += v.abs() * rho;
                    first += f * k;
                    second += s * k;
                    for p in &pm.mesh.positions {
                        sum += DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
                        n += 1;
                    }
                }
                if mass > 1e-12 && mass.is_finite() {
                    let com = first / mass;
                    // Second moment about the centre of mass, then the inertia tensor.
                    let c = second - DMat3::from_cols(com * (mass * com.x), com * (mass * com.y), com * (mass * com.z));
                    let tr = c.x_axis.x + c.y_axis.y + c.z_axis.z;
                    let inertia = DMat3::from_diagonal(DVec3::splat(tr)) - c;
                    MassProps { mass, com: com / um, inertia }
                } else {
                    notes.push(format!("body `{}` has no closed volume; using a token mass of 1 g", b.name));
                    let com = if n > 0 { sum / n as f64 } else { DVec3::ZERO };
                    MassProps { mass: 1e-3, com, inertia: DMat3::from_diagonal(DVec3::splat(1e-9)) }
                }
            })
            .collect();
        (props, notes)
    }

    /// Solve a study (empty name = the first one). Cached until the next revision.
    pub fn run_motion(&self, study: &str) -> anyhow::Result<Arc<MotionResult>> {
        let (mech, st) = self.study_named(study)?;
        let key = st.name.clone();
        {
            let mut c = self.motion_cache.lock().unwrap_or_else(|e| e.into_inner());
            if c.revision != self.revision {
                c.map.clear();
                c.revision = self.revision;
            }
            if let Some(r) = c.map.get(&key) {
                return Ok(r.clone());
            }
        }
        let t0 = Instant::now();
        let part_body = self.part_body(mech);
        let um = self.unit_m();
        let (masses, mut notes) = self.mass_props(mech);
        let mobility = pm_motion::mobility(mech);
        let (frames, efforts) = match st.kind {
            StudyKind::Kinematic => {
                let frames = pm_motion::run(mech, st).map_err(|e| anyhow::anyhow!("{e}"))?;
                let efforts = pm_motion::driver_efforts(mech, st, &frames, &masses, um);
                (frames, efforts)
            }
            StudyKind::Dynamic => {
                // Only modest meshes collide: convex decomposition of a big concave mesh is slow.
                const MAX_TRIS: usize = 4000;
                let mut colliders: Vec<Vec<&pm_core::Mesh>> = vec![vec![]; mech.bodies.len()];
                for pm in &self.meshes {
                    let Some(bi) = mech.bodies.iter().position(|b| b.parts.contains(&pm.part)) else { continue };
                    if pm.mesh.is_empty() {
                        continue;
                    }
                    if pm.mesh.indices.len() / 3 > MAX_TRIS {
                        notes.push(format!("part `{}` has {} triangles; left out of collisions", pm.name, pm.mesh.indices.len() / 3));
                    } else {
                        colliders[bi].push(&pm.mesh);
                    }
                }
                // Sub-steps of at most 1/16000 s: impulse joints under kN gas loads open up ~1/substeps^2.
                let substeps = (16000.0 / st.fps.max(1.0)).ceil().clamp(8.0, 64.0) as u32;
                let opts = pm_sim::SimOptions { unit_m: um, substeps, ..Default::default() };
                let frames = pm_sim::simulate(mech, st, &masses, &colliders, &opts).map_err(|e| anyhow::anyhow!("{e}"))?;
                (frames, vec![])
            }
        };
        let max_residual = frames.iter().map(|f| f.residual).fold(0.0, f64::max);
        let r = Arc::new(MotionResult {
            mechanism: mech.name.clone(),
            study: st.clone(),
            frames,
            efforts,
            mobility,
            solve_ms: t0.elapsed().as_secs_f64() * 1000.0,
            max_residual,
            part_body,
            notes,
        });
        let mut c = self.motion_cache.lock().unwrap_or_else(|e| e.into_inner());
        if c.revision == self.revision {
            c.map.insert(key, r.clone());
        }
        Ok(r)
    }

    /// Pose a mechanism by hand: joint values by name (radians for revolutes, model units for
    /// sliders). Joints not named follow the constraints. `guess` (the previous pose's frame)
    /// keeps a dragged mechanism on the same assembly branch.
    pub fn pose(&self, mechanism: &str, values: &[(&str, f64)]) -> anyhow::Result<Pose> {
        self.pose_from(mechanism, values, None)
    }
    pub fn pose_from(&self, mechanism: &str, values: &[(&str, f64)], guess: Option<&MotionFrame>) -> anyhow::Result<Pose> {
        let mech = self.mechanism_named(mechanism)?;
        let driven = values
            .iter()
            .map(|(n, v)| mech.joints.iter().position(|j| j.name == *n).map(|i| (i, *v)).ok_or_else(|| anyhow::anyhow!("mechanism `{}` has no joint `{n}`", mech.name)))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let frame = pm_motion::solve(mech, &driven, guess).map_err(|e| anyhow::anyhow!("{e}"))?;
        let part_transforms = body_transforms(&self.part_body(mech), &frame);
        Ok(Pose { frame, part_transforms })
    }

    /// Bounds of every mesh over the whole study (so a camera framed on it never clips the motion).
    fn motion_bounds(&self, r: &MotionResult, section: Option<SectionPlane>) -> Option<Aabb> {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let step = (r.frames.len() / 48).max(1);
        let boxes: Vec<Option<Aabb>> = self.meshes.iter().map(|m| m.mesh.aabb()).collect();
        for fi in (0..r.frames.len()).step_by(step).chain(std::iter::once(r.frames.len().saturating_sub(1))) {
            let xf = r.part_transforms(fi);
            for (b, t) in boxes.iter().zip(&xf) {
                let Some(b) = b else { continue };
                // The part's box where it is at this frame, cut back to the visible side.
                let (mut plo, mut phi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for c in 0..8 {
                    let p = glam::Vec3::new(if c & 1 == 0 { b.min[0] } else { b.max[0] }, if c & 2 == 0 { b.min[1] } else { b.max[1] }, if c & 4 == 0 { b.min[2] } else { b.max[2] });
                    let q = t.transform_point3(p);
                    for i in 0..3 {
                        plo[i] = plo[i].min(q[i]);
                        phi[i] = phi[i].max(q[i]);
                    }
                }
                let Some(pb) = crate::section_box(Aabb { min: plo, max: phi }, section) else { continue };
                for i in 0..3 {
                    lo[i] = lo[i].min(pb.min[i]);
                    hi[i] = hi[i].max(pb.max[i]);
                }
            }
        }
        (lo[0] <= hi[0]).then_some(Aabb { min: lo, max: hi })
    }

    /// Shaded PNG at an optional motion time `(study, seconds)` and an optional section plane.
    /// The camera frames the whole motion, so successive times share one view.
    pub fn render_png_at(&self, view: ViewPreset, width: u32, height: u32, motion: Option<(&str, f64)>, section: Option<SectionPlane>) -> anyhow::Result<Vec<u8>> {
        let Some((study, t)) = motion else { return self.render_static(view, width, height, section) };
        let r = self.run_motion(study)?;
        let fi = r.frame_at(t);
        let mut out = None;
        self.render_motion_frames(view, width, height, &r, &[fi], section, |_, f| {
            out = Some(pm_render::encode_png(&f)?);
            Ok(())
        })?;
        out.ok_or_else(|| anyhow::anyhow!("nothing rendered"))
    }

    /// Render the listed frames of a solved study with one renderer (geometry uploaded once);
    /// `sink(i, frame)` gets the i-th requested frame.
    pub fn render_motion_frames(
        &self,
        view: ViewPreset,
        width: u32,
        height: u32,
        r: &MotionResult,
        frames: &[usize],
        section: Option<SectionPlane>,
        mut sink: impl FnMut(usize, pm_render::Frame) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let bounds = self.motion_bounds(r, section).ok_or_else(|| anyhow::anyhow!("the model has no geometry to render; check the diagnostics with `get_source`"))?;
        let camera = pm_render::Camera::preset(view, bounds);
        let mut rend = pm_render::Renderer::new()?;
        rend.set_meshes(&self.meshes);
        let opts = pm_render::RenderOptions { backdrop: pm_render::Backdrop::Light, section, ..Default::default() };
        let (w, h) = (width.clamp(16, 4096), height.clamp(16, 4096));
        for (i, &fi) in frames.iter().enumerate() {
            rend.set_part_transforms(&r.part_transforms(fi));
            sink(i, rend.render(&camera, &opts, w, h))?;
        }
        Ok(())
    }
}

/// Encode RGBA frames as a looping GIF at `fps`.
pub fn encode_gif(frames: &[pm_render::Frame], fps: f64) -> anyhow::Result<Vec<u8>> {
    let first = frames.first().ok_or_else(|| anyhow::anyhow!("no frames to encode"))?;
    let (w, h) = (u16::try_from(first.width)?, u16::try_from(first.height)?);
    let mut out = Vec::new();
    {
        let mut enc = gif::Encoder::new(&mut out, w, h, &[])?;
        enc.set_repeat(gif::Repeat::Infinite)?;
        let delay = (100.0 / fps.max(1.0)).round().clamp(2.0, 100.0) as u16;
        for f in frames {
            anyhow::ensure!(f.width == first.width && f.height == first.height, "frames differ in size");
            let mut px = f.rgba.clone();
            let mut g = gif::Frame::from_rgba_speed(w, h, &mut px, 10);
            g.delay = delay;
            enc.write_frame(&g)?;
        }
    }
    Ok(out)
}

impl Engine {
    /// Encode as we render. Only one uncompressed image is resident at a time.
    pub(crate) fn motion_gif(&self, study: &str, view: ViewPreset, w: u32, h: u32, count: usize) -> anyhow::Result<Vec<u8>> {
        let r = self.run_motion(study)?;
        let n = count.min(r.frames.len()).min((r.study.duration * 50.0).floor().max(2.0) as usize);
        anyhow::ensure!(n >= 2, "GIF export needs at least two motion frames");
        let indices: Vec<_> = (0..n).map(|k| k * (r.frames.len() - 1) / (n - 1)).collect();
        let mut out = Vec::new();
        {
            let mut enc = gif::Encoder::new(&mut out, w as u16, h as u16, &[])?;
            enc.set_repeat(gif::Repeat::Infinite)?;
            let ticks = r.study.duration * 100.0 / n as f64;
            self.render_motion_frames(view, w, h, &r, &indices, None, |i, mut f| {
                let mut frame = gif::Frame::from_rgba_speed(w as u16, h as u16, &mut f.rgba, 10);
                frame.delay = (((i + 1) as f64 * ticks).round() - (i as f64 * ticks).round()).clamp(2.0, 65535.0) as u16;
                enc.write_frame(&frame)?;
                Ok(())
            })?;
        }
        Ok(out)
    }
}
