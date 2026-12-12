//! `paramod --sketch-demo`: the sketch editor alone in a window on a sample sketch, for trying the
//! canvas before the workspace hosts it. Changed docs are fed straight back with `set_doc`.
use super::{SketchEditor, SketchEvent};
use gpui::{App, Bounds, WindowBounds, WindowOptions, prelude::*, px, size};
use pm_core::SketchDoc;

/// A plate with a hole and a construction centre line, as the workspace would pass it.
pub fn sample_doc() -> SketchDoc {
    let text = r#"
let plate = sketch {
  point p1 = [0, 0]
  point p2 = [80, 0]
  point p3 = [80, 50]
  point p4 = [0, 50]
  point p5 = [40, 25]
  point p6 = [-10, 25]
  point p7 = [90, 25]
  line l1 = p1 p2
  line l2 = p2 p3
  line l3 = p3 p4
  line l4 = p4 p1
  circle c1 = p5 10
  construction line l5 = p6 p7
  horizontal l1
  horizontal l3
  vertical l2
  vertical l4
  fix p1 = [0, 0]
}
"#;
    pm_lang::sketches(text).into_iter().next().unwrap_or_default()
}

pub fn requested() -> bool {
    std::env::args().any(|a| a == "--sketch-demo")
}

pub fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1100.), px(760.)), cx);
        let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let opened = cx.open_window(opts, |window, cx| {
            let ed = cx.new(|cx| {
                let mut e = SketchEditor::new(window, cx);
                e.set_doc(sample_doc(), cx);
                e
            });
            window.focus(&ed.read(cx).focus.clone(), cx);
            cx.subscribe(&ed, |ed, ev: &SketchEvent, cx| match ev {
                SketchEvent::Changed(d) => {
                    eprintln!("sketch-demo: Changed ({} points, {} entities, dof {})", d.points.len(), d.entities.len(), d.solved.dof);
                    let d = d.clone();
                    ed.update(cx, |e, cx| e.set_doc(d, cx));
                }
                SketchEvent::Finished => cx.quit(),
            })
            .detach();
            ed
        });
        cx.spawn(async move |_| {
            if let Err(e) = opened.await {
                eprintln!("sketch-demo: {e:#}");
            }
        })
        .detach();
        cx.activate(true);
    });
}
