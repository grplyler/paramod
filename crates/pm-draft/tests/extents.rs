//! View extents must equal the true part extents, including on curved faces.
use pm_core::{Backend, DimMode, PartMesh, ViewKind, ViewSpec};

fn spec(kind: ViewKind) -> ViewSpec {
    ViewSpec { kind, label: None, scale: None, hidden_lines: true, dims: DimMode::Auto }
}

fn parts_of(src: &str) -> Vec<PartMesh> {
    let scene = pm_lang::eval(src);
    assert!(scene.diagnostics.iter().all(|d| d.severity != pm_core::Severity::Error), "{:?}", scene.diagnostics);
    scene
        .parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let b = pm_brep::build(&p.shape).expect("brep");
            PartMesh { part: i, name: p.name.clone(), mesh: pm_brep::tessellate(&b, 0.05), backend: Backend::Brep, color: [1.0; 4], material: p.material }
        })
        .collect()
}

fn size(parts: &[PartMesh], kind: ViewKind) -> (f64, f64, pm_core::ViewGeom) {
    let g = pm_draft::project(parts, &spec(kind));
    ((g.max.x - g.min.x), (g.max.y - g.min.y), g)
}

#[test]
fn rounded_plate_extents_exact() {
    let parts = parts_of("unit mm\npart \"p\" = rect(80, 50, r = 6) |> extrude(6)\n");
    for (kind, w, h) in [(ViewKind::Top, 80.0, 50.0), (ViewKind::Front, 80.0, 6.0), (ViewKind::Right, 50.0, 6.0)] {
        let (sw, sh, g) = size(&parts, kind.clone());
        assert!((sw - w).abs() < 1e-3 && (sh - h).abs() < 1e-3, "{kind:?}: {sw} x {sh} (min {:?} max {:?})", g.min, g.max);
    }
}

#[test]
fn cylinder_front_is_diameter() {
    let parts = parts_of("unit mm\npart \"c\" = cyl(d = 20, h = 30)\n");
    for kind in [ViewKind::Front, ViewKind::Right, ViewKind::Top] {
        let (sw, _, g) = size(&parts, kind.clone());
        let ok = (sw - 20.0).abs() < 1e-3;
        assert!(ok, "{kind:?}: width {sw} (min {:?} max {:?})", g.min, g.max);
    }
    let (_, h, _) = size(&parts, ViewKind::Front);
    assert!((h - 30.0).abs() < 1e-3, "{h}");
}

#[test]
fn bracket_extents_exact() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/bracket.pmod")).unwrap();
    let parts = parts_of(&src);
    for (kind, w, h) in [(ViewKind::Top, 80.0, 50.0), (ViewKind::Front, 80.0, 6.0), (ViewKind::Right, 50.0, 6.0)] {
        let (sw, sh, g) = size(&parts, kind.clone());
        assert!((sw - w).abs() < 1e-3 && (sh - h).abs() < 1e-3, "{kind:?}: {sw} x {sh} {:?} {:?}", g.min, g.max);
    }
}

#[test]
fn cylinder_silhouette_lines_on_tangent() {
    let parts = parts_of("unit mm\npart \"c\" = cyl(d = 20, h = 30)\n");
    let (_, _, g) = size(&parts, ViewKind::Front);
    let xs: Vec<f64> = g.visible.iter().flatten().map(|p| p.x).collect();
    let (lo, hi) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
    assert!((hi - lo - 20.0).abs() < 1e-3, "visible line x range {lo}..{hi}");
}
