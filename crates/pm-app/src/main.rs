//! paramod desktop app (gpui): `paramod [file.pmod]`.
mod assets;
mod chat;
mod doc;
mod editor;
mod probe;
mod settings;
mod sketch;
mod theme;
mod viewport;
mod widgets;
mod workspace;

use gpui::{App, Bounds, Focusable, WindowBounds, WindowOptions, prelude::*, px, size};
use pm_engine::Engine;
use workspace::{Quit, Workspace};

fn main() {
    if sketch::demo::requested() {
        return sketch::demo::run();
    }
    // `paramod --selftest <outdir> [model.pmod]` drives the window with synthetic input (see
    // workspace/selftest.rs). Otherwise `paramod [model.pmod]`.
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let selftest = args.iter().position(|a| a == "--selftest").map(|i| {
        args.remove(i);
        let out = if i < args.len() {
            args.remove(i)
        } else {
            "out/selftest".to_string()
        };
        let out = std::path::PathBuf::from(out);
        let model = args
            .iter()
            .find(|a| !a.starts_with('-'))
            .cloned()
            .unwrap_or_else(|| "examples/housing.pmod".to_string());
        let (helper, work) = workspace::selftest::prepare(&out, Some(&model));
        (out, helper, work)
    });
    let arg = match &selftest {
        Some((_, _, work)) => work.as_ref().map(|w| w.display().to_string()),
        None => args.into_iter().find(|a| !a.starts_with('-')),
    };
    let (engine, open_err) = match &arg {
        Some(p) => match Engine::open(std::path::Path::new(p)) {
            Ok(e) => (e, None),
            Err(e) => {
                let mut en = Engine::new();
                en.set_source(doc::NEW_MODEL);
                (en, Some(format!("could not open {p}: {e:#}")))
            }
        },
        None => {
            let mut en = Engine::new();
            en.set_source(doc::NEW_MODEL);
            (en, None)
        }
    };
    if let Some(e) = &open_err {
        eprintln!("paramod: {e}");
    }
    let mut engine = engine;
    if let Some(sheet) = settings::load_sheet() {
        engine.set_default_sheet(sheet);
    }
    let engine = engine.shared();
    theme::Theme::set_mode(settings::load_theme().unwrap_or_default());

    gpui_platform::application().with_assets(assets::Assets).run(move |cx: &mut App| {
        editor::bind_keys(cx);
        workspace::bind_keys(cx);
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
        cx.set_menus(workspace::app_menus());
        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let engine = engine.clone();
        let opening = cx.open_window(opts, move |window, cx| {
            let ws = cx.new(|cx| Workspace::new(engine, window, cx));
            window.focus(&ws.focus_handle(cx), cx);
            ws
        });
        cx.spawn(async move |cx| match opening.await {
            Ok(handle) => {
                if let Some((out, helper, _)) = selftest {
                    let ws = cx.update(|cx| handle.entity(cx).ok());
                    if let Some(ws) = ws {
                        cx.update(|cx| {
                            workspace::selftest::spawn(handle.into(), ws, out, helper, cx)
                        });
                    }
                }
            }
            Err(e) => eprintln!("paramod: could not open window: {e:#}"),
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
