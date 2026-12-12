//! Exports: STL, drawings (sheets, SVG, PDF, PNG raster).
use crate::Engine;
use pm_core::{DraftStyle, DrawingSpec, Mesh, SheetSize, ViewKind, ViewSpec};
use pm_sheet::{Sheet, SheetMeta};

pub fn stl(meshes: &[&Mesh], scale: f64) -> Vec<u8> {
    let tris: u32 = meshes.iter().map(|m| (m.indices.len() / 3) as u32).sum();
    let mut out = vec![0u8; 80];
    let head = b"paramod STL (mm)";
    out[..head.len()].copy_from_slice(head);
    out.extend_from_slice(&tris.to_le_bytes());
    for m in meshes {
        let p = |i: u32| {
            let v = m.positions.get(i as usize).copied().unwrap_or([0.0; 3]);
            [v[0] as f64 * scale, v[1] as f64 * scale, v[2] as f64 * scale]
        };
        for t in m.indices.chunks_exact(3) {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let mut n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if l > 0.0 {
                n = [n[0] / l, n[1] / l, n[2] / l];
            }
            for v in n.iter().chain(a.iter()).chain(b.iter()).chain(c.iter()) {
                out.extend_from_slice(&(*v as f32).to_le_bytes());
            }
            out.extend_from_slice(&[0, 0]);
        }
    }
    out
}

fn default_spec(title: &str) -> DrawingSpec {
    let view = |kind, hidden| ViewSpec { kind, label: None, scale: None, hidden_lines: hidden, dims: pm_core::DimMode::Auto };
    DrawingSpec {
        name: "default".into(),
        title: title.into(),
        sheet: SheetSize::A3,
        scale: None,
        style: DraftStyle::Mechanical,
        views: vec![view(ViewKind::Front, true), view(ViewKind::Top, true), view(ViewKind::Right, true), view(ViewKind::Iso, false)],
        notes: vec![],
    }
}

impl Engine {
    pub fn drawing_names(&self) -> Vec<String> {
        if self.built_scene.drawings.is_empty() {
            if self.meshes.iter().any(|m| !m.mesh.is_empty()) { vec!["default".into()] } else { vec![] }
        } else {
            self.built_scene.drawings.iter().map(|d| d.name.clone()).collect()
        }
    }

    /// Laid-out sheets for one named drawing, or for all (a default drawing when the model has none).
    pub fn sheets(&self, drawing: Option<&str>) -> anyhow::Result<Vec<Sheet>> {
        anyhow::ensure!(self.meshes.iter().any(|m| !m.mesh.is_empty()), "the model has no geometry to draw; fix the errors in `get_source` first");
        let project = self.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "paramod".into());
        let all: Vec<DrawingSpec> = if self.built_scene.drawings.is_empty() { vec![default_spec(&project)] } else { self.built_scene.drawings.clone() };
        let chosen: Vec<&DrawingSpec> = match drawing {
            Some(n) => {
                let v: Vec<_> = all.iter().filter(|d| d.name == n).collect();
                anyhow::ensure!(!v.is_empty(), "no drawing named `{n}`; available: {}", all.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", "));
                v
            }
            None => all.iter().collect(),
        };
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let count = chosen.len();
        let mut sheets = Vec::new();
        for (i, spec) in chosen.into_iter().enumerate() {
            // a drawing shows the part it is named after; if none matches (default sheet), everything
            let named: Vec<_> = self.meshes.iter().filter(|m| m.name == spec.name && !m.mesh.is_empty()).cloned().collect();
            let shown: &[pm_core::PartMesh] = if named.is_empty() { &self.meshes } else { &named };
            let views: Vec<_> = spec.views.iter().map(|v| pm_draft::project(shown, v)).collect();
            let approx = shown.iter().any(|m| m.backend != pm_core::Backend::Brep && !m.mesh.is_empty());
            let meta = SheetMeta { project: project.clone(), date: date.clone(), unit: self.built_scene.unit, sheet_no: i + 1, sheet_count: count, approx, bom: vec![] };
            if approx {
                let mut spec = spec.clone();
                spec.notes.push("Dimensions approximate (meshed geometry)".into());
                sheets.push(pm_sheet::layout(&spec, &views, &meta));
            } else {
                sheets.push(pm_sheet::layout(spec, &views, &meta));
            }
        }
        Ok(sheets)
    }

    pub fn svg_sheets(&self, drawing: Option<&str>) -> anyhow::Result<Vec<String>> {
        Ok(self.sheets(drawing)?.iter().map(pm_sheet::to_svg).collect())
    }

    /// Rasterise one sheet (1-based) to PNG, `width_px` wide, white paper.
    pub fn render_sheet_png(&self, drawing: Option<&str>, sheet: usize, width_px: u32) -> anyhow::Result<Vec<u8>> {
        let svgs = self.svg_sheets(drawing)?;
        anyhow::ensure!(sheet >= 1 && sheet <= svgs.len(), "sheet {sheet} does not exist; there are {} sheet(s)", svgs.len());
        rasterize(&svgs[sheet - 1], width_px)
    }
}

pub fn rasterize(svg: &str, width_px: u32) -> anyhow::Result<Vec<u8>> {
    let mut opt = resvg::usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = resvg::usvg::Tree::from_str(svg, &opt).map_err(|e| anyhow::anyhow!("svg parse failed: {e}"))?;
    let size = tree.size();
    let scale = width_px.clamp(100, 8000) as f32 / size.width();
    let (w, h) = ((size.width() * scale).ceil() as u32, (size.height() * scale).ceil() as u32);
    let mut pix = resvg::tiny_skia::Pixmap::new(w.max(1), h.max(1)).ok_or_else(|| anyhow::anyhow!("bad raster size"))?;
    pix.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pix.as_mut());
    pm_render::encode_png(&pm_render::Frame { width: w, height: h, rgba: pix.data().to_vec() })
}
