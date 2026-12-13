//! Pure tests for the sketch canvas: view mapping, hit testing, snapping, names and each tool's edits.
use super::model::*;
use super::tools::*;
use super::overlay;
use pm_core::{SkConstraintKind as K, SkEntityKind as E, SketchDoc};

fn plate() -> SketchDoc {
    super::demo::sample_doc()
}

fn snap_none(p: V2) -> Snap {
    Snap { pos: p, kind: SnapKind::None }
}

fn has(doc: &SketchDoc, kind: K, refs: &[&str]) -> bool {
    doc.constraints.iter().any(|c| c.kind == kind && c.refs.iter().map(|s| s.as_str()).eq(refs.iter().copied()))
}

#[test]
fn sketch_sample_parses_and_solves() {
    let d = plate();
    assert_eq!(d.name, "plate");
    assert_eq!(d.points.len(), 7);
    assert_eq!(d.entities.len(), 6);
    assert_eq!(d.solved.points.len(), 7);
    assert!(d.solved.dof > 0, "sample is under-constrained");
}

#[test]
fn sketch_view_roundtrip_pan_zoom_fit() {
    let mut v = View2 { center: [10.0, 5.0], scale: 3.0, size: [400.0, 300.0] };
    let w = [12.5, -7.0];
    let s = v.to_screen(w);
    let back = v.to_world(s);
    assert!(dist(w, back) < 1e-9);
    // y is up in the sketch, down on screen
    assert!(v.to_screen([10.0, 6.0])[1] < v.to_screen([10.0, 5.0])[1]);
    // zoom keeps the anchor fixed
    let anchor = [50.0, 80.0];
    let before = v.to_world(anchor);
    v.zoom_about(anchor, 2.5);
    assert!(dist(before, v.to_world(anchor)) < 1e-9);
    assert!((v.scale - 7.5).abs() < 1e-9);
    // pan moves content with the cursor
    let s0 = v.to_screen([0.0, 0.0]);
    v.pan(10.0, -4.0);
    let s1 = v.to_screen([0.0, 0.0]);
    assert!((s1[0] - s0[0] - 10.0).abs() < 1e-9 && (s1[1] - s0[1] + 4.0).abs() < 1e-9);
    // fit puts the box inside the view
    v.fit(Some(([0.0, 0.0], [100.0, 20.0])));
    let a = v.to_screen([0.0, 0.0]);
    let b = v.to_screen([100.0, 20.0]);
    assert!(a[0] >= 0.0 && b[0] <= 400.0 && b[1] >= 0.0 && a[1] <= 300.0);
    assert!((v.to_world([200.0, 150.0])[0] - 50.0).abs() < 1e-9);
}

#[test]
fn sketch_grid_step_is_125() {
    let v = View2 { center: [0.0; 2], scale: 4.0, size: [100.0; 2] };
    let s = v.grid_step(12.0);
    assert!(s * 4.0 >= 12.0);
    assert!([1.0, 2.0, 5.0, 10.0].iter().any(|m| (s / m).log10().fract().abs() < 1e-9));
    assert_eq!(s, 5.0);
}

#[test]
fn sketch_hit_points_before_entities() {
    let d = plate();
    assert_eq!(hit(&d, [0.3, 0.2], 1.0), Some(Sel::Point("p1".into())));
    assert_eq!(hit(&d, [40.0, 0.4], 1.0), Some(Sel::Entity("l1".into())));
    assert_eq!(hit(&d, [80.5, 20.0], 1.0), Some(Sel::Entity("l2".into())));
    // circle edge, not its inside
    assert_eq!(hit(&d, [40.0, 35.2], 1.0), Some(Sel::Entity("c1".into())));
    assert_eq!(hit(&d, [44.0, 30.0], 1.0), None);
    // construction line
    assert_eq!(hit(&d, [-5.0, 25.3], 1.0), Some(Sel::Entity("l5".into())));
    assert_eq!(hit(&d, [200.0, 200.0], 1.0), None);
}

#[test]
fn sketch_hit_arc_only_on_its_sweep() {
    let mut d = SketchDoc { name: "s".into(), ..Default::default() };
    add_arc(&mut d, &snap_none([0.0, 0.0]), &snap_none([10.0, 0.0]), [0.0, 5.0]).unwrap();
    resolve(&mut d);
    // quarter arc CCW from +x to +y
    let m = [10.0 * (0.785f64).cos(), 10.0 * (0.785f64).sin()];
    assert_eq!(hit(&d, m, 0.5), Some(Sel::Entity("a1".into())));
    assert_eq!(hit(&d, [-10.0, 0.0], 0.5), None);
    assert_eq!(hit(&d, [0.0, -10.0], 0.5), None);
}

