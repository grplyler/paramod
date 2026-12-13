//! Whole motion path: source -> mechanism -> frames -> per-part transforms -> PNG with a section.
use pm_engine::{Engine, SectionPlane, ViewPreset, encode_gif, parse_section, tools};
use serde_json::json;
use std::path::PathBuf;

const CRANK: &str = include_str!("slider_crank.pmod");

fn engine() -> Engine {
    let mut e = Engine::new();
    e.set_source(CRANK);
    assert_eq!(e.summary().errors, 0, "{:?}", e.diagnostics());
    e
}

fn out(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out");
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn is_png(b: &[u8]) -> bool {
    b.starts_with(&[0x89, b'P', b'N', b'G'])
}

#[test]
fn slider_crank_runs_and_closes() {
    let e = engine();
    assert_eq!(e.mechanisms().len(), 1);
    assert_eq!(e.motions().len(), 1);
    assert_eq!(e.mobility("crank").unwrap(), 1);
    let r = e.run_motion("run").unwrap();
    assert_eq!(r.frames.len(), 25);
    assert!(r.max_residual < 1e-6, "residual {}", r.max_residual);
    // Cached per revision: same Arc the second time, a new one after an edit.
    assert!(std::sync::Arc::ptr_eq(&r, &e.run_motion("run").unwrap()));
    // The piston (body 3: block, crank, rod, piston) slides between wrist heights 100 and 140.
    let h = (120.0f64 * 120.0 - 20.0 * 20.0).sqrt();
    let zs: Vec<f64> = r.frames.iter().map(|f| f.bodies[3].translation.z).collect();
    let (lo, hi) = zs.iter().fold((f64::MAX, f64::MIN), |(l, h), z| (l.min(*z), h.max(*z)));
    assert!((lo - (100.0 - h)).abs() < 0.2 && (hi - (140.0 - h)).abs() < 0.2, "{lo} {hi}");
    // Block is ground (identity); every mesh maps to a body.
    let t = r.part_transforms(6);
    assert_eq!(t.len(), e.meshes().len());
    assert_eq!(r.part_body.iter().filter(|b| b.is_none()).count(), 0);
    assert!(r.efforts.len() == 1 && r.efforts[0].len() == 25 && r.efforts[0].iter().all(|v| v.is_finite()));
    // Steel-ish masses: positive for every body, and the crank is lighter than the block.
    let (m, notes) = e.mass_props(&e.mechanisms()[0]);
    assert!(notes.is_empty(), "{notes:?}");
    assert!(m.iter().all(|m| m.mass > 0.0 && m.inertia.x_axis.x > 0.0), "{m:?}");
}

#[test]
fn hand_pose_follows_the_joint() {
    let e = engine();
    let p = e.pose("crank", &[("main", std::f64::consts::FRAC_PI_2)]).unwrap();
    // A quarter turn about +y takes the pin (20,0,0) to (0,0,-20); the piston drops to wrist z = 100.
    let h = (120.0f64 * 120.0 - 20.0 * 20.0).sqrt();
    assert!((p.frame.bodies[3].translation.z - (100.0 - h)).abs() < 0.2);
    assert!(e.pose("crank", &[("nope", 1.0)]).is_err());
}

#[test]
fn dynamic_study_runs() {
    let mut e = Engine::new();
    e.set_source(CRANK.replace("duration 1\n  fps 24", "kind dynamic\n  duration 0.25\n  fps 24"));
    assert_eq!(e.summary().errors, 0, "{:?}", e.diagnostics());
    let r = e.run_motion("run").unwrap();
    assert_eq!(r.frames.len(), 7);
    assert!(r.max_residual < 1.0, "residual {}", r.max_residual);
}

#[test]
fn render_with_motion_and_section() {
    let e = engine();
    let sec = parse_section("y=0,flip").unwrap();
    assert_eq!(sec.normal.y, -1.0);
    let whole = e.render_png_at(ViewPreset::Front, 900, 900, Some(("run", 0.25)), None).unwrap();
    let cut = e.render_png_at(ViewPreset::Front, 900, 900, Some(("run", 0.25)), Some(sec)).unwrap();
    let start = e.render_png_at(ViewPreset::Front, 900, 900, Some(("run", 0.0)), Some(sec)).unwrap();
    assert!(is_png(&whole) && is_png(&cut) && is_png(&start));
    assert_ne!(cut, whole);
    assert_ne!(cut, start, "the pose must change with time");
    std::fs::write(out("T37-slider-crank-t025-section.png"), &cut).unwrap();
    std::fs::write(out("T37-slider-crank-t025.png"), &whole).unwrap();
    std::fs::write(out("T37-slider-crank-t000-section.png"), &start).unwrap();
}

#[test]
fn gif_and_errors() {
    let e = engine();
    let r = e.run_motion("").unwrap();
    let mut frames = vec![];
    e.render_motion_frames(ViewPreset::Front, 160, 160, &r, &[0, 6, 12], None, |_, f| {
        frames.push(f);
        Ok(())
    })
    .unwrap();
    let gif = encode_gif(&frames, 24.0).unwrap();
    assert!(gif.starts_with(b"GIF89a"));
    assert!(e.run_motion("nope").is_err());
    assert!(parse_section("w=1").is_err() && parse_section("x").is_err());
    let _ = SectionPlane::axis(0, 0.0);
}

#[test]
fn agent_tools() {
    let shared = engine().shared();
    let o = tools::call(&shared, "list_mechanisms", &json!({}));
    assert!(!o.is_error, "{}", o.text);
    assert!(o.text.contains("\"mobility\": 1") && o.text.contains("wrist"), "{}", o.text);
    let o = tools::call(&shared, "run_motion", &json!({"study": "run", "joints": ["bore", "main"], "rows": 5}));
    assert!(!o.is_error, "{}", o.text);
    assert!(o.text.contains("max_residual") && o.text.contains("bore"), "{}", o.text);
    let o = tools::call(&shared, "render_view", &json!({"view": "front", "width": 200, "height": 200, "motion": "run", "time": 0.25, "section": {"axis": "y", "offset": 0, "flip": true}}));
    assert!(!o.is_error, "{}", o.text);
    assert!(o.image_png.as_deref().is_some_and(is_png));
    let o = tools::call(&shared, "run_motion", &json!({"study": "zzz"}));
    assert!(o.is_error);
    let o = tools::call(&shared, "render_view", &json!({"section": {"axis": "q", "offset": 0}}));
    assert!(o.is_error);
}

#[test]
fn validation_preview_and_mcp_gif_export() {
    let shared = engine().shared();
    let preview = tools::call(&shared, "build_and_validate", &json!({"width": 160, "height": 160}));
    assert!(preview.image_png.as_deref().is_some_and(is_png), "{}", preview.text);
    let path = out("motion-tool.gif");
    let result = tools::call(&shared, "export", &json!({"format":"gif","path":path,"study":"run","frames":4,"width":160,"height":120}));
    assert!(!result.is_error, "{}", result.text);
    let mut decoder = gif::DecodeOptions::new().read_info(std::fs::File::open(path).unwrap()).unwrap();
    assert_eq!((decoder.width(), decoder.height()), (160, 120));
    let mut delays = vec![];
    while let Some(f) = decoder.read_next_frame().unwrap() {
        delays.push(f.delay);
    }
    assert_eq!(delays, [25; 4]);
}
