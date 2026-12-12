//! True-curve measurements through the real pipeline (pm-lang + pm-brep): values read off a
//! B-rep part must agree with the model, not with the chords of its tessellation.
use pm_core::{Backend, DimMode, PartMesh, SectionAxis, ViewKind, ViewSpec};

fn spec(kind: ViewKind) -> ViewSpec {
    ViewSpec { kind, label: None, scale: None, hidden_lines: true, dims: DimMode::Auto }
}

fn parts(src: &str) -> Vec<PartMesh> {
    parts_tol(src, 0.08)
}

fn parts_tol(src: &str, tol: f64) -> Vec<PartMesh> {
    let scene = pm_lang::eval(src);
    let mut out = Vec::new();
    for (i, p) in scene.parts.iter().enumerate() {
        let b = pm_brep::build(&p.shape).expect("brep");
        out.push(PartMesh { part: i, name: p.name.clone(), mesh: pm_brep::tessellate(&b, tol), backend: Backend::Brep, color: [1.0; 4], material: p.material });
    }
    out
}

const PLATE: &str = "unit mm\npart \"p\" = (rect(60, 40, center = true) - (circle(d = 10) |> move(5, 3))) |> extrude(8)\n";

#[test]
fn plate_hole_top_circle() {
    let g = pm_draft::project(&parts(PLATE), &spec(ViewKind::Top));
    let hole: Vec<_> = g.circles.iter().filter(|c| c.1 < 20.0).collect();
    assert!(!hole.is_empty(), "{:?}", g.circles);
    for c in hole {
        assert!((c.1 - 5.0).abs() < 1e-3, "{:?}", g.circles);
    }
}

fn gap_at(g: &pm_core::ViewGeom, v_mid: f64) -> Vec<f64> {
    // x positions where the cut outline crosses the horizontal line v = v_mid
    let mut xs = Vec::new();
    for l in &g.cut_loops {
        for i in 0..l.len() {
            let (a, b) = (l[i], l[(i + 1) % l.len()]);
            if (a.y - v_mid) * (b.y - v_mid) < 0.0 {
                xs.push(a.x + (b.x - a.x) * (v_mid - a.y) / (b.y - a.y));
            }
        }
    }
    xs.sort_by(|a, b| a.total_cmp(b));
    xs
}

#[test]
fn plate_hole_section_gap() {
    // the cut plane y = 3 passes through the hole centre
    let g = pm_draft::project(&parts(PLATE), &spec(ViewKind::Section { label: "A".into(), axis: SectionAxis::Y, offset: 3.0 }));
    let xs = gap_at(&g, 4.0);
    assert_eq!(xs.len(), 4, "{xs:?}");
    assert!(((xs[2] - xs[1]) - 10.0).abs() < 1e-3, "{xs:?}");
    // an off-centre cut: chord of the circle at y = 3 + 3 -> half width 4
    let g = pm_draft::project(&parts(PLATE), &spec(ViewKind::Section { label: "A".into(), axis: SectionAxis::Y, offset: 6.0 }));
    let xs = gap_at(&g, 4.0);
    assert!(((xs[2] - xs[1]) - 8.0).abs() < 1e-3, "{xs:?}");
}

#[test]
fn housing_section_bore() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/housing.pmod")).unwrap();
    let g = pm_draft::project(&parts(&src), &spec(ViewKind::Section { label: "A".into(), axis: SectionAxis::Y, offset: 0.0 }));
    // the bore wall: cut outline points within the bore diameter band, at mid height
    let (mut inner, mut outer) = (f64::MAX, 0.0f64);
    for l in &g.cut_loops {
        for p in l {
            if p.x.abs() > 20.0 && p.x.abs() < 26.0 && p.y < 32.0 {
                inner = inner.min(p.x.abs());
                outer = outer.max(p.x.abs());
            }
        }
    }
    assert!((inner * 2.0 - 47.0).abs() < 1e-3, "bore {}", inner * 2.0);
    assert!((outer * 2.0 - 47.0).abs() < 1e-3, "bore {}", outer * 2.0);
    let w = g.max.x - g.min.x;
    assert!((w - 110.0).abs() < 1e-3, "width {w}");
}