#[test]
fn sketch_box_select_whole_items_only() {
    let d = plate();
    let s = box_select(&d, [-1.0, -1.0], [81.0, 51.0]);
    for n in ["p1", "p2", "p3", "p4", "p5"] {
        assert!(s.contains(&Sel::Point(n.into())), "{n}");
    }
    for n in ["l1", "l2", "l3", "l4", "c1"] {
        assert!(s.contains(&Sel::Entity(n.into())), "{n}");
    }
    assert!(!s.contains(&Sel::Entity("l5".into())), "l5 sticks out");
    // a box that cuts the circle does not take it
    let s = box_select(&d, [35.0, 20.0], [45.0, 30.0]);
    assert_eq!(s, vec![Sel::Point("p5".into())]);
}

#[test]
fn sketch_snap_priorities() {
    let d = plate();
    // point wins
    let s = snap(&d, [80.4, 49.7], None, 1.0, &[]);
    assert_eq!(s, Snap { pos: [80.0, 50.0], kind: SnapKind::Point("p3".into()) });
    // excluded point is skipped
    assert_eq!(snap(&d, [80.4, 49.7], None, 1.0, &["p3"]).kind, SnapKind::None);
    // origin (p1 is at the origin too, so use an empty doc)
    let e = SketchDoc::default();
    assert_eq!(snap(&e, [0.3, -0.2], None, 1.0, &[]).kind, SnapKind::Origin);
    // horizontal / vertical from the anchor
    let h = snap(&e, [30.0, 10.4], Some([5.0, 10.0]), 1.0, &[]);
    assert_eq!(h, Snap { pos: [30.0, 10.0], kind: SnapKind::Horizontal });
    let v = snap(&e, [5.5, 40.0], Some([5.0, 10.0]), 1.0, &[]);
    assert_eq!(v, Snap { pos: [5.0, 40.0], kind: SnapKind::Vertical });
    assert_eq!(snap(&e, [20.0, 30.0], Some([5.0, 10.0]), 1.0, &[]).kind, SnapKind::None);
}

#[test]
fn sketch_names_never_reused() {
    let mut d = plate();
    assert_eq!(new_name(&d, "p"), "p8");
    assert_eq!(new_name(&d, "l"), "l6");
    assert_eq!(new_name(&d, "c"), "c2");
    assert_eq!(new_name(&d, "a"), "a1");
    d.points.push(pm_core::SkPoint { name: "p20".into(), x: 0.0, y: 0.0 });
    assert_eq!(new_name(&d, "p"), "p21");
}

#[test]
fn sketch_line_tool_chains_and_closes() {
    let mut d = SketchDoc { name: "s".into(), ..Default::default() };
    let mut t = Tools::default();
    t.set(Tool::Line);
    assert!(!t.click(&mut d, Snap { pos: [0.0, 0.0], kind: SnapKind::Origin }));
    assert!(d.points.is_empty(), "first click places nothing yet");
    assert!(t.click(&mut d, Snap { pos: [20.0, 0.0], kind: SnapKind::Horizontal }));
    assert!(t.click(&mut d, Snap { pos: [20.0, 10.0], kind: SnapKind::Vertical }));
    assert!(t.click(&mut d, snap_none([3.0, 12.0])));
    // close on the start point
    assert!(t.click(&mut d, Snap { pos: [0.0, 0.0], kind: SnapKind::Point("p1".into()) }));
    assert_eq!(t.pending, Pending::None, "closing ends the chain");
    assert_eq!(d.points.len(), 4);
    assert_eq!(d.entities.len(), 4);
    let l4 = &d.entities[3];
    assert_eq!(l4.kind, E::Line { a: "p4".into(), b: "p1".into() });
    assert!(has(&d, K::Fix, &["p1"]), "origin snap fixes the point");
    assert!(has(&d, K::Horizontal, &["l1"]));
    assert!(has(&d, K::Vertical, &["l2"]));
    assert_eq!(d.constraints.len(), 3);
    resolve(&mut d);
    assert!(d.solved.closed, "{}", d.solved.message);
    // pm-lang can print it
    assert!(pm_lang::write_sketch("", &d).is_ok());
}

#[test]
fn sketch_line_tool_esc_ends_chain_and_reuses_points() {
    let mut d = plate();
    let mut t = Tools::default();
    t.set(Tool::Line);
    t.click(&mut d, Snap { pos: [80.0, 50.0], kind: SnapKind::Point("p3".into()) });
    assert!(t.click(&mut d, snap_none([100.0, 70.0])));
    assert_eq!(d.entities.last().unwrap().kind, E::Line { a: "p3".into(), b: "p8".into() });
    assert_eq!(d.points.len(), 8, "reused p3, added only p8");
    assert!(t.escape());
    assert_eq!(t.pending, Pending::None);
    assert_eq!(t.tool, Tool::Line);
    assert!(!t.escape());
    assert_eq!(t.tool, Tool::Select);
}

