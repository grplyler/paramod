use pm_core::{Backend, DimMode, PartMesh, ViewKind, ViewSpec};
#[test]
/// Rounded plate corners are found as arcs (R6) next to the four through holes (R3).
fn corner_arcs() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/bracket.pmod")).unwrap();
    let scene = pm_lang::eval(&src);
    let mut parts = Vec::new();
    for (i, p) in scene.parts.iter().enumerate() {
        let b = pm_brep::build(&p.shape).expect("brep");
        parts.push(PartMesh { part: i, name: p.name.clone(), mesh: pm_brep::tessellate(&b, 0.05), backend: Backend::Brep, color: [1.0; 4], material: p.material });
    }
    let g = pm_draft::project(&parts, &ViewSpec { kind: ViewKind::Top, label: None, scale: None, hidden_lines: true, dims: DimMode::Auto });
    let n = |r: f64| g.circles.iter().filter(|c| (c.1 - r).abs() < 1e-2).count();
    assert_eq!(n(6.0), 4, "{:?}", g.circles);
    assert_eq!(n(3.0), 4, "{:?}", g.circles);
}
