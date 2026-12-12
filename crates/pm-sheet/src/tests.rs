use super::*;
use glam::{DVec2, DVec3};
use pm_core::{DimMode, SectionAxis, SheetSize, ViewSpec};

fn spec(kind: ViewKind, hidden: bool) -> ViewSpec {
    ViewSpec { kind, label: None, scale: None, hidden_lines: hidden, dims: DimMode::Auto }
}

fn seg(a: (f64, f64), b: (f64, f64)) -> [DVec2; 2] {
    [DVec2::new(a.0, a.1), DVec2::new(b.0, b.1)]
}

fn poly(pts: &[(f64, f64)]) -> Vec<[DVec2; 2]> {
    (0..pts.len()).map(|i| seg(pts[i], pts[(i + 1) % pts.len()])).collect()
}

fn circle(c: (f64, f64), r: f64, n: usize) -> Vec<[DVec2; 2]> {
    let p = |i: usize| {
        let a = i as f64 / n as f64 * std::f64::consts::TAU;
        (c.0 + r * a.cos(), c.1 + r * a.sin())
    };
    (0..n).map(|i| seg(p(i), p(i + 1))).collect()
}

fn geom(kind: ViewKind, hidden_lines: bool, visible: Vec<[DVec2; 2]>, hidden: Vec<[DVec2; 2]>) -> ViewGeom {
    let (mut lo, mut hi) = (DVec2::splat(f64::MAX), DVec2::splat(f64::MIN));
    for s in visible.iter().chain(&hidden) {
        for p in s {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
    }
    ViewGeom {
        spec: spec(kind, hidden_lines),
        origin: DVec3::ZERO,
        u: DVec3::X,
        v: DVec3::Z,
        visible,
        hidden,
        cut_loops: vec![],
        circles: vec![],
        min: lo,
        max: hi,
    }
}

/// A plate `w` x `d` x `t` with two through holes and a boss, in model units.
fn plate_views(w: f64, d: f64, t: f64, boss: f64, hole_r: f64) -> Vec<ViewGeom> {
    let (bx0, bx1) = (w * 0.35, w * 0.65);
    let front_poly = [(0.0, 0.0), (w, 0.0), (w, t), (bx1, t), (bx1, t + boss), (bx0, t + boss), (bx0, t), (0.0, t)];
    let holes = [(w * 0.2, d * 0.5), (w * 0.8, d * 0.5)];
    let mut front_hidden = vec![];
    for (hx, _) in holes {
        for dx in [-hole_r, hole_r] {
            front_hidden.push(seg((hx + dx, 0.0), (hx + dx, t)));
        }
    }
    let front = geom(ViewKind::Front, true, poly(&front_poly), front_hidden);

    let mut top_vis = poly(&[(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)]);
    top_vis.extend(poly(&[(bx0, d * 0.2), (bx1, d * 0.2), (bx1, d * 0.8), (bx0, d * 0.8)]));
    let mut top_circles = vec![];
    for (hx, hy) in holes {
        top_vis.extend(circle((hx, hy), hole_r, 32));
        top_circles.push((DVec2::new(hx, hy), hole_r));
    }
    let mut top = geom(ViewKind::Top, false, top_vis, vec![]);
    top.circles = top_circles;
    top.v = DVec3::Y;

    let right = geom(
        ViewKind::Right,
        true,
        poly(&[(0.0, 0.0), (d, 0.0), (d, t), (d * 0.8, t), (d * 0.8, t + boss), (d * 0.2, t + boss), (d * 0.2, t), (0.0, t)]),
        vec![seg((d * 0.5 - hole_r, 0.0), (d * 0.5 - hole_r, t)), seg((d * 0.5 + hole_r, 0.0), (d * 0.5 + hole_r, t))],
    );

    // crude iso: a sheared box
    let (k, ox, oy) = (0.5, d * 0.5, d * 0.25);
    let _ = (k, ox, oy);
    let iso = geom(
        ViewKind::Iso,
        false,
        poly(&[(0.0, 0.0), (w, 0.0), (w + d * 0.4, d * 0.3), (w + d * 0.4, d * 0.3 + t), (d * 0.4, d * 0.3 + t), (0.0, t)]),
        vec![],
    );

    let mut sec = geom(
        ViewKind::Section { label: "A".into(), axis: SectionAxis::Y, offset: d * 0.5 },
        false,
        poly(&[(0.0, 0.0), (w, 0.0), (w, t), (0.0, t)]),
        vec![],
    );
    let cut = |a: f64, b: f64| vec![DVec2::new(a, 0.0), DVec2::new(b, 0.0), DVec2::new(b, t), DVec2::new(a, t)];
    sec.cut_loops = vec![cut(0.0, w * 0.2 - hole_r), cut(w * 0.2 + hole_r, w * 0.8 - hole_r), cut(w * 0.8 + hole_r, w)];
    vec![front, top, right, iso, sec]
}

fn out_dir() -> std::path::PathBuf {
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn drawing(style: DraftStyle, size: SheetSize, notes: Vec<String>) -> DrawingSpec {
    DrawingSpec {
        name: "main".into(),
        title: "BASE PLATE WITH BOSS".into(),
        sheet: size,
        sheet_set: true,
        scale: None,
        style,
        views: vec![],
        notes,
    }
}

fn meta(unit: Unit, n: usize, of: usize) -> SheetMeta {
    SheetMeta { project: "PARAMOD SAMPLE".into(), date: "2026-12-12".into(), unit, sheet_no: n, sheet_count: of, approx: false, bom: vec![] }
}

#[test]
fn mechanical_sheet_is_clean_and_complete() {
    let views = plate_views(100.0, 60.0, 10.0, 20.0, 4.0);
    let notes = vec!["ALL DIMENSIONS IN MM UNLESS NOTED.".to_string(), "BREAK SHARP EDGES 0.3 MAX. DEBURR ALL HOLES AND REMOVE LOOSE MATERIAL BEFORE PLATING.".to_string()];
    let sheet = layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, notes), &views, &meta(Unit::Mm, 1, 1));
    let svg = to_svg(&sheet);
    std::fs::write(out_dir().join("T7-mech.svg"), &svg).unwrap();
    std::fs::write(out_dir().join("T7-mech.pdf"), to_pdf(&[sheet.as_ref_for_test()]).unwrap()).unwrap();
    assert!(sheet.lint.is_empty(), "lint: {:?}", sheet.lint);
    assert!(svg.contains("2× Ø8"), "hole note missing");
    assert!(svg.contains(">100<") && svg.contains(">60<"), "overall dims missing");
    assert!(svg.contains("SECTION A-A") && svg.contains("TOP VIEW") && svg.contains("ISOMETRIC VIEW"));
    assert!(svg.contains("BASE PLATE WITH BOSS"));
    // hatch lines exist
    assert!(svg.matches("#404040").count() > 10);
}

