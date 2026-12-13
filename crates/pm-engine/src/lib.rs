//! The document engine: source -> scene -> meshes -> exports. The app, the CLI, the MCP server and
//! the chat agent all drive the model through this one type. CONTRACT (T0): public signatures are
//! fixed, bodies owned by the engine thread. See docs/engine.md.
use pm_core::{Diagnostic, Param, PartMesh, Scene, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

mod clearance;
mod export;
mod mesher;
mod motion;
pub mod tools;

pub use export::rasterize;
pub use motion::{MotionResult, Pose, encode_gif, parse_section};
pub use pm_render::SectionPlane;

include!(concat!(env!("OUT_DIR"), "/examples.rs"));

/// Examples bundled from `examples/*.pmod`: (name, source).
pub fn examples() -> &'static [(&'static str, &'static str)] {
    EXAMPLES
}

pub use pm_render::ViewPreset;

pub type SharedEngine = Arc<Mutex<Engine>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Step,
    Stl,
    /// All drawings, one page per sheet.
    Pdf,
    /// One file per sheet; `export` returns the first, `export_to` writes name-1.svg, name-2.svg...
    Svg,
    Png,
}

/// Facts about the built model, for the UI status bar and for AI agents.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Summary {
    pub unit: String,
    pub bounds_min: [f64; 3],
    pub bounds_max: [f64; 3],
    pub parts: Vec<PartSummary>,
    /// Assembly tree (empty nodes for a model without assemblies still list every part).
    pub tree: Vec<TreeNode>,
    pub drawings: Vec<String>,
    pub errors: usize,
    pub warnings: usize,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct PartSummary {
    pub name: String,
    /// Assembly names above this instance (empty for a top-level part).
    pub path: Vec<String>,
    /// Component this instance was made from (the part's own name for a plain part).
    pub def: String,
    /// "brep" or "sdf".
    pub backend: String,
    pub triangles: usize,
    pub size: [f64; 3],
    pub volume: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    #[default]
    Assembly,
    /// A placed component or a plain part: a leaf with a mesh.
    Instance,
}

/// One node of the assembly tree for the UI parts list and `describe_model`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct TreeNode {
    pub name: String,
    pub kind: NodeKind,
    /// Index into `Engine::meshes()` / `scene().parts` for an instance.
    pub part: Option<usize>,
    /// Component name for an instance.
    pub def: String,
    pub children: Vec<TreeNode>,
}

