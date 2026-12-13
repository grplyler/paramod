use pm_engine::{Engine, ExportFormat, tools};
use serde_json::json;

const BRACKET: &str = include_str!("../../../examples/bracket.pmod");

fn engine() -> pm_engine::SharedEngine {
    let mut e = Engine::new();
    e.set_source(BRACKET);
    e.shared()
}

#[test]
fn builds_with_brep_and_summary() {
    let mut e = Engine::new();
    e.set_source(BRACKET);
    let s = e.summary();
    assert_eq!(s.errors, 0, "{:?}", e.diagnostics());
    assert_eq!(s.parts.len(), 1);
    assert_eq!(s.parts[0].backend, "brep");
    assert!(s.parts[0].volume > 1000.0 && s.parts[0].triangles > 12);
    assert!(s.bounds_max[0] > s.bounds_min[0]);
    assert!(s.drawings.iter().any(|d| !d.is_empty()));
}

#[test]
fn sdf_fallback_for_fillet() {
    let mut e = Engine::new();
    e.set_source("part \"a\" = fillet(box(20,20,20), 3)\n");
    let s = e.summary();
    assert_eq!(s.errors, 0, "{:?}", e.diagnostics());
    assert_eq!(s.parts[0].backend, "sdf");
    let step = e.export(ExportFormat::Step, None).unwrap();
    assert!(String::from_utf8_lossy(&step).contains("ISO-10303-21"));
}

#[test]
fn errors_keep_last_good_meshes() {
    let mut e = Engine::new();
    e.set_source(BRACKET);
    let n = e.meshes().len();
    let tris = e.meshes()[0].mesh.indices.len();
    e.set_source("this is not valid pmod ((");
    assert!(e.summary().errors > 0);
    assert_eq!(e.meshes().len(), n);
    assert_eq!(e.meshes()[0].mesh.indices.len(), tris);
    assert!(e.export(ExportFormat::Stl, None).is_ok());
}

