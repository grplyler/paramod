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

/// "caster 2" -> "caster": an instance name without its trailing number.
fn base_name(s: &str) -> &str {
    match s.rsplit_once(' ') {
        Some((b, n)) if !b.is_empty() && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => b,
        _ => s,
    }
}

fn default_spec(title: &str) -> DrawingSpec {
    let view = |kind, hidden| ViewSpec { kind, label: None, scale: None, hidden_lines: hidden, dims: pm_core::DimMode::Auto };
    DrawingSpec {
        name: "default".into(),
        title: title.into(),
        sheet: SheetSize::default(),
        sheet_set: false,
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
        let mut all: Vec<DrawingSpec> = if self.built_scene.drawings.is_empty() { vec![default_spec(&project)] } else { self.built_scene.drawings.clone() };
        for d in all.iter_mut().filter(|d| !d.sheet_set) {
            d.sheet = self.default_sheet;
        }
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
        let edits = pm_sheet::manual::read(self.source())?;
        let mut occurrences = std::collections::HashMap::new();
        for (i, spec) in chosen.into_iter().enumerate() {
            let page = occurrences.entry(&spec.name).or_insert(0);
            let edit = edits.get(&spec.name).and_then(|pages| pages.get(page)).cloned().unwrap_or_default();
            *page += 1;
            let (shown, bom) = self.drawn(&spec.name);
            let shown: &[pm_core::PartMesh] = &shown;
            let views: Vec<_> = spec.views.iter().map(|v| pm_draft::project(shown, v)).collect();
            let approx = shown.iter().any(|m| m.backend != pm_core::Backend::Brep && !m.mesh.is_empty());
            let meta = SheetMeta { project: project.clone(), date: date.clone(), unit: self.built_scene.unit, sheet_no: i + 1, sheet_count: count, approx, bom };
            if approx {
                let mut spec = spec.clone();
                spec.notes.push("Dimensions approximate (meshed geometry)".into());
                sheets.push(pm_sheet::layout_edited(&spec, &views, &meta, &edit));
            } else {
                sheets.push(pm_sheet::layout_edited(spec, &views, &meta, &edit));
            }
        }
        Ok(sheets)
    }

    /// What a drawing named `name` shows, and its parts list. An assembly name shows every instance
    /// beneath it (one line per definition in the list); a component name shows that one definition
    /// at the origin; a plain part name shows that part; anything else (the default sheet) shows
    /// everything, with a parts list when the model has assemblies.
    pub(crate) fn drawn(&self, name: &str) -> (Vec<pm_core::PartMesh>, Vec<pm_sheet::BomRow>) {
        let parts = &self.built_scene.parts;
        let live = |i: usize| !self.meshes[i].mesh.is_empty();
        let indices: Vec<usize> = (0..parts.len()).filter(|&i| live(i)).collect();
        let mut under: Vec<usize> = indices.iter().copied().filter(|&i| parts[i].path.iter().any(|a| a == name)).collect();
        if under.is_empty() {
            // a sub-assembly placed several times is "caster 1", "caster 2": the base name picks
            // the first copy (its instance number is dropped), not everything
            let hit = indices.iter().find_map(|&i| parts[i].path.iter().position(|a| base_name(a) == name).map(|j| (i, j)));
            if let Some((i0, j)) = hit {
                let prefix = parts[i0].path[..=j].to_vec();
                under = indices.iter().copied().filter(|&i| parts[i].path.starts_with(&prefix)).collect();
            }
        }
        let (shown, list): (Vec<pm_core::PartMesh>, Vec<usize>) = if !under.is_empty() {
            (under.iter().map(|&i| self.meshes[i].clone()).collect(), under)
        } else if let Some(&i) = indices.iter().find(|&&i| !parts[i].path.is_empty() && parts[i].def == name) {
            // one definition, in its own coordinates
            let inst = &self.insts[i];
            let pm = pm_core::PartMesh { mesh: inst.def.mesh.clone(), name: name.into(), ..self.meshes[i].clone() };
            (vec![pm], vec![])
        } else if let Some(&i) = indices.iter().find(|&&i| parts[i].name == name) {
            (vec![self.meshes[i].clone()], vec![])
        } else {
            let all: Vec<_> = indices.iter().map(|&i| self.meshes[i].clone()).collect();
            let asm = indices.iter().any(|&i| !parts[i].path.is_empty());
            (all, if asm { indices } else { vec![] })
        };
        (shown, self.bom(&list))
    }

    /// Parts list: instances of one definition (same `def`, same inner shape) are one row.
    fn bom(&self, list: &[usize]) -> Vec<pm_sheet::BomRow> {
        let mut rows: Vec<(String, *const crate::mesher::Def, pm_sheet::BomRow)> = vec![];
        let num = |v: f32| {
            let t = format!("{:.2}", v);
            t.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        for &i in list {
            let p = &self.built_scene.parts[i];
            let name = if p.def.is_empty() { p.name.clone() } else { p.def.clone() };
            let ptr = std::sync::Arc::as_ptr(&self.insts[i].def);
            if let Some(r) = rows.iter_mut().find(|(n, d, _)| *n == name && *d == ptr) {
                r.2.qty += 1;
                continue;
            }
            let size = self.insts[i].def.mesh.aabb().map(|b| (0..3).map(|k| num(b.max[k] - b.min[k])).collect::<Vec<_>>().join(" x ")).unwrap_or_default();
            let material = format!("{:?}", p.material).to_lowercase();
            rows.push((name.clone(), ptr, pm_sheet::BomRow { item: rows.len() + 1, name, qty: 1, material, size }));
        }
        rows.into_iter().map(|r| r.2).collect()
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