pub struct Engine {
    source: String,
    locations: pm_lang::Locations,
    path: Option<PathBuf>,
    scene: Scene,
    /// The scene `meshes`/`breps` were built from (differs from `scene` while the source has errors).
    built_scene: Scene,
    meshes: Vec<PartMesh>,
    /// Per part: its shared definition (mesh, exact solid) and placement.
    insts: Vec<mesher::Inst>,
    cache: mesher::Cache,
    revision: u64,
    /// Sheet for drawings without a `sheet` line (and the default drawing).
    default_sheet: pm_core::SheetSize,
    on_change: Option<Box<dyn Fn(u64) + Send + Sync>>,
    /// Solved motion studies of the current revision.
    motion_cache: Mutex<motion::MotionCache>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self {
            source: String::new(),
            locations: Default::default(),
            path: None,
            scene: Scene::default(),
            built_scene: Scene::default(),
            meshes: vec![],
            insts: vec![],
            cache: Default::default(),
            revision: 0,
            default_sheet: pm_core::SheetSize::default(),
            on_change: None,
            motion_cache: Default::default(),
        }
    }
    pub fn shared(self) -> SharedEngine {
        Arc::new(Mutex::new(self))
    }
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let mut e = Self::new();
        e.path = Some(path.to_path_buf());
        e.set_source(std::fs::read_to_string(path)?);
        Ok(e)
    }
    pub fn save(&mut self, path: Option<&Path>) -> anyhow::Result<()> {
        if let Some(p) = path {
            self.path = Some(p.to_path_buf());
        }
        let p = self.path.clone().ok_or_else(|| anyhow::anyhow!("no file path"))?;
        Ok(std::fs::write(p, &self.source)?)
    }
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    /// Replace the source, re-evaluate and re-mesh (blocking). Bumps `revision`, fires `on_change`.
    pub fn set_source(&mut self, source: impl Into<String>) {
        self.source = source.into();
        let dir = self.path.as_deref().and_then(Path::parent).filter(|d| !d.as_os_str().is_empty());
        (self.scene, self.locations) = pm_lang::eval_with_locations(&self.source, dir);
        self.rebuild();
    }
    /// Mesh `self.scene` (reusing cached definitions), bump `revision`, fire `on_change`.
    fn rebuild(&mut self) {
        let has_errors = self.scene.diagnostics.iter().any(|d| d.severity == pm_core::Severity::Error);
        // With errors, keep the last good meshes so the viewport never goes blank.
        if !(has_errors && self.meshes.iter().any(|m| !m.mesh.is_empty())) {
            let built = mesher::build_all(&self.scene.parts, &mut self.cache, &self.insts, &mut self.meshes);
            for b in &built {
                if let Some(w) = &b.warning {
                    let span = self.locations.location(b.pm.part, b.inst.def.operand.as_deref());
                    let mut warning = Diagnostic::warning(w.clone(), span);
                    pm_lang::fill_positions(&self.source, std::slice::from_mut(&mut warning));
                    self.scene.diagnostics.push(warning);
                }
            }
            (self.meshes, self.insts) = built.into_iter().map(|b| (b.pm, b.inst)).unzip();
            self.built_scene = self.scene.clone();
        }
        self.revision += 1;
        if let Some(f) = &self.on_change {
            f(self.revision);
        }
    }
    /// Rewrite one param literal in the source, then as `set_source`.
    pub fn set_param(&mut self, name: &str, value: Value) -> anyhow::Result<()> {
        let src = pm_lang::set_param(&self.source, name, &value).map_err(anyhow::Error::msg)?;
        self.set_source(src);
        Ok(())
    }
    pub fn params(&self) -> &[Param] {
        &self.scene.params
    }
    pub fn scene(&self) -> &Scene {
        &self.scene
    }
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.scene.diagnostics
    }
    /// One mesh per part of the current revision (B-rep tessellation when exact build works, SDF
    /// mesh otherwise).
    pub fn meshes(&self) -> &[PartMesh] {
        &self.meshes
    }
    /// Increments on every change to source or params.
    /// The sheet used by drawings that have no `sheet` line (Letter unless changed).
    pub fn default_sheet(&self) -> pm_core::SheetSize {
        self.default_sheet
    }
    /// Change that default; bumps `revision` and fires `on_change` so sheets are redrawn.
    pub fn set_default_sheet(&mut self, sheet: pm_core::SheetSize) {
        if self.default_sheet != sheet {
            self.default_sheet = sheet;
            self.revision += 1;
            if let Some(f) = &self.on_change {
                f(self.revision);
            }
        }
    }
    /// Run `f` with `size` as the default sheet for this call only (no revision bump, no
    /// `on_change`); `None` keeps the engine's default.
    pub fn with_sheet<R>(&mut self, size: Option<pm_core::SheetSize>, f: impl FnOnce(&Engine) -> R) -> R {
        let keep = self.default_sheet;
        self.default_sheet = size.unwrap_or(keep);
        let r = f(self);
        self.default_sheet = keep;
        r
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Called (on the mutating thread) after every change; the app uses it to refresh the UI when
    /// an agent edits the model.
    pub fn set_on_change(&mut self, f: impl Fn(u64) + Send + Sync + 'static) {
        self.on_change = Some(Box::new(f));
    }
    /// Facts about the current build (volumes in unit^3). Error/warning counts are for the current source.
    pub fn summary(&self) -> Summary {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        let mut parts = Vec::new();
        for pm in &self.meshes {
            let (mut size, mut any) = ([0.0; 3], false);
            if let Some(b) = pm.mesh.aabb() {
                any = true;
                for i in 0..3 {
                    lo[i] = lo[i].min(b.min[i] as f64);
                    hi[i] = hi[i].max(b.max[i] as f64);
                    size[i] = (b.max[i] - b.min[i]) as f64;
                }
            }
            let _ = any;
            parts.push(PartSummary {
                name: pm.name.clone(),
                path: self.built_scene.parts.get(pm.part).map(|p| p.path.clone()).unwrap_or_default(),
                def: self.built_scene.parts.get(pm.part).map(|p| p.def.clone()).unwrap_or_default(),
                backend: if pm.backend == pm_core::Backend::Brep { "brep" } else { "sdf" }.into(),
                triangles: pm.mesh.indices.len() / 3,
                size,
                volume: mesher::volume(&pm.mesh).abs(),
            });
        }
        if lo[0] > hi[0] {
            lo = [0.0; 3];
            hi = [0.0; 3];
        }
        let count = |s| self.scene.diagnostics.iter().filter(|d| d.severity == s).count();
        Summary {
            unit: self.built_scene.unit.name().into(),
            bounds_min: lo,
            bounds_max: hi,
            parts,
            tree: self.tree(),
            drawings: self.drawing_names(),
            errors: count(pm_core::Severity::Error),
            warnings: count(pm_core::Severity::Warning),
        }
    }
    /// Export bytes. `drawing` names one drawing for Pdf/Svg (all when `None`).
    pub fn export(&self, format: ExportFormat, drawing: Option<&str>) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(
            self.meshes.iter().any(|m| !m.mesh.is_empty()),
            "the model has no geometry to export; check the diagnostics with `get_source`"
        );
        match format {
            ExportFormat::Step => {
                // Instances are named by their path ("table/leg 1"). The exact solid is the shared
                // definition's when the instance sits at the origin, else rebuilt in place.
                let named: Vec<pm_core::Part> = self
                    .built_scene
                    .parts
                    .iter()
                    .map(|p| {
                        let mut p = p.clone();
                        if !p.path.is_empty() {
                            p.name = format!("{}/{}", p.path.join("/"), p.name);
                        }
                        p
                    })
                    .collect();
                // Move the definition's cached exact solid; never rebuild it (a rebuild redoes every
                // boolean, once per instance, and can wait out the whole B-rep cap each time).
                let placed: Vec<Option<pm_brep::Brep>> = self
                    .insts
                    .iter()
                    .map(|i| match &i.def.brep {
                        Some(b) if !i.is_identity() => pm_brep::place(b, &i.xf),
                        _ => None,
                    })
                    .collect();
                let parts: Vec<pm_brep::StepPart> = named
                    .iter()
                    .zip(&self.meshes)
                    .zip(self.insts.iter().zip(&placed))
                    .filter(|((_, m), _)| !m.mesh.is_empty())
                    .map(|((part, m), (i, own))| pm_brep::StepPart { part, brep: if i.is_identity() { i.def.brep.as_ref() } else { own.as_ref() }, mesh: &m.mesh })
                    .collect();
                Ok(pm_brep::write_step(&parts, self.built_scene.unit)?.into_bytes())
            }
            ExportFormat::Stl => {
                let meshes: Vec<&pm_core::Mesh> = self.meshes.iter().map(|m| &m.mesh).collect();
                Ok(export::stl(&meshes, self.built_scene.unit.to_mm()))
            }
            ExportFormat::Pdf => pm_sheet::to_pdf(&self.sheets(drawing)?),
            ExportFormat::Svg => {
                let svgs = self.svg_sheets(drawing)?;
                Ok(svgs.into_iter().next().unwrap_or_default().into_bytes())
            }
            ExportFormat::Png => self.render_png(ViewPreset::Iso, 1600, 1200),
        }
    }
    pub fn export_to(&self, format: ExportFormat, drawing: Option<&str>, path: &Path) -> anyhow::Result<Vec<PathBuf>> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        if format == ExportFormat::Svg {
            let svgs = self.svg_sheets(drawing)?;
            if svgs.len() > 1 {
                let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "sheet".into());
                let ext = path.extension().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "svg".into());
                let mut out = vec![];
                for (i, s) in svgs.iter().enumerate() {
                    let p = path.with_file_name(format!("{stem}-{}.{ext}", i + 1));
                    std::fs::write(&p, s)?;
                    out.push(p);
                }
                return Ok(out);
            }
        }
        std::fs::write(path, self.export(format, drawing)?)?;
        Ok(vec![path.to_path_buf()])
    }
    /// Shaded PNG of the model from a preset view (own offscreen renderer).
    pub fn render_png(&self, view: ViewPreset, width: u32, height: u32) -> anyhow::Result<Vec<u8>> {
        self.render_static(view, width, height, None)
    }
    fn render_static(&self, view: ViewPreset, width: u32, height: u32, section: Option<SectionPlane>) -> anyhow::Result<Vec<u8>> {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        // Frame what stays visible: each part's box cut back to the kept side of the section.
        for b in self.meshes.iter().filter_map(|m| m.mesh.aabb()).filter_map(|b| section_box(b, section)) {
            for i in 0..3 {
                lo[i] = lo[i].min(b.min[i]);
                hi[i] = hi[i].max(b.max[i]);
            }
        }
        anyhow::ensure!(lo[0] <= hi[0], "the model has no geometry to render; check the diagnostics with `get_source`");
        let camera = pm_render::Camera::preset(view, pm_core::Aabb { min: lo, max: hi });
        let mut r = pm_render::Renderer::new()?;
        r.set_meshes(&self.meshes);
        let opts = pm_render::RenderOptions { backdrop: pm_render::Backdrop::Light, section, ..Default::default() };
        pm_render::encode_png(&r.render(&camera, &opts, width.clamp(16, 4096), height.clamp(16, 4096)))
    }
}

