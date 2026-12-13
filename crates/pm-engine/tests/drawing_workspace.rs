use pm_core::glam::{DVec2 as V, dvec2};
use pm_engine::Engine;
use pm_sheet::manual::{Book, Dimension, Edit, Measure, read, write};

#[test]
fn projected_measurements_and_invalid_pairs() {
    let a = [V::ZERO, dvec2(3., 4.)];
    let b = [dvec2(-4., 3.), dvec2(-1., 7.)];
    let h = [V::ZERO, V::X];
    let mark = |measure, at| Dimension { measure, at }.geometry().map(|m| m.value);
    for method in [Measure::Line(a), Measure::Points(a), Measure::Gap(a, b)] {
        assert!((mark(method, V::Y).unwrap() - 5.).abs() < 1e-9);
    }
    assert!(mark(Measure::Points([V::ZERO; 2]), V::Y).is_err());
    assert!(mark(Measure::Gap(a, h), V::Y).is_err());
    assert!(mark(Measure::Angle(a, b), V::Y).is_err());
    let slope = [V::ONE, V::ZERO];
    for (point, angle) in [
        (dvec2(4., 1.), 45.),
        (dvec2(-2., 3.), 135.),
        (dvec2(-4., -1.), 45.),
    ] {
        assert!((mark(Measure::Angle(h, slope), point).unwrap() - angle).abs() < 1e-8);
    }
}

#[test]
fn dimensions_follow_views_and_survive_export() {
    let mut engine = Engine::new();
    for source in [
        "part \"box\" = box(40,30,20)\n",
        "part \"box\" = box(40,30,20)\ndrawing \"box\" { view front; view right }\n",
    ] {
        engine.set_source(source);
        let key = engine.drawing_names()[0].clone();
        let original = engine.sheets(None).unwrap().remove(0);
        let v = &original.drawing.views[0];
        let h = v
            .edges
            .iter()
            .copied()
            .find(|[a, b]| (a.x - b.x).abs() > 30.)
            .unwrap();
        let vertical = v
            .edges
            .iter()
            .copied()
            .find(|[a, b]| (a.y - b.y).abs() > 15.)
            .unwrap();
        let parallel = v
            .edges
            .iter()
            .copied()
            .find(|[a, b]| (a.x - b.x).abs() > 30. && (a.y - h[0].y).abs() > 15.)
            .unwrap();
        assert_eq!(v.pick(v.paper(h[0]), true, 1.).unwrap().0, [h[0]; 2]);
        let dims = [
            Measure::Line(h),
            Measure::Points([h[0], parallel[1]]),
            Measure::Angle(h, vertical),
            Measure::Gap(h, parallel),
        ];
        let mut book = Book::new();
        let center = v.center + V::splat(5.);
        book.entry(key.clone()).or_default().entry(0).or_default().insert(
            0,
            Edit {
                center: Some(center),
                ratio: Some(0.5),
                hide_auto: true,
                dimensions: dims
                    .into_iter()
                    .map(|measure| Dimension {
                        measure,
                        at: h[0] + dvec2(9., 8.),
                    })
                    .collect(),
            },
        );
        let saved = write(source, &book).unwrap();
        assert_eq!(saved, write(&saved, &read(&saved).unwrap()).unwrap());
        assert_eq!(write(&saved, &Book::new()).unwrap(), source);
        engine.set_source(saved);
        let sheets = engine.sheets(Some(&key)).unwrap();
        let updated = &sheets[0].drawing.views;
        assert!(updated[0].center.distance(center) < 1e-8);
        assert_eq!(updated[0].ratio, 0.5);
        assert!(updated[0].model(updated[0].paper(h[0])).distance(h[0]) < 1e-8);
        assert_eq!(updated[1].center, original.drawing.views[1].center);
        assert!(updated[0].dimensions.iter().all(|d| updated[0].attached(d)));
        let svg = pm_sheet::to_svg(&sheets[0]);
        assert!(svg.contains("90°") && svg.contains(">40</text>") && svg.contains(">20</text>"));
        assert!(pm_sheet::to_pdf(&sheets).unwrap().starts_with(b"%PDF"));
        engine.set_source(engine.source().replace("40,30,20", "50,30,20"));
        let stale = engine.sheets(None).unwrap();
        assert!(stale[0].lint.iter().any(|s| s.contains("lost its references")));
    }
}