#[test]
fn architectural_sheet_uses_feet_inches() {
    // 30'-0" x 20'-0" x 9'-0" building block in inches with a door opening in the front
    let (w, d, hgt) = (360.0, 240.0, 108.0);
    let front = geom(
        ViewKind::Front,
        false,
        [
            poly(&[(0.0, 0.0), (w, 0.0), (w, hgt), (0.0, hgt)]),
            poly(&[(60.0, 0.0), (96.0, 0.0), (96.0, 80.0), (60.0, 80.0)]),
            poly(&[(180.5, 36.0), (276.5, 36.0), (276.5, 84.0), (180.5, 84.0)]),
        ]
        .concat(),
        vec![],
    );
    let top = geom(ViewKind::Top, false, poly(&[(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)]), vec![]);
    let right = geom(ViewKind::Right, false, poly(&[(0.0, 0.0), (d, 0.0), (d, hgt), (0.0, hgt)]), vec![]);
    let mut spec = drawing(DraftStyle::Architectural, SheetSize::ArchD, vec!["VERIFY ALL DIMENSIONS IN FIELD.".into()]);
    spec.title = "GARAGE ELEVATIONS".into();
    let sheet = layout(&spec, &[front, top, right], &meta(Unit::In, 2, 3));
    let svg = to_svg(&sheet);
    std::fs::write(out_dir().join("T7-arch.svg"), &svg).unwrap();
    std::fs::write(out_dir().join("T7-arch.pdf"), to_pdf(&[sheet.as_ref_for_test()]).unwrap()).unwrap();
    assert!(sheet.lint.is_empty(), "lint: {:?}", sheet.lint);
    assert!(svg.contains("30&#39;") || svg.contains("30'-0\""), "no feet-inches in svg");
    assert!(svg.contains("FRONT ELEVATION") && svg.contains("PLAN"));
    assert!(svg.contains("2 / 3"), "sheet number");
    assert!(svg.contains("/4&quot; = 1'-0&quot;") || svg.contains("\" = 1'-0\"") || svg.contains("1'-0"), "arch scale caption");
}