#[test]
fn sketch_line_tool_refuses_duplicate_segment() {
    let mut d = SketchDoc { name: "s".into(), ..Default::default() };
    let mut t = Tools::default();
    t.set(Tool::Line);
    t.click(&mut d, snap_none([0.0, 0.0]));
    assert!(t.click(&mut d, snap_none([10.0, 5.0])));
    assert!(!t.click(&mut d, Snap { pos: [0.0, 0.0], kind: SnapKind::Point("p1".into()) }), "back onto the same line");
    assert_eq!(d.entities.len(), 1);
    assert!(matches!(t.pending, Pending::Line { .. }), "chain continues");
}

#[test]
fn sketch_rect_tool() {
    let mut d = SketchDoc { name: "s".into(), ..Default::default() };
    let mut t = Tools::default();
    t.set(Tool::Rect);
    assert!(!t.click(&mut d, snap_none([10.0, 10.0])));
    assert!(t.click(&mut d, snap_none([40.0, 30.0])));
    assert_eq!(d.points.len(), 4);
    assert_eq!(d.entities.len(), 4);
    let hs = d.constraints.iter().filter(|c| c.kind == K::Horizontal).count();
    let vs = d.constraints.iter().filter(|c| c.kind == K::Vertical).count();
    assert_eq!((hs, vs), (2, 2));
    resolve(&mut d);
    assert!(d.solved.closed);
    assert_eq!(bbox(&d), Some(([10.0, 10.0], [40.0, 30.0])));
    // degenerate rectangle refused, tool keeps waiting for the second corner
    t.click(&mut d, snap_none([0.0, 0.0]));
    assert!(!t.click(&mut d, snap_none([0.0, 5.0])));
    assert!(matches!(t.pending, Pending::Rect { .. }));
}

#[test]
fn sketch_circle_arc_point_tools() {
    let mut d = SketchDoc { name: "s".into(), ..Default::default() };
    let mut t = Tools::default();
    t.set(Tool::Circle);
    t.click(&mut d, snap_none([5.0, 5.0]));
    assert!(t.click(&mut d, snap_none([8.0, 9.0])));
    assert_eq!(d.entities[0].kind, E::Circle { center: "p1".into(), r: 5.0 });

    t.set(Tool::Arc);
    t.click(&mut d, Snap { pos: [5.0, 5.0], kind: SnapKind::Point("p1".into()) });
    t.click(&mut d, snap_none([15.0, 5.0]));
    assert!(t.click(&mut d, snap_none([5.0, 30.0])));
    let E::Arc { center, start, end } = &d.entities[1].kind else { panic!() };
    assert_eq!((center.as_str(), start.as_str(), end.as_str()), ("p1", "p2", "p3"));
    let e = d.points.iter().find(|p| p.name == "p3").unwrap();
    assert!((e.x - 5.0).abs() < 1e-9 && (e.y - 15.0).abs() < 1e-9, "end on the radius");
    assert_eq!(d.entities[1].name, "a1");

    t.set(Tool::Point);
    assert!(t.click(&mut d, snap_none([50.0, 50.0])));
    assert_eq!(d.points.last().unwrap().name, "p4");
    assert!(!t.click(&mut d, Snap { pos: [50.0, 50.0], kind: SnapKind::Point("p4".into()) }), "no duplicate point");
}

#[test]
fn sketch_construction_toggle() {
    let mut d = plate();
    assert!(toggle_construction(&mut d, &[Sel::Entity("l1".into()), Sel::Entity("l5".into()), Sel::Point("p1".into())]));
    assert!(d.entities[0].construction);
    assert!(!d.entities[5].construction);
    assert!(!toggle_construction(&mut d, &[Sel::Point("p1".into())]));
}

#[test]
fn sketch_delete_cascades() {
    let mut d = plate();
    // deleting a line keeps endpoints still used by other lines, drops its constraints
    assert!(delete(&mut d, &[Sel::Entity("l1".into())]));
    assert!(entity_index(&d, "l1").is_none());
    assert_eq!(d.points.len(), 7);
    assert!(!d.constraints.iter().any(|c| c.refs.contains(&"l1".to_string())));
    // deleting the circle drops its now-unused centre
    assert!(delete(&mut d, &[Sel::Entity("c1".into())]));
    assert!(point_index(&d, "p5").is_none());
    // deleting a point removes the entities using it and its fix
    assert!(delete(&mut d, &[Sel::Point("p1".into())]));
    assert!(entity_index(&d, "l4").is_none());
    assert!(!has(&d, K::Fix, &["p1"]));
    assert!(point_index(&d, "p4").is_some(), "still used by l3");
    resolve(&mut d);
    assert!(pm_lang::write_sketch("", &d).is_ok());
    assert!(!delete(&mut d, &[]));
}

