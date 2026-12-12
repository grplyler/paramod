//! Pure tests for the sketch canvas: view mapping, hit testing, snapping, names and each tool's edits.
use super::model::*;
use super::tools::*;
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