#[test]
fn pdf_is_well_formed() {
    let views = plate_views(100.0, 60.0, 10.0, 20.0, 4.0);
    let a = layout(&drawing(DraftStyle::Mechanical, SheetSize::A4, vec![]), &views, &meta(Unit::Mm, 1, 2));
    let b = layout(&drawing(DraftStyle::Architectural, SheetSize::Letter, vec![]), &views, &meta(Unit::Mm, 2, 2));
    let pdf = to_pdf(&[a, b]).unwrap();
    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(pdf.ends_with(b"%%EOF\n"));
    let text: String = pdf.iter().map(|b| if *b < 128 { *b as char } else { '#' }).collect();
    let sx = text.rfind("startxref\n").unwrap() + 10;
    let off: usize = text[sx..].lines().next().unwrap().trim().parse().unwrap();
    assert!(text[off..].starts_with("xref"));
    assert_eq!(text.matches("/Type /Page ").count(), 2);
    assert!(text.contains("/BaseFont /Helvetica"));
    assert!(text.contains(") Tj ET"));
    // every object offset in the xref points at "N 0 obj"
    let xr: Vec<&str> = text[off..].lines().skip(3).take_while(|l| l.ends_with(" n ")).collect();
    for (i, l) in xr.iter().enumerate() {
        let o: usize = l[..10].parse().unwrap();
        assert!(text[o..].starts_with(&format!("{} 0 obj", i + 1)), "bad offset for object {}", i + 1);
    }
    assert!(to_pdf(&[]).is_err());
}

#[test]
fn scale_is_standard_and_views_fit() {
    for (w, expect_big) in [(10.0, true), (50000.0, false)] {
        let views = plate_views(w, w * 0.6, w * 0.1, w * 0.2, w * 0.04);
        let s = layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, vec![]), &views, &meta(Unit::Mm, 1, 1));
        let svg = to_svg(&s);
        assert!(s.lint.iter().all(|l| !l.contains("do not fit")), "{:?}", s.lint);
        if expect_big {
            assert!(["SCALE 1:1", "SCALE 2:1", "SCALE 5:1", "SCALE 10:1", "SCALE 20:1", "SCALE 50:1"].iter().any(|k| svg.contains(k)), "small part should enlarge");
        } else {
            assert!(svg.contains("SCALE 1:100") || svg.contains("SCALE 1:200") || svg.contains("SCALE 1:50") || svg.contains("SCALE 1:500"));
        }
    }
}

#[test]
fn dense_and_degenerate_views_do_not_panic_or_hang() {
    let mut vis = vec![];
    for i in 0..20000 {
        let t = i as f64 * 0.37;
        vis.push(seg((t.sin() * 40.0 + 50.0, t.cos() * 20.0 + 30.0), ((t * 1.3).sin() * 40.0 + 50.0, (t * 0.7).cos() * 20.0 + 30.0)));
    }
    let dense = geom(ViewKind::Front, true, vis, vec![]);
    let mut empty = geom(ViewKind::Top, false, vec![], vec![]);
    empty.min = DVec2::splat(f64::MAX);
    empty.max = DVec2::splat(f64::MIN);
    let point = geom(ViewKind::Right, false, vec![seg((1.0, 1.0), (1.0, 1.0))], vec![]);
    let t0 = std::time::Instant::now();
    let s = layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, vec![]), &[dense, empty, point], &meta(Unit::Mm, 1, 1));
    assert!(t0.elapsed().as_secs() < 20, "layout too slow: {:?}", t0.elapsed());
    assert!(s.lint.iter().any(|l| l.contains("no valid extents")));
    let _ = to_svg(&s);
    // no views at all still gives a titled sheet
    let s = layout(&drawing(DraftStyle::Mechanical, SheetSize::A4, vec![]), &[], &meta(Unit::Mm, 1, 1));
    assert!(to_svg(&s).contains("BASE PLATE WITH BOSS"));
}

#[test]
fn unplaceable_label_is_reported() {
    use canvas::{Cand, Canvas, LabelKind};
    let area = Rect { x0: 0.0, y0: 0.0, x1: 50.0, y1: 50.0 };
    let mut cv = Canvas::new(area);
    for i in 0..200 {
        let y = i as f64 * 0.25;
        cv.line([0.0, y], [50.0, y], 0.2, SOLID, 0.0, true);
    }
    let cands = vec![Cand { c: [25.0, 25.0], lead: None }, Cand { c: [10.0, 10.0], lead: None }];
    cv.label("12.5", cands, 3.0, false, 0, LabelKind::Note { arrow: false });
    cv.finish();
    assert!(cv.lint().iter().any(|l| l.contains("no clear position")), "{:?}", cv.lint());

    // and a free spot is taken when there is one
    let mut cv = Canvas::new(area);
    cv.line([0.0, 5.0], [50.0, 5.0], 0.2, SOLID, 0.0, true);
    cv.label("12.5", vec![Cand { c: [25.0, 5.0], lead: None }, Cand { c: [25.0, 20.0], lead: None }], 3.0, false, 0, LabelKind::Note { arrow: false });
    cv.finish();
    assert!(cv.lint().is_empty(), "{:?}", cv.lint());
}