#[test]
fn sketch_drag_moves_free_geometry_and_respects_constraints() {
    let d = plate();
    // p3 is free: drag it by (+10, +5); the rectangle stays rectangular
    let moved = vec![("p3".to_string(), [80.0, 50.0])];
    let out = drag_step(&d, &moved, [10.0, 5.0]).expect("drag solves");
    let pos = positions(&out);
    let at = |n: &str| pos[point_index(&out, n).unwrap()];
    assert!(dist(at("p3"), [90.0, 55.0]) < 1e-3);
    assert!((at("p2")[0] - 90.0).abs() < 1e-3, "l2 stays vertical");
    assert!((at("p4")[1] - 55.0).abs() < 1e-3, "l3 stays horizontal");
    assert!(dist(at("p1"), [0.0, 0.0]) < 1e-6, "fixed point stays");
    // guesses are baked, and no temporary fix leaks
    assert!((out.points[2].x - 90.0).abs() < 1e-3);
    assert_eq!(out.constraints.len(), d.constraints.len());
    // the fixed point cannot be dragged
    assert!(drag_step(&d, &[("p1".to_string(), [0.0, 0.0])], [5.0, 5.0]).is_none());
    // an entity drags all its points
    assert_eq!(drag_points(&d, &Sel::Entity("l2".into())), vec!["p2", "p3"]);
    assert_eq!(drag_points(&d, &Sel::Entity("c1".into())), vec!["p5"]);
}

#[test]
fn sketch_status_and_state() {
    let mut d = plate();
    assert_eq!(solve_state(&d), SolveState::Under);
    assert!(status_text(&d).contains("degrees of freedom"));
    d.solved.dof = 0;
    d.solved.converged = true;
    d.solved.message.clear();
    assert_eq!(status_text(&d), "Fully constrained");
    assert_eq!(solve_state(&d), SolveState::Full);
    d.solved.converged = false;
    d.solved.message = "constraints conflict".into();
    assert_eq!(solve_state(&d), SolveState::Failed);
}

#[test]
fn sketch_tool_keys() {
    assert_eq!(Tool::from_key("l"), Some(Tool::Line));
    assert_eq!(Tool::from_key("r"), Some(Tool::Rect));
    assert_eq!(Tool::from_key("c"), Some(Tool::Circle));
    assert_eq!(Tool::from_key("a"), Some(Tool::Arc));
    assert_eq!(Tool::from_key("p"), Some(Tool::Point));
    assert_eq!(Tool::from_key("esc"), None);
    assert_eq!(Tool::from_key("z"), None);
}

// ---- T25: constraints, dimensions, field, overlay ----------------------------------------------

fn dimmed() -> SketchDoc {
    super::demo::dimensioned_doc()
}

fn pt(n: &str) -> Sel {
    Sel::Point(n.into())
}
fn en(n: &str) -> Sel {
    Sel::Entity(n.into())
}

#[test]
fn constraint_applicability_follows_the_selection() {
    let d = plate();
    let ok = |t: CTool, sel: &[Sel]| !constraints_for(&d, t, sel).is_empty();
    // nothing selected: nothing fits
    assert_eq!(applicable(&d, &[]), [false; 9]);
    // one point: only Fix
    let a = applicable(&d, &[pt("p6")]);
    assert_eq!(a, [false, false, false, false, false, false, false, false, true]);
    // two points: coincident, fix
    assert!(ok(CTool::Coincident, &[pt("p5"), pt("p6")]));
    assert!(ok(CTool::Fix, &[pt("p5"), pt("p6")]));
    assert!(!ok(CTool::Midpoint, &[pt("p5"), pt("p6")]));
    // a line: horizontal/vertical (l5 has neither), not l1 horizontal again
    assert!(ok(CTool::Horizontal, &[en("l5")]));
    assert!(ok(CTool::Vertical, &[en("l5")]));
    assert!(!ok(CTool::Horizontal, &[en("l1")]), "already horizontal");
    assert!(!ok(CTool::Vertical, &[en("l1")]), "would collapse the line");
    // two lines
    assert!(ok(CTool::Parallel, &[en("l1"), en("l5")]));
    assert!(ok(CTool::Perpendicular, &[en("l1"), en("l5")]));
    assert!(ok(CTool::Equal, &[en("l1"), en("l3")]));
    assert!(!ok(CTool::Tangent, &[en("l1"), en("l5")]));
    // line + circle: tangent
    assert!(ok(CTool::Tangent, &[en("l1"), en("c1")]));
    assert!(ok(CTool::Tangent, &[en("c1"), en("l1")]), "order of selection does not matter");
    assert!(!ok(CTool::Parallel, &[en("l1"), en("c1")]));
    // point + line: midpoint, and coincident means "on"
    assert!(ok(CTool::Midpoint, &[pt("p5"), en("l1")]));
    let on = constraints_for(&d, CTool::Coincident, &[pt("p5"), en("l1")]);
    assert_eq!(on.len(), 1);
    assert_eq!(on[0].kind, K::On);
    // the line's own end point is already on it
    assert!(!ok(CTool::Coincident, &[pt("p1"), en("l1")]));
    // constraints in the selection are ignored
    assert!(!ok(CTool::Horizontal, &[Sel::Constraint(0)]));
}