#[test]
fn exports_all_formats() {
    let e = {
        let mut e = Engine::new();
        e.set_source(BRACKET);
        e
    };
    let step = e.export(ExportFormat::Step, None).unwrap();
    assert!(String::from_utf8_lossy(&step).starts_with("ISO-10303-21"));
    let stl = e.export(ExportFormat::Stl, None).unwrap();
    let n = u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize;
    assert_eq!(stl.len(), 84 + n * 50);
    assert!(e.export(ExportFormat::Pdf, None).unwrap().starts_with(b"%PDF"));
    assert!(String::from_utf8_lossy(&e.export(ExportFormat::Svg, None).unwrap()).contains("<svg"));
    assert!(e.export(ExportFormat::Png, None).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
    assert!(e.export(ExportFormat::Pdf, Some("nope")).unwrap_err().to_string().contains("available"));
}

#[test]
fn default_drawing_when_none() {
    let mut e = Engine::new();
    e.set_source("part \"a\" = box(30,20,10)\n");
    assert_eq!(e.summary().drawings, vec!["default"]);
    assert!(e.export(ExportFormat::Pdf, None).unwrap().starts_with(b"%PDF"));
    let png = e.render_sheet_png(None, 1, 800).unwrap();
    assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
}

#[test]
fn tools_registry_and_calls() {
    let specs = tools::list();
    for n in [
        "lang_reference", "get_source", "set_source", "edit_source", "list_params", "set_params", "describe_model", "render_view",
        "render_drawing", "export", "list_examples", "get_example",
    ] {
        let s = specs.iter().find(|t| t.name == n).unwrap_or_else(|| panic!("missing tool {n}"));
        assert_eq!(s.input_schema["type"], "object");
    }
    let e = engine();
    assert!(tools::call(&e, "get_source", &json!({})).text.contains(" | "));
    assert!(tools::call(&e, "lang_reference", &json!({})).text.len() > 500);
    let p = tools::call(&e, "list_params", &json!({}));
    assert!(p.text.contains("\"width\""), "{}", p.text);

    let r = tools::call(&e, "set_params", &json!({"values": {"width": 100}}));
    assert!(!r.is_error, "{}", r.text);
    assert!(e.lock().unwrap().source().contains("100"));
    let r = tools::call(&e, "set_params", &json!({"values": {"nope": 1}}));
    assert!(r.is_error && r.text.contains("width"));

    let r = tools::call(&e, "edit_source", &json!({"old": "zzzzzz", "new": "x"}));
    assert!(r.is_error && r.text.contains("not found"));
    let r = tools::call(&e, "edit_source", &json!({"old": "=", "new": "="}));
    assert!(r.is_error && r.text.contains("matches"));

    let r = tools::call(&e, "set_source", &json!({"source": "part \"a\" = box(1,"}));
    assert!(r.is_error && r.text.contains("error"), "{}", r.text);
    let r = tools::call(&e, "set_source", &json!({"source": "part \"a\" = box(10,10,10)\n"}));
    assert!(!r.is_error, "{}", r.text);

    let v = tools::call(&e, "render_view", &json!({"view": "front", "width": 200, "height": 150}));
    assert!(v.image_png.is_some() && !v.is_error, "{}", v.text);
    assert!(tools::call(&e, "render_view", &json!({"view": "sideways"})).is_error);
    let d = tools::call(&e, "render_drawing", &json!({}));
    assert!(d.image_png.is_some(), "{}", d.text);
    assert!(tools::call(&e, "render_drawing", &json!({"sheet": 9})).is_error);

    let dir = std::env::temp_dir().join(format!("pm-engine-test-{}", std::process::id()));
    let path = dir.join("a.stl");
    let x = tools::call(&e, "export", &json!({"format": "stl", "path": path.to_str().unwrap()}));
    assert!(!x.is_error && path.exists(), "{}", x.text);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(tools::call(&e, "export", &json!({"format": "dwg", "path": "x"})).is_error);

    assert!(tools::call(&e, "nonsense", &json!({})).is_error);
    assert!(tools::call(&e, "get_example", &json!({"name": "zzz"})).is_error);
    assert!(!tools::call(&e, "list_examples", &json!({})).is_error);
}

#[test]
fn sheets_state_exact_dims_and_flag_meshed_ones() {
    let mut e = Engine::new();
    e.set_source("part \"a\" = box(12.07, 30, 5)\n");
    assert_eq!(e.summary().parts[0].backend, "brep", "{:?}", e.diagnostics());
    let svgs = e.svg_sheets(None).unwrap();
    assert!(svgs.iter().any(|s| s.contains(">12.07<")), "12.07 must not be rounded");
    assert!(!svgs.iter().any(|s| s.contains("Dimensions approximate")));

    let mut m = Engine::new();
    m.set_source("part \"a\" = fillet(box(20,20,20), 3)\n");
    assert_eq!(m.summary().parts[0].backend, "sdf");
    let svgs = m.svg_sheets(None).unwrap();
    assert!(svgs.iter().all(|s| s.contains("Dimensions approximate") && s.contains("geometry)")));
}

#[test]
fn default_sheet_is_letter_and_settable_but_explicit_sheet_wins() {
    use pm_core::SheetSize;
    let src = BRACKET.lines().filter(|l| l.trim() != "sheet A3").collect::<Vec<_>>().join("\n");
    let mut e = Engine::new();
    e.set_source(&src);
    assert_eq!(e.default_sheet(), SheetSize::Letter);
    let s = &e.sheets(None).unwrap()[0];
    assert!((s.width_mm - 279.4).abs() < 1e-6 && (s.height_mm - 215.9).abs() < 1e-6);
    e.set_default_sheet(SheetSize::A3);
    assert!((e.sheets(None).unwrap()[0].width_mm - 420.0).abs() < 1e-6);
    // a `sheet` line in the source is not overridden
    let mut e2 = Engine::new();
    e2.set_source(BRACKET);
    e2.set_default_sheet(SheetSize::ArchD);
    assert!((e2.sheets(None).unwrap()[0].width_mm - 420.0).abs() < 1e-6);
    // the tools take an optional size and leave the engine default alone
    let sh = engine();
    let r = tools::call(&sh, "render_drawing", &json!({"sheet_size": "bogus"}));
    assert!(r.is_error);
}

/// T44: STEP export of the caster cart reuses the cached exact solids and moves them. It used to
/// rebuild every placed instance, and truck's transform of an intersection curve never returned
/// for the forks at y = 365 (a quartic eigenvalue solve), so each wait ran out the B-rep cap.
#[test]
fn step_export_of_placed_instances_is_quick() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut e = Engine::new();
        e.set_source(include_str!("../../../examples/caster.pmod"));
        let t = std::time::Instant::now();
        let step = e.export(ExportFormat::Step, None).map(|b| String::from_utf8_lossy(&b).to_string());
        let _ = tx.send((step, t.elapsed().as_secs_f64()));
    });
    let (step, secs) = rx.recv_timeout(std::time::Duration::from_secs(30)).expect("STEP export of the caster hung");
    let step = step.unwrap();
    assert!(step.contains("ISO-10303"), "not a STEP file");
    assert!(step.matches("MANIFOLD_SOLID_BREP").count() >= 17, "placed instances must stay exact solids");
    assert!(secs < 20.0, "STEP export took {secs:.1} s");
}