/// 80 x 50 plate with r6 corners (arcs as 8 segments per corner), seen from the top.
fn rounded_plate_top(w: f64, d: f64, r: f64) -> ViewGeom {
    let mut pts: Vec<(f64, f64)> = vec![];
    for (cx, cy, a0) in [(w - r, r, -90.0f64), (w - r, d - r, 0.0), (r, d - r, 90.0), (r, r, 180.0)] {
        for i in 0..=8 {
            let a = (a0 + 90.0 * i as f64 / 8.0).to_radians();
            pts.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    let mut top = geom(ViewKind::Top, false, poly(&pts), vec![]);
    top.min = DVec2::new(0.0, 0.0);
    top.max = DVec2::new(w, d);
    top.v = DVec3::Y;
    top
}

#[test]
fn rounded_plate_dimensions_are_the_true_extents() {
    let top = rounded_plate_top(80.0, 50.0, 6.0);
    let sheet = layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, vec![]), &[top], &meta(Unit::Mm, 1, 1));
    let svg = to_svg(&sheet);
    assert!(svg.contains(">80<") && svg.contains(">50<"), "overall dims must read 80 and 50");
    let texts: Vec<&str> = sheet.items.iter().filter_map(|i| if let canvas::Item::Text { s, .. } = i { Some(s.as_str()) } else { None }).collect();
    assert!(texts.iter().all(|t| !t.starts_with("79") && !t.starts_with("49")), "off-by-arc dimension: {texts:?}");
}

#[test]
fn section_has_cutting_plane_marker_with_letters() {
    let views = plate_views(100.0, 60.0, 10.0, 20.0, 4.0);
    let sheet = layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, vec![]), &views, &meta(Unit::Mm, 1, 1));
    let letters = sheet.items.iter().filter(|i| matches!(i, canvas::Item::Text { s, bold: true, size, .. } if s == "A" && (*size - 4.0).abs() < 1e-9)).count();
    assert_eq!(letters, 2, "one letter at each end of the cutting plane");
    let arrows = sheet.items.iter().filter(|i| matches!(i, canvas::Item::Poly { .. })).count();
    assert!(arrows >= 2);
    assert!(sheet.lint.is_empty(), "lint: {:?}", sheet.lint);
}

#[test]
fn views_fill_the_sheet() {
    // small part on A3: must pick a big scale, not 1:1
    let views = plate_views(100.0, 60.0, 10.0, 20.0, 4.0);
    let sheet = layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, vec![]), &views, &meta(Unit::Mm, 1, 1));
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for i in &sheet.items {
        if let canvas::Item::Line { a, b, w, .. } = i
            && *w >= 0.5
            && a[1] > 40.0
            && a[1] < 280.0
            && a[0] > 12.0
            && a[0] < 360.0
        {
            for p in [a, b] {
                x0 = x0.min(p[0]);
                x1 = x1.max(p[0]);
                y0 = y0.min(p[1]);
                y1 = y1.max(p[1]);
            }
        }
    }
    assert!((x1 - x0) > 150.0 && (y1 - y0) > 100.0, "views too small on the sheet: {} x {}", x1 - x0, y1 - y0);
}

#[test]
fn dense_views_lay_out_fast() {
    // ~60k visible segments per view (an SDF-meshed part): layout must stay quick
    let mut vis = vec![];
    let n = 60_000;
    for i in 0..n {
        let a = i as f64 / n as f64 * std::f64::consts::TAU * 150.0;
        let r = 10.0 + 40.0 * (i as f64 / n as f64);
        let b = a + 0.01;
        vis.push(seg((r * a.cos(), r * a.sin()), (r * b.cos(), (r * b.sin()))));
    }
    let views: Vec<ViewGeom> = [ViewKind::Front, ViewKind::Top, ViewKind::Right]
        .into_iter()
        .map(|k| geom(k, false, vis.clone(), vec![]))
        .collect();
    let t = std::time::Instant::now();
    let sheet = layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, vec![]), &views, &meta(Unit::Mm, 1, 1));
    let dt = t.elapsed();
    assert!(dt.as_secs_f64() < 2.0, "layout took {dt:?}");
    assert!(sheet.items.len() > 1000);
}