#[test]
fn constraint_edits_land_in_the_doc_and_resolve() {
    let mut d = plate();
    let dof0 = d.solved.dof;
    let new = constraints_for(&d, CTool::Horizontal, &[en("l5")]);
    assert_eq!(new.len(), 1);
    apply_constraints(&mut d, new).unwrap();
    assert!(has(&d, K::Horizontal, &["l5"]));
    assert!(d.solved.dof < dof0, "a constraint removes a degree of freedom");
    // adding it again is not offered
    assert!(constraints_for(&d, CTool::Horizontal, &[en("l5")]).is_empty());
    // coincident chains from the first point
    let c = constraints_for(&d, CTool::Coincident, &[pt("p5"), pt("p6"), pt("p7")]);
    assert_eq!(c.len(), 2);
    assert!(c.iter().all(|c| c.kind == K::Coincident && c.refs[0] == "p5"));
    // equal on three lines: l1 = l3, l1 = l5
    assert_eq!(constraints_for(&d, CTool::Equal, &[en("l1"), en("l3"), en("l5")]).len(), 2);
    // fix writes the current position
    let f = constraints_for(&d, CTool::Fix, &[pt("p2")]);
    assert_eq!(f[0].expr.as_deref(), Some("[80, 0]"));
    // fix on a line fixes both ends
    assert_eq!(constraints_for(&d, CTool::Fix, &[en("l2")]).len(), 2);
    // and it round-trips through the source text
    let src = pm_lang::write_sketch("", &d).unwrap();
    let back = pm_lang::sketches(&src).remove(0);
    assert!(has(&back, K::Horizontal, &["l5"]));
}

#[test]
fn tangent_midpoint_perpendicular_each_apply() {
    let mut d = plate();
    // make the circle tangent to the bottom edge: the circle moves, the sketch still solves
    { let n = constraints_for(&d, CTool::Tangent, &[en("l1"), en("c1")]); apply_constraints(&mut d, n).unwrap(); }
    assert!(has(&d, K::Tangent, &["l1", "c1"]));
    assert!(d.solved.converged);
    let mut d = plate();
    { let n = constraints_for(&d, CTool::Midpoint, &[pt("p5"), en("l5")]); apply_constraints(&mut d, n).unwrap(); }
    assert!(has(&d, K::Midpoint, &["p5", "l5"]));
    let mut d = plate();
    { let n = constraints_for(&d, CTool::Perpendicular, &[en("l5"), en("l2")]); apply_constraints(&mut d, n).unwrap(); }
    assert!(has(&d, K::Perpendicular, &["l5", "l2"]));
    assert!(d.solved.converged);
    let mut d = plate();
    { let n = constraints_for(&d, CTool::Coincident, &[pt("p5"), en("l5")]); apply_constraints(&mut d, n).unwrap(); }
    assert!(has(&d, K::On, &["p5", "l5"]));
}