/// `b` cut back to the side of `section` that stays visible (`dot(p, n) <= offset`); `None` when
/// none of it does. Exact for axis-aligned planes; any other plane keeps or drops the whole box.
pub(crate) fn section_box(b: pm_core::Aabb, section: Option<SectionPlane>) -> Option<pm_core::Aabb> {
    let Some(s) = section.filter(|s| s.normal.is_finite() && s.offset.is_finite() && s.normal.length_squared() > 1e-12) else { return Some(b) };
    let n = s.normal;
    let axes: Vec<usize> = (0..3).filter(|&i| n[i] != 0.0).collect();
    let (mut lo, mut hi) = (b.min, b.max);
    if let [k] = axes[..] {
        let cut = s.offset / n[k];
        if n[k] > 0.0 {
            hi[k] = hi[k].min(cut);
        } else {
            lo[k] = lo[k].max(cut);
        }
        return (lo[k] <= hi[k]).then_some(pm_core::Aabb { min: lo, max: hi });
    }
    let kept = (0..8).any(|c| {
        let p = glam::Vec3::new(if c & 1 == 0 { lo[0] } else { hi[0] }, if c & 2 == 0 { lo[1] } else { hi[1] }, if c & 4 == 0 { lo[2] } else { hi[2] });
        p.dot(n) <= s.offset
    });
    kept.then_some(b)
}