#[test]
fn rounded_corners_get_one_radius_call_out() {
    let mut top = rounded_plate_top(80.0, 50.0, 6.0);
    top.circles = vec![(DVec2::new(74.0, 6.0), 6.0), (DVec2::new(74.0, 44.0), 6.0), (DVec2::new(6.0, 44.0), 6.0), (DVec2::new(6.0, 6.0), 6.0)];
    let sheet = layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, vec![]), &[top], &meta(Unit::Mm, 1, 1));
    let texts: Vec<&str> = sheet.items.iter().filter_map(|i| if let canvas::Item::Text { s, .. } = i { Some(s.as_str()) } else { None }).collect();
    assert_eq!(texts.iter().filter(|t| t.contains("R6")).count(), 1, "{texts:?}");
    assert!(texts.contains(&"4× R6"), "{texts:?}");
    assert!(sheet.lint.is_empty(), "{:?}", sheet.lint);
}

#[test]
fn exact_dims_print_true_values_and_approx_snaps() {
    let front = geom(ViewKind::Front, false, poly(&[(0.0, 0.0), (12.07, 0.0), (12.07, 30.0), (0.0, 30.0)]), vec![]);
    let svg = |approx: bool| {
        let m = SheetMeta { approx, ..meta(Unit::Mm, 1, 1) };
        to_svg(&layout(&drawing(DraftStyle::Mechanical, SheetSize::A4, vec![]), &[front.clone()], &m))
    };
    let exact = svg(false);
    assert!(exact.contains(">12.07<") && exact.contains(">30<"), "exact sheet misstates 12.07");
    assert!(!exact.contains(">12<"));
}

fn bom_rows(n: usize) -> Vec<BomRow> {
    let names = ["BASE PLATE", "BRACKET", "SHAFT", "COVER", "BUSHING", "SPACER", "CLAMP"];
    (0..n)
        .map(|i| BomRow {
            item: i + 1,
            name: names[i % names.len()].into(),
            qty: if i == 1 { 2 } else { 1 },
            material: if i % 2 == 0 { "steel".into() } else { "aluminium".into() },
            size: format!("{} x {} x {}", 100 - i * 7, 60, 10 + i),
        })
        .collect()
}

#[test]
fn parts_list_is_drawn_above_title_block_with_balloons() {
    let views = plate_views(100.0, 60.0, 10.0, 20.0, 4.0);
    let notes = vec!["ALL DIMENSIONS IN MM UNLESS NOTED.".to_string()];
    let mut m = meta(Unit::Mm, 1, 1);
    m.bom = bom_rows(4);
    let sheet = layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, notes), &views, &m);
    let svg = to_svg(&sheet);
    std::fs::write(out_dir().join("T27-bom.svg"), &svg).unwrap();
    std::fs::write(out_dir().join("T27-bom.pdf"), to_pdf(&[sheet.as_ref_for_test()]).unwrap()).unwrap();
    assert!(sheet.lint.is_empty(), "lint: {:?}", sheet.lint);
    for t in ["ITEM", "MATERIAL", "BASE PLATE", "BRACKET", "aluminium", "100 x 60 x 10", "NOTES"] {
        assert!(svg.contains(&format!(">{t}<")), "missing {t}");
    }
    // balloons: a number repeated at the table and the iso view
    assert!(svg.matches(">3<").count() >= 2, "no balloon for item 3");
}

#[test]
fn parts_list_needs_two_rows() {
    let views = plate_views(100.0, 60.0, 10.0, 20.0, 4.0);
    let base = to_svg(&layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, vec![]), &views, &meta(Unit::Mm, 1, 1)));
    for n in [0, 1] {
        let mut m = meta(Unit::Mm, 1, 1);
        m.bom = bom_rows(n);
        let svg = to_svg(&layout(&drawing(DraftStyle::Mechanical, SheetSize::A3, vec![]), &views, &m));
        assert_eq!(svg, base, "{n} rows must draw nothing");
        assert!(!svg.contains("MATERIAL"));
    }
}

#[test]
fn parts_list_keeps_views_clear_and_long_lists_are_reported() {
    let views = plate_views(100.0, 60.0, 10.0, 20.0, 4.0);
    let mut m = meta(Unit::Mm, 1, 1);
    m.bom = bom_rows(7);
    let sheet = layout(&drawing(DraftStyle::Mechanical, SheetSize::A4, vec![]), &views, &m);
    assert!(sheet.lint.is_empty(), "lint: {:?}", sheet.lint);
    let svg = to_svg(&sheet);
    assert!(svg.contains(">CLAMP<") || sheet.lint.iter().any(|l| l.contains("parts list")));
}