#[test]
fn dimensions_pick_the_right_kind_and_measure() {
    let d = dimmed();
    let p = dimension_for(&d, &[en("l4")]).unwrap();
    assert_eq!((p.kind, p.refs.clone()), (K::Length, vec!["l4".to_string()]));
    assert!((p.value - 50.0).abs() < 1e-6);
    let p = dimension_for(&d, &[pt("p1"), pt("p3")]).unwrap();
    assert_eq!(p.kind, K::Distance);
    assert!((p.value - (80f64.hypot(50.0))).abs() < 1e-6);
    let p = dimension_for(&d, &[en("c1")]).unwrap();
    assert_eq!(p.kind, K::Radius);
    assert!((p.value - 10.0).abs() < 1e-6);
    // two lines: angle, ordered so it is positive
    let p = dimension_for(&d, &[en("l1"), en("l2")]).unwrap();
    assert_eq!(p.kind, K::Angle);
    assert!((p.value - 90.0).abs() < 1e-6);
    let q = dimension_for(&d, &[en("l2"), en("l1")]).unwrap();
    assert!(q.value > 0.0 && (q.value - 90.0).abs() < 1e-6, "{q:?}");
    assert_eq!(q.refs, vec!["l1", "l2"], "swapped so the angle is positive");
    // things that do not make a dimension
    assert!(dimension_for(&d, &[pt("p1")]).is_none());
    assert!(dimension_for(&d, &[pt("p1"), en("l1")]).is_none());
    assert!(dimension_for(&d, &[en("l1"), en("c1")]).is_none());
    assert!(dimension_for(&d, &[pt("p1"), pt("p1")]).is_none());
}

#[test]
fn dimension_edits_add_replace_and_refuse() {
    let mut d = plate();
    let plan = dimension_for(&d, &[en("l1")]).unwrap();
    // a param expression is kept as source, the value drives the solve
    add_dimension(&mut d, &plan, "width / 2", 40.0).unwrap();
    let c = d.constraints.last().unwrap();
    assert_eq!((c.kind, c.expr.as_deref(), c.value), (K::Length, Some("width / 2"), Some(40.0)));
    assert!((d.solved.points[1][0] - d.solved.points[0][0] - 40.0).abs() < 1e-6, "p2 moved to 40");
    let n = d.constraints.len();
    // a second dimension on the same line replaces it
    add_dimension(&mut d, &plan, "30", 30.0).unwrap();
    assert_eq!(d.constraints.len(), n);
    assert_eq!(d.constraints.last().unwrap().expr.as_deref(), Some("30"));
    // editing in place
    let ci = d.constraints.len() - 1;
    set_dimension(&mut d, ci, "w2", 25.0).unwrap();
    assert_eq!(d.constraints[ci].expr.as_deref(), Some("w2"));
    assert_eq!(d.constraints[ci].value, Some(25.0));
    // non-positive lengths and non-dimensions are refused, doc untouched
    let before = d.clone();
    assert!(set_dimension(&mut d, ci, "-5", -5.0).is_err());
    assert!(set_dimension(&mut d, 0, "5", 5.0).is_err());
    assert_eq!(d, before);
    // survives the source round trip with its expression
    let src = pm_lang::write_sketch("param w2 = 25\n", &d).unwrap();
    let back = pm_lang::sketches(&src).remove(0);
    assert!(back.constraints.iter().any(|c| c.kind == K::Length && c.expr.as_deref() == Some("w2") && c.value == Some(25.0)));
}

#[test]
fn a_dimension_that_conflicts_is_refused_with_the_solver_message() {
    let mut d = dimmed();
    let before = d.clone();
    let plan = dimension_for(&d, &[pt("p1"), pt("p2")]).unwrap();
    let err = add_dimension(&mut d, &plan, "30", 30.0).unwrap_err();
    assert!(err.contains("conflict"), "{err}");
    assert_eq!(d, before, "the doc is left as it was");
}

#[test]
fn deleting_a_constraint_or_dimension() {
    let mut d = dimmed();
    let n = d.constraints.len();
    let ci = d.constraints.iter().position(|c| c.kind == K::Radius).unwrap();
    assert!(delete(&mut d, &[Sel::Constraint(ci)]));
    assert_eq!(d.constraints.len(), n - 1);
    assert!(!d.constraints.iter().any(|c| c.kind == K::Radius));
    assert_eq!(d.points.len(), 7, "geometry stays");
    let ci = d.constraints.iter().position(|c| c.kind == K::Horizontal).unwrap();
    assert!(delete(&mut d, &[Sel::Constraint(ci)]));
    assert_eq!(d.constraints.len(), n - 2);
}

