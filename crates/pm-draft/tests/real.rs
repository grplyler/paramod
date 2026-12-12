//! The bracket example through the real kernel: every view projects quickly and sensibly.
use pm_core::{Backend, DimMode, PartMesh, SectionAxis, ViewKind, ViewSpec};

fn spec(kind: ViewKind) -> ViewSpec {
    ViewSpec { kind, label: None, scale: None, hidden_lines: true, dims: DimMode::Auto }
}

#[test]
fn bracket_views() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/bracket.pmod")).unwrap();
    let scene = pm_lang::eval(&src);
    let mut parts = Vec::new();
    for (i, p) in scene.parts.iter().enumerate() {
        let b = pm_brep::build(&p.shape).expect("brep");
        parts.push(PartMesh { part: i, name: p.name.clone(), mesh: pm_brep::tessellate(&b, 0.05), backend: Backend::Brep, color: [1.0; 4], material: p.material });
    }
    assert!(!parts.is_empty());
    for kind in [
        ViewKind::Front,
        ViewKind::Top,
        ViewKind::Right,
        ViewKind::Iso,
        ViewKind::Section { label: "A".into(), axis: SectionAxis::Y, offset: 25.0 },
    ] {
        let t = std::time::Instant::now();
        let g = pm_draft::project(&parts, &spec(kind.clone()));
        assert!(!g.visible.is_empty());
        assert!(t.elapsed().as_secs_f64() < 5.0);
        if matches!(kind, ViewKind::Top) {
            assert_eq!(g.circles.iter().filter(|c| (c.1 - 3.0).abs() < 1e-3).count(), 4, "{:?}", g.circles);
        }
    }
}
