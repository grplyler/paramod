//! Assembly behaviour on hand-built scenes (no language support needed).
use super::*;
use glam::{DAffine3, DVec3};
use pm_core::{Material, Part, Shape};

fn boxed(x: f64, y: f64, z: f64) -> Shape {
    Shape::Box { half: DVec3::new(x / 2.0, y / 2.0, z / 2.0) }
}

fn inst(name: &str, def: &str, path: &[&str], at: [f64; 3], inner: Shape) -> Part {
    Part {
        name: name.into(),
        shape: Shape::Transform(DAffine3::from_translation(DVec3::from(at)), Box::new(inner)),
        color: [0.7, 0.7, 0.7, 1.0],
        material: Material::Metal,
        path: path.iter().map(|s| s.to_string()).collect(),
        def: def.into(),
    }
}

fn scene(parts: Vec<Part>) -> Scene {
    Scene { parts, ..Default::default() }
}

fn load(parts: Vec<Part>) -> Engine {
    let mut e = Engine::new();
    e.scene = scene(parts);
    e.rebuild();
    e
}

fn block(i: usize, side: f64) -> Part {
    inst(&format!("blk {}", i + 1), "blk", &["rack"], [i as f64 * 20.0, 0.0, 0.0], boxed(side, 10.0, 10.0))
}

#[test]
fn hundred_instances_mesh_once() {
    let e = load((0..100).map(|i| block(i, 10.0)).collect());
    assert_eq!(e.mesh_builds(), 1);
    assert_eq!(e.meshes().len(), 100);
    for i in [0usize, 37, 99] {
        let b = e.meshes()[i].mesh.aabb().unwrap();
        assert!((b.min[0] - (i as f32 * 20.0 - 5.0)).abs() < 1e-3, "instance {i} at {}", b.min[0]);
        assert!((b.max[0] - b.min[0] - 10.0).abs() < 1e-3);
    }
    let tree = e.tree();
    assert_eq!(tree.len(), 1);
    assert_eq!((tree[0].name.as_str(), tree[0].kind, tree[0].children.len()), ("rack", NodeKind::Assembly, 100));
    assert_eq!(tree[0].children[41].part, Some(41));
}

#[test]
fn unchanged_definition_reuses_its_mesh() {
    let mut e = load(vec![block(0, 10.0), inst("plate", "plate", &["rack"], [0.0, 30.0, 0.0], boxed(40.0, 5.0, 5.0))]);
    assert_eq!(e.mesh_builds(), 2);
    // change the block's size only: one definition rebuilds
    e.scene = scene(vec![block(0, 12.0), inst("plate", "plate", &["rack"], [0.0, 30.0, 0.0], boxed(40.0, 5.0, 5.0))]);
    e.rebuild();
    assert_eq!(e.mesh_builds(), 3);
    // move only: nothing rebuilds
    e.scene = scene(vec![block(3, 12.0), inst("plate", "plate", &["rack"], [9.0, 30.0, 0.0], boxed(40.0, 5.0, 5.0))]);
    e.rebuild();
    assert_eq!(e.mesh_builds(), 3);
    // going back to an earlier size is still cached
    e.scene = scene(vec![block(0, 10.0)]);
    e.rebuild();
    assert_eq!(e.mesh_builds(), 3);
}

#[test]
fn mirrored_instance_keeps_outward_winding() {
    let mut p = block(0, 10.0);
    p.shape = Shape::Transform(DAffine3::from_scale(DVec3::new(-1.0, 1.0, 1.0)), Box::new(boxed(10.0, 10.0, 10.0)));
    let e = load(vec![p]);
    assert!((mesher::volume(&e.meshes()[0].mesh) - 1000.0).abs() < 1.0);
}

#[test]
fn step_names_instances_by_path() {
    let e = load((0..3).map(|i| block(i, 10.0)).collect());
    let step = String::from_utf8(e.export(ExportFormat::Step, None).unwrap()).unwrap();
    assert!(step.contains("rack/blk 3"), "{}", step.lines().filter(|l| l.contains("PRODUCT(")).collect::<Vec<_>>().join("\n"));
}

#[test]
fn assembly_drawing_has_grouped_parts_list_and_component_drawing_shows_one() {
    let mut parts: Vec<Part> = (0..4).map(|i| block(i, 10.0)).collect();
    parts.push(inst("plate", "plate", &["rack"], [0.0, 30.0, 0.0], boxed(40.0, 5.0, 5.0)));
    // same component name but a different shape is a separate line
    parts.push(inst("blk 5", "blk", &["rack"], [100.0, 0.0, 0.0], boxed(14.0, 10.0, 10.0)));
    let e = load(parts);
    let (shown, bom) = e.drawn("rack");
    assert_eq!(shown.len(), 6);
    let rows: Vec<(String, usize, String)> = bom.iter().map(|r| (r.name.clone(), r.qty, r.size.clone())).collect();
    assert_eq!(rows, vec![("blk".into(), 4, "10 x 10 x 10".into()), ("plate".into(), 1, "40 x 5 x 5".into()), ("blk".into(), 1, "14 x 10 x 10".into())]);
    assert_eq!(bom.iter().map(|r| r.item).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(bom[0].material, "metal");
    // a component name: one definition, at the origin, no list
    let (shown, bom) = e.drawn("plate");
    assert_eq!(shown.len(), 1);
    assert!(bom.is_empty());
    let b = shown[0].mesh.aabb().unwrap();
    assert!((b.min[0] + 20.0).abs() < 1e-3 && (b.max[0] - 20.0).abs() < 1e-3);
}

#[test]
fn drawing_named_after_a_repeated_subassembly_shows_one_copy() {
    let src = r#"
let wheel = comp("wheel", cyl(d = 20, h = 6, center = true) |> rot(90, 0, 0))
let stem  = comp("stem", cyl(d = 6, h = 30))
let caster = asm("caster", [stem, wheel |> move(0, 0, -10)])
assembly "cart" = [ [for i in 0..2: caster |> move(i * 100, 0, 0)] ]
drawing "caster" { view front }
drawing "cart" { view front }
"#;
    let mut e = crate::Engine::new();
    e.set_source(src);
    assert_eq!(e.summary().errors, 0, "{:?}", e.diagnostics());
    let one = e.drawn("caster").0;
    let all = e.drawn("cart").0;
    assert_eq!(one.len(), 2, "one caster: stem and wheel");
    assert_eq!(all.len(), 4);
}

#[test]
fn section_box_frames_the_visible_side() {
    use crate::section_box;
    let b = pm_core::Aabb { min: [-10.0, -5.0, 0.0], max: [10.0, 5.0, 4.0] };
    let cut = |s: &str| section_box(b, Some(crate::parse_section(s).unwrap()));
    assert_eq!(cut("x=2").unwrap().max, [2.0, 5.0, 4.0]);
    assert_eq!(cut("x=2").unwrap().min, [-10.0, -5.0, 0.0]);
    assert_eq!(cut("x=2,flip").unwrap().min, [2.0, -5.0, 0.0]);
    assert!(cut("z=-1").is_none(), "wholly beyond the plane");
    assert_eq!(section_box(b, None), Some(b));
}