#[test]
fn dimension_tool_click_sequences() {
    let d = dimmed();
    let mut t = Tools::default();
    t.set(Tool::Dimension);
    // circle: radius straight away
    assert!(matches!(t.dim_click(&d, Some(en("c1"))), DimClick::Ready(p) if p.kind == K::Radius));
    // two points
    assert_eq!(t.dim_click(&d, Some(pt("p1"))), DimClick::Picked);
    assert!(matches!(t.dim_click(&d, Some(pt("p1"))), DimClick::Note(_)), "same point twice");
    assert!(matches!(t.dim_click(&d, Some(pt("p3"))), DimClick::Ready(p) if p.kind == K::Distance));
    // a line, then the same line: length
    assert_eq!(t.dim_click(&d, Some(en("l1"))), DimClick::Picked);
    assert!(matches!(t.dim_click(&d, Some(en("l1"))), DimClick::Ready(p) if p.kind == K::Length));
    // a line, then empty space: length; a line then another: angle
    assert_eq!(t.dim_click(&d, Some(en("l1"))), DimClick::Picked);
    assert!(matches!(t.dim_click(&d, None), DimClick::Ready(p) if p.kind == K::Length));
    assert_eq!(t.dim_click(&d, Some(en("l1"))), DimClick::Picked);
    assert!(matches!(t.dim_click(&d, Some(en("l2"))), DimClick::Ready(p) if p.kind == K::Angle));
    // Enter after a line picks its length
    assert_eq!(t.dim_click(&d, Some(en("l3"))), DimClick::Picked);
    assert!(matches!(t.dim_confirm(&d), Some(p) if p.kind == K::Length && p.refs == ["l3"]));
    assert_eq!(t.pending, Pending::None);
    // Esc drops the pick
    assert_eq!(t.dim_click(&d, Some(pt("p1"))), DimClick::Picked);
    assert!(t.escape());
    assert_eq!(t.pending, Pending::None);
    // keys
    assert_eq!(Tool::from_key("d"), Some(Tool::Dimension));
}

#[test]
fn expression_checking_uses_the_language() {
    use super::expr::*;
    let ps = vec![("width".to_string(), 60.0), ("n".to_string(), 3.0)];
    assert_eq!(validate("40", &ps), Ok(40.0));
    assert_eq!(validate(" width / 2 ", &ps), Ok(30.0));
    assert_eq!(validate("width * n - 10", &ps), Ok(170.0));
    assert!((validate("sqrt(n)", &ps).unwrap() - 3f64.sqrt()).abs() < 1e-12);
    // the engine's own messages come back
    assert!(validate("nope * 2", &ps).unwrap_err().contains("undefined name `nope`"));
    assert!(validate("width +", &ps).unwrap_err().contains("expected an expression"));
    assert!(validate("(1", &ps).unwrap_err().contains("expected `)`"));
    assert!(validate("1 / 0", &ps).unwrap_err().contains("division by zero"));
    assert!(validate("", &ps).is_err());
    assert!(validate("\"text\"", &ps).is_err());
    assert!(validate("1\nlet x = 2", &ps).is_err());
}

#[test]
fn field_selected_text_is_replaced_by_typing() {
    use super::expr::*;
    let mut f = Field::new("40");
    f.insert("w");
    assert_eq!((f.text.as_str(), f.cursor, f.all), ("w", 1, false));
    let mut g = Field::new("40");
    g.backspace();
    assert_eq!((g.text.as_str(), g.cursor), ("", 0));
    assert!(!Field::new("").all);
}

#[test]
fn field_editing_and_completion() {
    use super::expr::*;
    let mut f = Field::new("wid");
    assert_eq!(f.cursor, 3);
    assert!(f.all, "a field opened on text has it selected");
    f.left(); // a cursor key keeps the text and drops the selection
    f.right();
    f.insert("th");
    assert_eq!(f.text, "width");
    f.left();
    f.left();
    f.backspace();
    assert_eq!((f.text.as_str(), f.cursor), ("with", 2));
    f.delete();
    assert_eq!(f.text, "wih");
    f.home();
    assert!(f.key("x", Some("x")));
    assert_eq!(f.text, "xwih");
    assert!(!f.key("enter", Some("\n")), "Enter is the caller's");
    assert!(!f.key("tab", None));
    // typed text never carries control characters
    let mut g = Field::new("");
    g.insert("a\nb");
    assert_eq!(g.text, "ab");
    // completion works on the word before the cursor, not the whole text
    let params: Vec<String> = ["width", "wall", "depth", "width2"].iter().map(|s| s.to_string()).collect();
    assert_eq!(completions("2 * wi", &params), vec!["width", "width2"]);
    assert_eq!(completions("w", &params), vec!["wall", "width", "width2"]);
    assert!(completions("2 * ", &params).is_empty());
    assert!(completions("3x", &params).is_empty(), "a word does not start with a digit");
    assert!(completions("depth", &params).is_empty(), "already typed in full");
    let mut h = Field::new("2 * wi + 1");
    for _ in 0..4 {
        h.left();
    }
    h.complete("width");
    assert_eq!(h.text, "2 * width + 1");
    assert_eq!(h.cursor, "2 * width".len());
    assert_eq!(dim_label(Some("40"), Some(40.0), false), "40");
    assert_eq!(dim_label(Some("width / 2"), Some(30.0), false), "width / 2 = 30");
    assert_eq!(dim_label(Some("45"), Some(45.0), true), "45\u{b0}");
}