/// CONTRACT (T20): sketch and param editing. Every method rewrites the source through pm-lang and
/// rebuilds, like `set_param`.
impl Engine {
    /// The assembly tree: top-level parts and assemblies in source order; each assembly lists its
    /// sub-assemblies and instances. Instance nodes carry the part index (into `meshes()`).
    pub fn tree(&self) -> Vec<TreeNode> {
        fn slot<'a>(nodes: &'a mut Vec<TreeNode>, name: &str) -> &'a mut TreeNode {
            let at = nodes.iter().position(|n| n.kind == NodeKind::Assembly && n.name == name).unwrap_or_else(|| {
                nodes.push(TreeNode { name: name.into(), kind: NodeKind::Assembly, ..Default::default() });
                nodes.len() - 1
            });
            &mut nodes[at]
        }
        let mut roots: Vec<TreeNode> = vec![];
        for (i, p) in self.built_scene.parts.iter().enumerate() {
            let mut level = &mut roots;
            for a in &p.path {
                level = &mut slot(level, a).children;
            }
            let def = if p.def.is_empty() { p.name.clone() } else { p.def.clone() };
            level.push(TreeNode { name: p.name.clone(), kind: NodeKind::Instance, part: Some(i), def, children: vec![] });
        }
        roots
    }
    /// Definitions meshed so far (cache misses); instances and unchanged definitions add nothing.
    pub fn mesh_builds(&self) -> usize {
        self.cache.builds
    }
    pub fn sketches(&self) -> Vec<pm_core::SketchDoc> {
        pm_lang::sketches(self.source())
    }
    pub fn update_sketch(&mut self, doc: &pm_core::SketchDoc) -> anyhow::Result<()> {
        let src = pm_lang::write_sketch(self.source(), doc).map_err(anyhow::Error::msg)?;
        self.set_source(src);
        Ok(())
    }
    pub fn add_param(&mut self, name: &str, value: &Value, kind: &pm_core::ParamKind, doc: &str) -> anyhow::Result<()> {
        let src = pm_lang::add_param(self.source(), name, value, kind, doc).map_err(anyhow::Error::msg)?;
        self.set_source(src);
        Ok(())
    }
    pub fn rename_param(&mut self, old: &str, new: &str) -> anyhow::Result<()> {
        let src = pm_lang::rename_param(self.source(), old, new).map_err(anyhow::Error::msg)?;
        self.set_source(src);
        Ok(())
    }
    pub fn remove_param(&mut self, name: &str) -> anyhow::Result<()> {
        let src = pm_lang::remove_param(self.source(), name).map_err(anyhow::Error::msg)?;
        self.set_source(src);
        Ok(())
    }
    /// Append source text (a new `let`, `part` or `assembly` written by a design tool) and rebuild.
    pub fn append_code(&mut self, code: &str) {
        let mut src = self.source().to_string();
        if !src.ends_with('\n') {
            src.push('\n');
        }
        src.push_str(code);
        if !src.ends_with('\n') {
            src.push('\n');
        }
        self.set_source(src);
    }
}

#[cfg(test)]
mod tests;