fn all_rects(items: &[overlay::Item]) -> Vec<overlay::Rect> {
    items.iter().map(|i| i.rect).collect()
}

fn full_doc() -> SketchDoc {
    // plate with every kind of constraint and dimension on it
    let mut d = dimmed();
    { let n = constraints_for(&d, CTool::Equal, &[en("l1"), en("l3")]); apply_constraints(&mut d, n).unwrap(); }
    { let n = constraints_for(&d, CTool::Midpoint, &[pt("p5"), en("l5")]); apply_constraints(&mut d, n).unwrap(); }
    { let n = constraints_for(&d, CTool::Perpendicular, &[en("l1"), en("l2")]); apply_constraints(&mut d, n).unwrap(); }
    for (picks, e, v) in [
        (vec![pt("p1"), pt("p3")], "100", 100.0),
        (vec![en("l5")], "90", 90.0),
    ] {
        let plan = dimension_for(&d, &picks).unwrap();
        let _ = add_dimension(&mut d, &plan, e, v);
    }
    d
}

#[test]
fn dimension_text_sits_clear_of_the_geometry_and_of_each_other() {
    for doc in [dimmed(), full_doc()] {
        for scale in [2.0, 4.0, 8.0] {
            let mut view = View2 { size: [900.0, 650.0], ..View2::default() };
            view.fit(bbox(&doc));
            view.scale = view.scale.min(scale * 2.0).max(scale);
            let items = overlay::layout(&doc, &view);
            assert!(!items.is_empty());
            let geom = overlay::geometry(&doc, &view);
            let rects = all_rects(&items);
            for (i, it) in items.iter().enumerate() {
                if it.dim {
                    for g in &geom {
                        assert!(!it.rect.hits_poly(g), "dimension text {:?} sits on geometry at scale {scale}", it.text);
                    }
                }
                for (j, r) in rects.iter().enumerate() {
                    if i != j {
                        assert!(!it.rect.overlaps(r), "{:?} overlaps {:?} at scale {scale}", it.text, items[j].text);
                    }
                }
            }
        }
    }
}

#[test]
fn every_dimension_and_constraint_gets_a_graphic_that_can_be_hit() {
    let doc = full_doc();
    let mut view = View2 { size: [900.0, 650.0], ..View2::default() };
    view.fit(bbox(&doc));
    let items = overlay::layout(&doc, &view);
    for (ci, c) in doc.constraints.iter().enumerate() {
        if matches!(c.kind, K::Fix) {
            continue;
        }
        let it = items.iter().find(|i| i.ci == ci);
        let it = it.unwrap_or_else(|| panic!("no graphic for {c:?}"));
        assert_eq!(it.dim, c.kind.is_dimension());
        assert_eq!(overlay::hit_item(&items, it.rect.center()), Some(ci));
        if it.dim {
            assert!(it.lines.len() >= 2, "witness/dimension lines for {c:?}");
        }
    }
    // far from everything
    assert_eq!(overlay::hit_item(&items, [-500.0, -500.0]), None);
    // dimensions show their expression and value
    let texts: Vec<&str> = items.iter().filter(|i| i.dim).map(|i| i.text.as_str()).collect();
    assert!(texts.contains(&"width = 80"), "{texts:?}");
    assert!(texts.iter().any(|t| t.starts_with("R hole_d / 2")), "{texts:?}");
}

#[test]
fn two_dimensions_on_one_edge_do_not_stack() {
    // distance p1-p2 next to length l1 would sit on the same spot; Distance is refused as a
    // conflict, so use a Dx on the same pair (read from source)
    let src = "param width = 80\nlet s = sketch {\n point a = [0, 0]\n point b = [80, 0]\n point c = [80, 40]\n line ab = a b\n line bc = b c\n fix a\n horizontal ab\n vertical bc\n length ab = width\n dx a b = width\n length bc = 40\n}\n";
    let d = pm_lang::sketches(src).remove(0);
    let mut view = View2 { size: [800.0, 600.0], ..View2::default() };
    view.fit(bbox(&d));
    let items = overlay::layout(&d, &view);
    let dims: Vec<_> = items.iter().filter(|i| i.dim).collect();
    assert_eq!(dims.len(), 3);
    for a in 0..dims.len() {
        for b in a + 1..dims.len() {
            assert!(!dims[a].rect.overlaps(&dims[b].rect));
        }
    }
}
