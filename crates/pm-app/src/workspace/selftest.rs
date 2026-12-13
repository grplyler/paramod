//! `paramod --selftest <outdir> [model.pmod]`: drives the real window through gpui's own event
//! pipeline (`Window::dispatch_event` with synthetic mouse, scroll, pinch and key events, the same
//! path OS input takes after the platform layer), checks the resulting state, and saves
//! screenshots of the paramod window only (`screencapture -l <window id>`). Writes
//! `<outdir>/selftest.log` and exits non-zero when a check fails.
//!
//! Not covered: native open/save/export file dialogs (`prompt_for_paths` and friends open a macOS
//! panel); the same code paths past the dialog (`export_to`, `Request::Open/Save`) are called
//! directly instead.
use super::*;
use gpui::{
    AnyWindowHandle, AsyncApp, Keystroke, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PinchEvent, PlatformInput, ScrollDelta, ScrollEvent, TouchPhase, point,
};
use std::io::Write;
use std::process::Command;

const WINID_SRC: &str = include_str!("../../tools/winid.swift");

/// Compile the window-id helper (once per out dir) and copy the model to work on.
pub fn prepare(out: &std::path::Path, model: Option<&str>) -> (Option<PathBuf>, Option<PathBuf>) {
    let _ = std::fs::create_dir_all(out);
    // Never touch the user's real ~/.config/paramod/settings.toml.
    let _ = std::fs::remove_file(out.join("settings.toml"));
    crate::settings::use_file(out.join("settings.toml"));
    start_fake_api();
    let src = out.join("winid.swift");
    let bin = out.join("winid");
    let _ = std::fs::write(&src, WINID_SRC);
    let helper = if bin.exists()
        || Command::new("swiftc")
            .arg("-O")
            .arg(&src)
            .arg("-o")
            .arg(&bin)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    {
        Some(bin)
    } else {
        None
    };
    let work = model.and_then(|m| {
        let dst = out.join("work.pmod");
        std::fs::copy(m, &dst).ok().map(|_| dst)
    });
    (helper, work)
}

struct Drv {
    cx: AsyncApp,
    win: AnyWindowHandle,
    ws: Entity<Workspace>,
    out: PathBuf,
    helper: Option<PathBuf>,
    pass: usize,
    fail: usize,
    log: std::fs::File,
}

type Pt = (f32, f32);

fn p(x: f32, y: f32) -> gpui::Point<Pixels> {
    point(px(x), px(y))
}

impl Drv {
    fn say(&mut self, line: String) {
        println!("{line}");
        let _ = writeln!(self.log, "{line}");
    }

    fn check(&mut self, name: &str, ok: bool, detail: impl std::fmt::Display) {
        if ok {
            self.pass += 1;
        } else {
            self.fail += 1;
        }
        self.say(format!(
            "{} {name}: {detail}",
            if ok { "PASS" } else { "FAIL" }
        ));
    }

    fn note(&mut self, name: &str, detail: impl std::fmt::Display) {
        self.say(format!("NOTE {name}: {detail}"));
    }

    async fn sleep(&self, ms: u64) {
        self.cx
            .background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    fn dispatch(&self, ev: PlatformInput) {
        let win = self.win;
        self.cx.update(|cx| {
            let _ = win.update(cx, |_, w, cx| {
                w.dispatch_event(ev, cx);
            });
        });
    }

    fn read<R>(&self, f: impl FnOnce(&Workspace, &App) -> R) -> R {
        let ws = self.ws.clone();
        self.cx.update(|cx| f(ws.read(cx), cx))
    }

    fn act<R>(
        &self,
        f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
    ) -> Option<R> {
        let (ws, win) = (self.ws.clone(), self.win);
        self.cx.update(|cx| {
            win.update(cx, |_, w, cx| ws.update(cx, |ws, cx| f(ws, w, cx)))
                .ok()
        })
    }

    /// Poll until `f` holds (or `ms` elapse).
    async fn until(&self, ms: u64, f: impl Fn(&Workspace, &App) -> bool) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) {
            if self.read(|w, cx| f(w, cx)) {
                return true;
            }
            self.sleep(40).await;
        }
        false
    }

    async fn idle(&self) -> bool {
        self.sleep(120).await;
        self.until(20_000, |w, _| {
            !w.busy && w.inflight.is_none() && !w.pending_edit
        })
        .await
    }

    // ---- synthetic input ---------------------------------------------------------------------

    async fn mv(&self, (x, y): Pt, held: bool) {
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: p(x, y),
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }));
        self.sleep(25).await;
    }

    async fn down(&self, (x, y): Pt, button: MouseButton, mods: Modifiers) {
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: p(x, y),
            modifiers: mods,
            click_count: 1,
            first_mouse: false,
        }));
        self.sleep(25).await;
    }

    async fn up(&self, (x, y): Pt, button: MouseButton, mods: Modifiers) {
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: p(x, y),
            modifiers: mods,
            click_count: 1,
        }));
        self.sleep(25).await;
    }

    async fn click(&self, at: Pt) {
        self.mv(at, false).await;
        self.down(at, MouseButton::Left, Modifiers::default()).await;
        self.up(at, MouseButton::Left, Modifiers::default()).await;
        self.sleep(60).await;
    }

    /// A real double click: two press/release pairs, the second with `click_count` 2.
    /// Window centre of the element tagged `name` (see `probe.rs`), if it was drawn last frame.
    fn probe_pt(&self, name: &str) -> Option<Pt> {
        crate::probe::bounds(name).map(centre)
    }

    /// Click the element tagged `name`; a missing tag is a failed check (with what is tagged).
    async fn click_p(&mut self, name: &str) {
        match self.probe_pt(name) {
            Some(at) => self.click(at).await,
            None => {
                let have = crate::probe::names().join(" ");
                self.check(&format!("probe {name}"), false, format!("not drawn; tagged: {have}"));
            }
        }
    }

    async fn dclick(&self, (x, y): Pt) {
        self.mv((x, y), false).await;
        for n in 1..=2 {
            self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: p(x, y),
                modifiers: Modifiers::default(),
                click_count: n,
                first_mouse: false,
            }));
            self.sleep(25).await;
            self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: p(x, y),
                modifiers: Modifiers::default(),
                click_count: n,
            }));
            self.sleep(25).await;
        }
        self.sleep(80).await;
    }

    /// Window position of sketch point `(x, y)` on the open sketch canvas.
    fn sk(&self, x: f64, y: f64) -> Pt {
        self.read(|w, cx| {
            let (v, b, _) = w.sketch_ed.read(cx).probe();
            let s = v.to_screen([x, y]);
            (f32::from(b.origin.x) + s[0] as f32, f32::from(b.origin.y) + s[1] as f32)
        })
    }

    fn sketch_dof(&self) -> (usize, usize, bool) {
        self.read(|w, cx| {
            let doc = w.sketch_ed.read(cx).doc();
            (doc.entities.len(), doc.solved.dof, doc.solved.converged)
        })
    }

    /// Press at `from`, move through `steps` intermediate points with the button held, release at `to`.
    async fn drag(&self, from: Pt, to: Pt, steps: usize, button: MouseButton, mods: Modifiers) {
        self.mv(from, false).await;
        self.down(from, button, mods).await;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
                position: p(at.0, at.1),
                pressed_button: Some(button),
                modifiers: mods,
            }));
            self.sleep(30).await;
        }
        self.up(to, button, mods).await;
        self.sleep(80).await;
    }

    fn scroll(&self, at: Pt, delta: ScrollDelta, mods: Modifiers) {
        self.dispatch(PlatformInput::Scroll(ScrollEvent {
            position: p(at.0, at.1),
            delta,
            modifiers: mods,
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        }));
    }

    async fn key(&self, keys: &str) {
        let (win, os) = (self.win, self.cx.update(|cx| cx.platform_info().os));
        for k in keys.split_whitespace() {
            let ks =
                Keystroke::parse_with_os(k, os).unwrap_or_else(|_| panic!("bad keystroke {k}"));
            self.cx.update(|cx| {
                let _ = win.update(cx, |_, w, cx| w.dispatch_keystroke(ks, cx));
            });
            self.sleep(15).await;
        }
    }

    async fn type_text(&self, text: &str) {
        let (win, os) = (self.win, self.cx.update(|cx| cx.platform_info().os));
        for ch in text.chars() {
            let ks = if ch == '\n' {
                Keystroke::parse_with_os("enter", os).unwrap()
            } else {
                Keystroke {
                    modifiers: Modifiers::default(),
                    key: ch.to_string(),
                    key_char: Some(ch.to_string()),
                }
            };
            self.cx.update(|cx| {
                let _ = win.update(cx, |_, w, cx| w.dispatch_keystroke(ks, cx));
            });
            self.sleep(8).await;
        }
    }

    async fn shot(&mut self, name: &str) {
        self.sleep(500).await;
        let path = self.out.join(format!("{name}.png"));
        let Some(h) = self.helper.clone() else { return };
        let wid = Command::new(h)
            .arg(std::process::id().to_string())
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if wid.is_empty() {
            self.note("screenshot", format!("{name}: no window id"));
            return;
        }
        let ok = Command::new("screencapture")
            .args(["-x", "-o", &format!("-l{wid}")])
            .arg(&path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        self.note(
            "screenshot",
            format!(
                "{} {}",
                path.display(),
                if ok { "" } else { "(screencapture failed)" }
            ),
        );
    }

    // ---- state probes --------------------------------------------------------------------------

    fn param(&self, name: &str) -> Option<Value> {
        self.read(|w, _| {
            w.snap
                .params
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.value.clone())
        })
    }
    fn size(&self) -> [f64; 3] {
        self.read(|w, _| {
            let s = &w.snap.summary;
            [0, 1, 2].map(|i| (s.bounds_max[i] - s.bounds_min[i]) as f64)
        })
    }
    fn want(&self, section: &str) -> bool {
        std::env::var("PM_SELFTEST_ONLY")
            .map(|v| v.split(',').any(|x| x == section))
            .unwrap_or(true)
    }
    fn rev(&self) -> u64 {
        self.read(|w, _| w.snap.revision)
    }
    fn tris(&self) -> usize {
        self.read(|w, _| w.snap.meshes.iter().map(|m| m.mesh.indices.len() / 3).sum())
    }
    fn view(&self) -> (pm_render::Camera, Bounds<Pixels>, Option<usize>, (u32, u32)) {
        self.read(|w, cx| w.viewport.read(cx).probe())
    }
}

fn centre(b: Bounds<Pixels>) -> Pt {
    (
        f32::from(b.origin.x) + f32::from(b.size.width) / 2.,
        f32::from(b.origin.y) + f32::from(b.size.height) / 2.,
    )
}

fn num_of(v: Option<Value>) -> f64 {
    v.as_ref().map(num).unwrap_or(f64::NAN)
}

pub fn spawn(
    win: AnyWindowHandle,
    ws: Entity<Workspace>,
    out: PathBuf,
    helper: Option<PathBuf>,
    cx: &mut App,
) {
    let log = std::fs::File::create(out.join("selftest.log")).expect("selftest log");
    cx.spawn(async move |cx| {
        let mut d = Drv {
            cx: cx.clone(),
            win,
            ws,
            out,
            helper,
            pass: 0,
            fail: 0,
            log,
        };
        script(&mut d).await;
        let line = format!("selftest: {} passed, {} failed", d.pass, d.fail);
        d.say(line);
        let code = if d.fail == 0 { 0 } else { 1 };
        std::process::exit(code);
    })
    .detach();
}

const SHIFT: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: true,
    platform: false,
    function: false,
};
const ALT: Modifiers = Modifiers {
    control: false,
    alt: true,
    shift: false,
    platform: false,
    function: false,
};
const CTRL: Modifiers = Modifiers {
    control: true,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};
const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};

// Motion tab controls (see 81-motion-tab.png, window y = screenshot y - 32); T47 moves them to probes.
const MOTION_ROW_Y: f32 = 644.;
const MOTION_PLAY_X: f32 = 518.;
const MOTION_SPEED2_X: f32 = 754.;
// Sketch toolbar (window coordinates = screenshot y - 32): tool bar, constraint bar.
const CONSTRAINT_Y: f32 = 83.;
const DIALOG_FIELD_X: f32 = 720.;
const DIALOG_VALUE_Y: f32 = 427.;
const SHEET_SELECT_X: f32 = 634.;
const SHEET_SELECT_Y: f32 = 648.;
const FIX_X: f32 = 919.;

/// Screen position (canvas pixels) of the dimension label whose expression is `expr`.
fn overlay_label(doc: &pm_core::SketchDoc, view: &crate::sketch::model::View2, expr: &str) -> Option<[f64; 2]> {
    let items = crate::sketch::overlay::layout(doc, view);
    let ci = doc.constraints.iter().position(|c| c.kind.is_dimension() && c.expr.as_deref() == Some(expr))?;
    items.iter().find(|i| i.ci == ci && i.dim).map(|i| i.rect.center())
}

async fn script(d: &mut Drv) {
    if true {
        // ---- startup ----
        let ready = d
            .until(60_000, |w, cx| {
                !w.snap.parts.is_empty() && w.viewport.read(cx).probe().3 != (0, 0)
            })
            .await;
        d.check(
            "startup: model built and first frame painted",
            ready,
            format!(
                "parts={} tris={} rev={}",
                d.read(|w, _| w.snap.parts.len()),
                d.tris(),
                d.rev()
            ),
        );
        d.idle().await;
        d.shot("01-open").await;
        let mcp = d.read(|w, _| w.mcp_url.clone());
        d.check(
            "startup: MCP server started",
            mcp.is_ok(),
            format!("{mcp:?}"),
        );
    }
    // The default theme of the whole run (the screenshots and pixel clicks of the other sections
    // were taken in dark): `PM_SELFTEST_THEME=light|system` runs everything in another one.
    let run_theme = std::env::var("PM_SELFTEST_THEME")
        .ok()
        .and_then(|v| ThemeMode::parse(&v))
        .unwrap_or(ThemeMode::Dark);
    if d.want("theme") {
        // ---- theme control: System / Light / Dark, saved, and the window repaints ----
        d.click_p("theme-light").await;
        d.sleep(900).await;
        d.idle().await;
        let saved = crate::settings::load_theme();
        d.check(
            "theme: Light switches the palette and is saved to settings.toml",
            Theme::mode() == ThemeMode::Light && !Theme::is_dark() && saved == Some(ThemeMode::Light),
            format!("mode={:?} dark={} saved={saved:?}", Theme::mode(), Theme::is_dark()),
        );
        d.shot("theme-light").await;
        d.click_p("theme-dark").await;
        d.sleep(900).await;
        d.idle().await;
        let saved = crate::settings::load_theme();
        d.check(
            "theme: Dark switches back and is saved",
            Theme::mode() == ThemeMode::Dark && Theme::is_dark() && saved == Some(ThemeMode::Dark),
            format!("mode={:?} dark={} saved={saved:?}", Theme::mode(), Theme::is_dark()),
        );
        d.shot("theme-dark").await;
        d.click_p("theme-system").await;
        d.act(|_, w, cx| {
            Theme::set_os_appearance(gpui::WindowAppearance::Light);
            cx.notify();
            let _ = w;
        });
        d.sleep(300).await;
        let light = !Theme::is_dark();
        d.act(|_, _, cx| {
            Theme::set_os_appearance(gpui::WindowAppearance::Dark);
            cx.notify();
        });
        d.sleep(300).await;
        d.check(
            "theme: System follows the OS appearance live",
            light && Theme::is_dark() && crate::settings::load_theme() == Some(ThemeMode::System),
            format!("light then dark; saved={:?}", crate::settings::load_theme()),
        );
        // The tagged controls are all there.
        let missing: Vec<&str> = ["tb-new", "tb-open", "tb-save", "tb-export", "tg-left", "tg-drawer", "tg-right", "vp-edges"]
            .into_iter()
            .filter(|n| crate::probe::bounds(n).is_none())
            .collect();
        d.check("probe: toolbar and viewport controls are tagged", missing.is_empty(), format!("missing {missing:?}"));
    }
    Theme::set_mode(run_theme);
    d.act(|w, _, cx| w.set_theme_mode(run_theme, cx));
    d.sleep(600).await;
    if d.want("params") {
        // ---- param sliders: real drag across the track ----
        let b = d.read(|w, _| w.slider_bounds.get("flange").map(|c| c.get()));
        if let Some(b) = b {
            let (rev0, s0) = (d.rev(), d.size());
            let y = centre(b).1;
            let (x0, w) = (f32::from(b.origin.x), f32::from(b.size.width));
            d.drag(
                (x0 + w * 0.30, y),
                (x0 + w * 0.80, y),
                12,
                MouseButton::Left,
                NONE,
            )
            .await;
            d.idle().await;
            let (v, s1, rev1) = (num_of(d.param("flange")), d.size(), d.rev());
            // flange is [80..160]: 0.8 of the way = 144 (slider uses the declared range)
            d.check(
                "slider drag: value follows the thumb",
                (v - 144.0).abs() < 2.5,
                format!("flange={v} (expected ~144)"),
            );
            d.check(
                "slider drag: model rebuilt (bounds follow)",
                (s1[0] - v).abs() < 0.6 && (s1[0] - s0[0]).abs() > 5.0,
                format!("x size {:.1} -> {:.1}", s0[0], s1[0]),
            );
            d.check(
                "slider drag: live updates while dragging",
                rev1 >= rev0 + 2,
                format!("revision {rev0} -> {rev1}"),
            );
            d.shot("02-slider").await;
            // click on the track jumps the value
            d.click((x0 + w * 0.5, y)).await;
            d.idle().await;
            let v2 = num_of(d.param("flange"));
            d.check(
                "slider click: jumps to the clicked position",
                (v2 - 120.0).abs() < 2.5,
                format!("flange={v2} (expected ~120)"),
            );
            // text field
            let fb = d.read(|w, _| w.slider_bounds.get("height").map(|c| c.get()));
            if let Some(fb) = fb {
                let at = (f32::from(fb.right()) + 8. + 32., centre(fb).1);
                d.click(at).await;
                d.key("cmd-a").await;
                d.type_text("52").await;
                d.key("enter").await;
                d.idle().await;
                let h = num_of(d.param("height"));
                d.check(
                    "param text field: type 52 + Enter",
                    (h - 52.0).abs() < 0.01 && (d.size()[2] - 52.0).abs() < 0.6,
                    format!("height={h} z size={:.1}", d.size()[2]),
                );
                // invalid input is rejected with a log line, not applied
                d.click(at).await;
                d.key("cmd-a").await;
                d.type_text("abc").await;
                d.key("enter").await;
                d.sleep(300).await;
                let warned = d.read(|w, _| {
                    w.log
                        .iter()
                        .any(|l| l.level == LogLevel::Warn && l.text.contains("not a number"))
                });
                d.check(
                    "param text field: junk input rejected with a warning",
                    warned && (num_of(d.param("height")) - 52.0).abs() < 0.01,
                    "console warns, value unchanged",
                );
            }
        } else {
            d.check(
                "slider: found flange slider",
                false,
                "no slider bounds recorded",
            );
        }
    }
    if d.want("chat") {
        // ---- chat panel (real agent loop against the fake Messages API) ----
        let bolts0 = num_of(d.param("bolts"));
        d.click((1200., 822.)).await;
        d.type_text("set the bolt count to 6").await;
        d.sleep(200).await;
        d.shot("18-chat-typed").await;
        d.key("enter").await;
        let done = d
            .until(30_000, |w, cx| {
                let c = w.chat.read(cx);
                !c.is_running() && c.probe().iter().any(|i| i.starts_with("A:"))
            })
            .await;
        let items = d.read(|w, cx| w.chat.read(cx).probe());
        d.check(
            "chat: message sent, tool chip and streamed reply shown",
            done && items.iter().any(|i| i == "T:set_params:ok")
                && items.iter().any(|i| i == "A:Set the bolt count to 6."),
            format!("{items:?}"),
        );
        d.idle().await;
        let bolts1 = num_of(d.param("bolts"));
        d.check(
            "chat: the agent's tool call changed the model and the UI followed",
            bolts1 == 6.0 && bolts0 != 6.0,
            format!("bolts {bolts0} -> {bolts1}"),
        );
        d.sleep(500).await;
        d.shot("19-chat-reply").await;
    }
    if d.want("code") {
        // ---- code editor ----
        let parts0 = d.read(|w, _| w.snap.parts.len());
        d.click((900., 800.)).await;
        d.key("cmd-down").await;
        d.type_text("\npart \"plug\" = cyl(d = 20, h = 60)\n").await;
        let seen = d
            .until(15_000, |w, _| w.snap.parts.len() > parts0 && !w.busy)
            .await;
        d.check(
            "code edit: typing adds a part after the debounce",
            seen,
            format!("parts {} -> {}", parts0, d.read(|w, _| w.snap.parts.len())),
        );
        d.check(
            "code edit: source reached the engine",
            d.read(|w, _| w.snap.source.contains("plug")),
            "snapshot source contains the typed line",
        );
        d.shot("03-code-edit").await;
        d.type_text("let broken = (").await;
        let errs = d
            .until(15_000, |w, _| {
                w.snap
                    .diagnostics
                    .iter()
                    .any(|x| x.severity == Severity::Error)
            })
            .await;
        d.check(
            "code edit: syntax error produces a diagnostic",
            errs,
            format!("{} diagnostics", d.read(|w, _| w.snap.diagnostics.len())),
        );
        d.check(
            "code edit: last good geometry kept on error",
            d.tris() > 0 && d.read(|w, _| !w.snap.parts.is_empty()),
            format!("tris={}", d.tris()),
        );
        d.click_p("drawer-tab-1").await;
        d.shot("04-problems").await;
        // diagnostic row -> jump to line
        d.click((700., 641.)).await;
        let jumped = d.read(|w, cx| (w.drawer_tab, w.editor.read(cx).cursor_line()));
        let want = d.read(|w, _| w.snap.diagnostics.first().map(|x| x.line as usize));
        d.check(
            "problems: clicking a diagnostic jumps to its line in the Code tab",
            jumped.0 == 0 && Some(jumped.1) == want,
            format!(
                "tab={} cursor line={} diagnostic line={:?}",
                jumped.0, jumped.1, want
            ),
        );
        // remove the broken text: DocEnd, 14 backspaces
        d.key("cmd-down").await;
        for _ in 0..14 {
            d.key("backspace").await;
        }
        let fixed = d
            .until(15_000, |w, _| {
                !w.busy
                    && !w.pending_edit
                    && !w
                        .snap
                        .diagnostics
                        .iter()
                        .any(|x| x.severity == Severity::Error)
            })
            .await;
        d.check(
            "code edit: fixing the text clears the error",
            fixed,
            "no error diagnostics",
        );
        d.idle().await;
    }
    if d.want("viewport") {
        // ---- viewport ----
        d.click_p("vp-view-Front").await; // Front
        d.idle().await;
        d.click_p("vp-fit").await; // Fit
        d.sleep(500).await;
        let (cam, area, _, _) = d.view();
        let c = centre(area);
        d.check(
            "viewport: Front preset",
            cam.pitch.abs() < 0.05 && cam.yaw.abs() < 0.05,
            format!("yaw={:.2} pitch={:.2}", cam.yaw, cam.pitch),
        );
        d.click_p("vp-view-Iso").await; // Iso
        d.sleep(300).await;
        let (cam0, ..) = d.view();
        d.drag(c, (c.0 + 120., c.1 - 50.), 10, MouseButton::Left, NONE)
            .await;
        let (cam1, ..) = d.view();
        d.check(
            "viewport: left-drag orbits",
            (cam1.yaw - cam0.yaw).abs() > 0.3,
            format!(
                "yaw {:.2} -> {:.2}, pitch {:.2} -> {:.2}",
                cam0.yaw, cam1.yaw, cam0.pitch, cam1.pitch
            ),
        );
        d.shot("05-orbit").await;
        d.drag(c, (c.0 + 90., c.1 + 40.), 10, MouseButton::Left, SHIFT)
            .await;
        let (cam2, ..) = d.view();
        d.check(
            "viewport: shift-drag pans",
            (cam2.target - cam1.target).length() > 0.5 * 1e-3,
            format!("target {:?} -> {:?}", cam1.target, cam2.target),
        );
        d.drag(c, (c.0 - 60., c.1 + 30.), 8, MouseButton::Right, NONE)
            .await;
        let (cam2b, ..) = d.view();
        d.check(
            "viewport: right-drag pans",
            (cam2b.target - cam2.target).length() > 1e-3,
            format!("target moved {:.3}", (cam2b.target - cam2.target).length()),
        );
        d.scroll(c, ScrollDelta::Lines(point(0., 3.)), NONE);
        d.sleep(150).await;
        let (cam3, ..) = d.view();
        d.check(
            "viewport: mouse wheel zooms in",
            cam3.distance < cam2b.distance * 0.9,
            format!("distance {:.1} -> {:.1}", cam2b.distance, cam3.distance),
        );
        d.scroll(c, ScrollDelta::Pixels(point(px(0.), px(60.))), CTRL);
        d.sleep(150).await;
        let (cam3b, ..) = d.view();
        d.check(
            "viewport: trackpad ctrl-scroll zooms",
            cam3b.distance < cam3.distance * 0.9,
            format!("distance {:.1} -> {:.1}", cam3.distance, cam3b.distance),
        );
        d.scroll(c, ScrollDelta::Pixels(point(px(40.), px(20.))), NONE);
        d.sleep(150).await;
        let (cam4, ..) = d.view();
        d.check(
            "viewport: trackpad scroll orbits",
            (cam4.yaw - cam3b.yaw).abs() > 1e-3,
            format!("yaw {:.2} -> {:.2}", cam3b.yaw, cam4.yaw),
        );
        d.dispatch(PlatformInput::Pinch(PinchEvent {
            position: p(c.0, c.1),
            delta: 0.4,
            modifiers: NONE,
            phase: TouchPhase::Moved,
        }));
        d.sleep(150).await;
        let (cam5, ..) = d.view();
        d.check(
            "viewport: pinch zooms",
            (cam5.distance - cam4.distance).abs() > 1e-3,
            format!("distance {:.1} -> {:.1}", cam4.distance, cam5.distance),
        );
        d.click_p("vp-fit").await; // Fit
        d.click_p("vp-view-Top").await; // Top
        d.sleep(500).await;
        let (cam6, ..) = d.view();
        d.check(
            "viewport: Top preset after Fit",
            cam6.pitch > 1.4,
            format!("pitch={:.2}", cam6.pitch),
        );
        d.shot("06-top").await;
        d.click_p("vp-view-Iso").await; // Iso
        d.click_p("vp-fit").await; // Fit
        d.sleep(800).await;

        // picking: click on the model, then on empty space
        let (_, area, _, _) = d.view();
        let c = centre(area);
        d.click(c).await;
        let picked = d
            .until(5_000, |w, cx| w.viewport.read(cx).selected().is_some())
            .await;
        d.check(
            "picking: click on the model selects a part",
            picked,
            format!(
                "selected={:?} workspace={:?}",
                d.read(|w, cx| w.viewport.read(cx).selected()),
                d.read(|w, _| w.selected_part)
            ),
        );
        d.shot("07-picked").await;
        d.click((
            f32::from(area.origin.x) + 40.,
            f32::from(area.origin.y) + f32::from(area.size.height) * 0.45,
        ))
        .await;
        let cleared = d
            .until(5_000, |w, cx| w.viewport.read(cx).selected().is_none())
            .await;
        d.check(
            "picking: click on empty space clears the selection",
            cleared,
            "",
        );
        d.mv(c, false).await;
        let hov = d
            .until(5_000, |w, cx| w.viewport.read(cx).probe().2.is_some())
            .await;
        d.check(
            "picking: hover highlights a part",
            hov,
            format!("hovered={:?}", d.view().2),
        );
        // parts tree
        d.click_p("part-0").await;
        let sel = d.read(|w, cx| (w.selected_part, w.viewport.read(cx).selected()));
        d.check(
            "parts tree: click selects the part in the viewport",
            sel == (Some(0), Some(0)),
            format!("{sel:?}"),
        );
        d.click_p("part-0").await;
        d.check(
            "parts tree: second click deselects",
            d.read(|w, _| w.selected_part.is_none()),
            "",
        );
        // display toggles
        d.click_p("vp-edges").await;
        let e1 = d.read(|w, cx| w.viewport.read(cx).display().edges);
        d.click_p("vp-edges").await;
        let e2 = d.read(|w, cx| w.viewport.read(cx).display().edges);
        d.check(
            "display toggle: Edges off then on",
            !e1 && e2,
            format!("{e1} then {e2}"),
        );
        d.click_p("vp-ortho").await;
        d.sleep(600).await;
        let ortho = d.read(|w, cx| w.viewport.read(cx).display().ortho);
        let cam_o = d.view().0.ortho;
        d.shot("08b-ortho").await;
        d.click_p("vp-ortho").await;
        d.check(
            "display toggle: Ortho switches the camera projection",
            ortho && cam_o && !d.view().0.ortho,
            format!("ortho={ortho} camera.ortho={cam_o}"),
        );
    }
    if d.want("panels") {
        // ---- panels ----
        let (l0, r0, h0) = d.read(|w, _| (w.left_w, w.right_w, w.drawer_h));
        d.drag(
            (l0 + 1., 300.),
            (l0 + 81., 300.),
            6,
            MouseButton::Left,
            NONE,
        )
        .await;
        let l1 = d.read(|w, _| w.left_w);
        d.check(
            "panels: left splitter drag widens the side panel",
            (l1 - (l0 + 80.)).abs() < 3.,
            format!("{l0} -> {l1}"),
        );
        d.drag(
            (1440. - r0 - 1., 300.),
            (1440. - r0 - 101., 300.),
            6,
            MouseButton::Left,
            NONE,
        )
        .await;
        let r1 = d.read(|w, _| w.right_w);
        d.check(
            "panels: right splitter drag widens the chat panel",
            (r1 - (r0 + 100.)).abs() < 3.,
            format!("{r0} -> {r1}"),
        );
        let dy = 900. - 24. - h0 - 1.;
        d.drag((700., dy), (700., dy - 120.), 6, MouseButton::Left, NONE)
            .await;
        let h1 = d.read(|w, _| w.drawer_h);
        d.check(
            "panels: drawer splitter drag grows the drawer",
            (h1 - (h0 + 120.)).abs() < 3.,
            format!("{h0} -> {h1}"),
        );
        d.shot("09-resized").await;
        d.drag((l1 + 1., 300.), (l0 + 1., 300.), 6, MouseButton::Left, NONE)
            .await;
        d.drag(
            (1440. - r1 - 1., 300.),
            (1440. - r0 - 1., 300.),
            6,
            MouseButton::Left,
            NONE,
        )
        .await;
        let dy2 = 900. - 24. - h1 - 1.;
        d.drag((700., dy2), (700., dy2 + 120.), 6, MouseButton::Left, NONE)
            .await;
        d.click_p("tg-left").await;
        let t1 = d.read(|w, _| w.left_open);
        d.click_p("tg-left").await;
        d.click_p("tg-right").await;
        let t2 = d.read(|w, _| w.right_open);
        d.click_p("tg-right").await;
        d.key("cmd-j").await;
        let t3 = d.read(|w, _| w.drawer_open);
        d.key("cmd-j").await;
        d.check(
            "panels: toolbar toggles and cmd-j hide and restore",
            !t1 && !t2 && !t3 && d.read(|w, _| w.left_open && w.right_open && w.drawer_open),
            format!("left={t1} right={t2} drawer={t3} after restore ok"),
        );
    }
    if std::env::var("PM_SELFTEST_ONLY").as_deref() == Ok("drafting") {
        d.click_p("tb-drawing").await;
        let ready = d.until(20_000, |w, _| w.drawing_ready()).await;
        d.check("drawing workspace opened", ready, "");
        if !ready { return; }
        d.sleep(300).await;
        let (center, edge, place, ratio) = d.read(|w, _| w.drawing_targets());
        d.click_p("dw-line").await;
        d.click(edge).await;
        d.click(place).await;
        let placed = d.until(5_000, |w, _| w.drawing_ready() && !w.sheets.items[0].drawing.views[0].dimensions.is_empty()).await;
        d.check("placed a line dimension", placed, "");
        d.click_p("dw-move").await;
        d.drag(center, (center.0+20.,center.1-15.), 5, MouseButton::Left, NONE).await;
        let moved = d.until(5_000, |w, _| w.drawing_ready() && w.drawing_targets().0 != center).await;
        d.check("dragged view", moved, "");
        d.click_p("dw-smaller").await;
        let scaled = d.until(5_000, |w, _| w.drawing_ready() && w.drawing_targets().3 < ratio).await;
        d.check("scaled view", scaled, "");
        d.shot("drawing-workspace").await;
        d.click_p("dw-undo").await;
        let undone = d.until(5_000, |w, _| w.drawing_ready() && w.drawing_targets().3 == ratio).await;
        d.check("undo scale", undone, "");
        return;
    }
    if d.want("drawings") {
        // ---- drawings tab ----
        d.click_p("drawer-tab-2").await;
        let drawn = d
            .until(30_000, |w, _| {
                !w.sheets.items.is_empty() && w.sheets.rev == Some(w.snap.revision)
            })
            .await;
        d.check(
            "drawings tab: sheets rendered for the current revision",
            drawn,
            format!("{} sheet(s)", d.read(|w, _| w.sheets.items.len())),
        );
        d.shot("10-drawings").await;
        d.scroll((700., 760.), ScrollDelta::Lines(point(0., -6.)), NONE);
        d.sleep(300).await;
        d.shot("10b-drawings-scrolled").await;
        d.scroll((700., 760.), ScrollDelta::Lines(point(0., 12.)), NONE);
        d.sleep(200).await;
        d.click((774., 648.)).await; // Fit height
        d.sleep(300).await;
        let fit = d.read(|w, _| w.sheet_fit_height);
        d.check("drawings tab: Fit height toggles", fit, "");
        d.shot("10c-drawings-fit-height").await;
        d.click((774., 648.)).await;
        let rev_before = d.read(|w, _| w.sheets.rev);
        d.act(|w, _, cx| w.set_param("height", Value::Num(44.0), cx));
        d.idle().await;
        let synced = d
            .until(30_000, |w, _| {
                w.sheets.rev == Some(w.snap.revision) && w.sheets.rev != rev_before
            })
            .await;
        d.check(
            "drawings tab: re-renders after a param change",
            synced,
            format!(
                "sheet rev {:?} -> {:?}",
                rev_before,
                d.read(|w, _| w.sheets.rev)
            ),
        );
        d.shot("11-drawings-updated").await;
        // Sheet size selector: Letter by default, pick A3, the engine and settings.toml follow.
        // (housing has its own `sheet A3` line, which always wins; use a drawing without one.)
        d.act(|w, _, _| w.open_path(PathBuf::from("examples/sketch_plate.pmod")));
        d.idle().await;
        d.click_p("drawer-tab-2").await;
        d.until(30_000, |w, _| !w.sheets.items.is_empty() && w.sheets.rev == Some(w.snap.revision)).await;
        d.sleep(300).await;
        let first = d.read(|w, _| w.sheets.items.first().map(|s| s.aspect));
        d.check(
            "sheet size: default is Letter",
            d.read(|w, _| w.sheet_size == pm_core::SheetSize::Letter)
                && d.read(|w, _| doc::lock(&w.engine).default_sheet()) == pm_core::SheetSize::Letter,
            format!("aspect {first:?}"),
        );
        d.click((SHEET_SELECT_X, SHEET_SELECT_Y)).await;
        let open = d.read(|w, _| w.open_select.as_deref() == Some("sheet"));
        d.check("sheet size: the selector opens", open, "");
        d.shot("12-sheet-select-open").await;
        // The list opens upward here (the select is at the bottom of the window): A3 is the
        // second row, see 12-sheet-select-open.png.
        let rev_before = d.read(|w, _| w.sheets.rev);
        d.click((614., 597.)).await;
        d.idle().await;
        let picked = d.read(|w, _| doc::lock(&w.engine).default_sheet());
        d.check("sheet size: picking A3 sets Engine::default_sheet", picked == pm_core::SheetSize::A3, format!("{picked:?}"));
        let synced = d.until(30_000, |w, _| w.sheets.rev == Some(w.snap.revision) && w.sheets.rev != rev_before && !w.sheets.items.is_empty()).await;
        let second = d.read(|w, _| w.sheets.items.first().map(|s| s.aspect));
        let st = d.read(|w, _| format!("sheets.rev {:?} snap.rev {} before {:?} loading {} busy {} err {:?} tab {}", w.sheets.rev, w.snap.revision, rev_before, w.sheets.loading, w.busy, w.sheets.error, w.drawer_tab));
        d.check("sheet size: the sheets are redrawn", synced, format!("aspect {first:?} -> {second:?} ({st})"));
        d.shot("13-sheet-a3").await;
        let saved = crate::settings::path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        d.check("sheet size: remembered in settings.toml", saved.contains("sheet_size = \"A3\""), saved.replace('\n', " | "));
        // a new document keeps the choice (the engine is replaced on New/Open)
        d.act(|w, _, _| w.doc.send(Request::New));
        d.idle().await;
        let kept = d.read(|w, _| doc::lock(&w.engine).default_sheet());
        d.check("sheet size: kept across New", kept == pm_core::SheetSize::A3, format!("{kept:?}"));
        // back to the working model and the default sheet for the sections that follow
        d.act(|w, _, cx| w.set_sheet_size(pm_core::SheetSize::Letter, cx));
        let work = d.out.join("work.pmod");
        d.act(move |w, _, _| w.open_path(work));
        d.idle().await;
    }
    if d.want("menus") {
        // ---- console, export menu, examples menu ----
        d.click_p("drawer-tab-3").await;
        d.shot("12-console").await;
        d.click_p("tb-export").await;
        let eo = d.read(|w, _| w.export_open);
        d.shot("13-export-menu").await;
        d.click((700., 400.)).await;
        d.check(
            "export menu: opens and closes on outside click",
            eo && !d.read(|w, _| w.export_open),
            format!("opened={eo}"),
        );
        d.click_p("tb-examples").await;
        let xo = d.read(|w, _| w.examples_open);
        d.shot("14-examples-menu").await;
        d.check("examples menu: opens", xo, "");
        let first = format!("example-{}", pm_engine::examples()[0].0);
        d.click_p(&first).await;
        d.idle().await;
        let loaded = d.read(|w, _| {
            (
                w.snap.path.is_none(),
                w.snap.source.clone(),
                w.snap.parts.len(),
            )
        });
        d.check(
            "examples menu: choosing an example loads it",
            loaded.0
                && !loaded.1.contains("plug")
                && loaded.2 > 0
                && !d.read(|w, _| w.examples_open),
            format!("{} parts, {} bytes of source", loaded.2, loaded.1.len()),
        );
        d.sleep(600).await;
        d.shot("15-example-loaded").await;
        d.click_p("drawer-tab-2").await;
        let drawn = d
            .until(30_000, |w, _| {
                !w.sheets.items.is_empty() && w.sheets.rev == Some(w.snap.revision)
            })
            .await;
        d.check(
            "drawings tab: shows the loaded example's sheets",
            drawn,
            format!("{} sheet(s)", d.read(|w, _| w.sheets.items.len())),
        );
        d.sleep(400).await;
        d.shot("15b-example-drawings").await;
        d.scroll((700., 760.), ScrollDelta::Lines(point(0., -6.)), NONE);
        d.sleep(300).await;
        d.shot("15c-example-drawings-scrolled").await;
        d.click_p("drawer-tab-0").await;
    }
    if d.want("exports") {
        // ---- exports (dialog bypassed) ----
        let dir = d.out.join("exports");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        for (fmt, ext, magic) in [
            (ExportFormat::Step, "step", "ISO-10303"),
            (ExportFormat::Stl, "stl", "paramod STL"),
            (ExportFormat::Pdf, "pdf", "%PDF"),
            (ExportFormat::Svg, "svg", "<svg"),
            (ExportFormat::Png, "png", "PNG"),
        ] {
            let mut path = dir.join(format!("model.{ext}"));
            let p2 = path.clone();
            d.act(move |w, _, cx| w.export_to(fmt, p2, cx));
            // A multi-sheet SVG export writes `model-1.svg`, `model-2.svg`, ...
            let stem = format!("model.{ext}");
            let numbered = format!("model-1.{ext}");
            let ok = d
                .until(60_000, |w, _| {
                    w.log.iter().any(|l| {
                        l.text.starts_with("Exported")
                            && (l.text.contains(&stem) || l.text.contains(&numbered))
                    })
                })
                .await;
            if !path.exists() && dir.join(&numbered).exists() {
                path = dir.join(&numbered);
            }
            let bytes = std::fs::read(&path).unwrap_or_default();
            let head = String::from_utf8_lossy(&bytes[..bytes.len().min(400)]).to_string();
            d.check(
                &format!("export {ext}: file written with the right header"),
                ok && bytes.len() > 100 && head.contains(magic),
                format!("{} bytes, logged={ok}", bytes.len()),
            );
        }
    }
    if d.want("saveopen") {
        // ---- save / open round trip ----
        let saved = d.out.join("saved.pmod");
        let s2 = saved.clone();
        d.act(move |w, _, _| w.doc.send(Request::Save(Some(s2))));
        let ok = d.until(15_000, |w, _| w.snap.path.is_some()).await;
        let on_disk = std::fs::read_to_string(&saved).unwrap_or_default();
        let in_app = d.read(|w, _| w.snap.source.clone());
        d.check(
            "save as: file contains the document source and the app follows the new path",
            ok && on_disk == in_app && !d.read(|w, _| w.is_dirty()),
            format!(
                "{} bytes, dirty={}",
                on_disk.len(),
                d.read(|w, _| w.is_dirty())
            ),
        );
        d.click((900., 400.)).await; // focus nothing special
        d.click_p("drawer-tab-0").await;
        d.click((900., 800.)).await;
        d.key("cmd-down").await;
        d.type_text("\n// edited by selftest\n").await;
        d.sleep(700).await;
        d.check(
            "dirty marker after an edit",
            d.read(|w, _| w.is_dirty()),
            "",
        );
        d.key("cmd-s").await;
        let wrote = d.until(15_000, |w, _| !w.is_dirty()).await;
        let on_disk = std::fs::read_to_string(&saved).unwrap_or_default();
        d.check(
            "cmd-s: saves in place",
            wrote && on_disk.contains("edited by selftest"),
            format!("{} bytes", on_disk.len()),
        );
        d.shot("16-saved").await;
        d.act(|w, _, _| w.doc.send(Request::New));
        d.idle().await;
        let s3 = saved.clone();
        d.act(move |w, _, _| w.open_path(s3));
        let reopened = d
            .until(15_000, |w, _| {
                w.snap.path.is_some() && w.snap.source.contains("edited by selftest")
            })
            .await;
        d.check(
            "open: the saved file loads back",
            reopened,
            format!("parts={}", d.read(|w, _| w.snap.parts.len())),
        );
        d.idle().await;
    }
    if d.want("mcp") {
        // ---- agent / MCP edit shows up in the UI ----
        if let Ok(url) = d.read(|w, _| w.mcp_url.clone()) {
            let rev0 = d.rev();
            let call = |body: &str, sid: Option<&str>| -> (String, String) {
                let mut c = Command::new("curl");
                c.args([
                    "-s",
                    "-i",
                    "-m",
                    "20",
                    "-X",
                    "POST",
                    &url,
                    "-H",
                    "content-type: application/json",
                    "-H",
                    "accept: application/json, text/event-stream",
                ]);
                if let Some(s) = sid {
                    c.args(["-H", &format!("mcp-session-id: {s}")]);
                }
                let o = c.args(["-d", body]).output().ok();
                let t = o
                    .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                    .unwrap_or_default();
                let sid = t
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("mcp-session-id:")
                            .map(|v| v.trim().to_string())
                    })
                    .unwrap_or_default();
                (t, sid)
            };
            let (init, sid) = call(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"selftest","version":"0"}}}"#,
                None,
            );
            let _ = call(
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                Some(&sid),
            );
            let (tools, _) = call(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
                Some(&sid),
            );
            let n_tools = tools.matches("\"name\"").count();
            d.check(
                "MCP: initialize + tools/list answer",
                init.contains("serverInfo")
                    && tools.contains("set_params")
                    && tools.contains("get_source"),
                format!("{n_tools} tool names in the reply"),
            );
            let name = d.read(|w, _| {
                w.snap
                    .params
                    .iter()
                    .find(|p| matches!(p.kind, ParamKind::Number { .. }))
                    .map(|p| p.name.clone())
            });
            if let Some(name) = name {
                let before = num_of(d.param(&name));
                let nv = before + 3.0;
                let body = format!(
                    r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"set_params","arguments":{{"values":{{"{name}":{nv}}}}}}}}}"#
                );
                let (res, _) = call(&body, Some(&sid));
                let seen = d
                    .until(15_000, |w, _| {
                        w.snap.revision > rev0
                            && w.snap
                                .params
                                .iter()
                                .any(|p| p.name == name && (num(&p.value) - nv).abs() < 1e-6)
                    })
                    .await;
                d.check(
                    "MCP: set_params call changes the document and the UI follows",
                    seen,
                    format!(
                        "{name} {before} -> {}; reply {} bytes",
                        num_of(d.param(&name)),
                        res.len()
                    ),
                );
                d.idle().await;
            }
        }
        d.shot("17-after-mcp").await;
    }

    if d.want("controls") {
        // ---- toggle and choice params (housing has neither) ----
        let src = "unit mm\nparam size = 30 [10..60] \"Size\"\nparam holey = true \"Drill a hole\"\nparam style = \"round\" in [\"round\", \"square\"] \"Shape\"\nlet body = if style == \"round\" then cyl(d = size, h = size) else box(size, size, size)\npart \"blk\" = if holey then body - cyl(d = 8, h = 100, center = true) else body\n".to_string();
        d.act(move |w, _, cx| w.open_example(src, cx));
        d.idle().await;
        d.sleep(500).await;
        d.shot("20-controls").await;
        let t0 = d.read(|w, _| {
            w.snap
                .params
                .iter()
                .find(|p| p.name == "holey")
                .map(|p| p.value.clone())
        });
        let tris0 = d.tris();
        d.click_p("toggle-holey").await;
        d.idle().await;
        let t1 = d.read(|w, _| {
            w.snap
                .params
                .iter()
                .find(|p| p.name == "holey")
                .map(|p| p.value.clone())
        });
        d.check(
            "toggle param: click flips the bool and rebuilds",
            t0 != t1 && d.tris() != tris0,
            format!("{t0:?} -> {t1:?}, tris {tris0} -> {}", d.tris()),
        );
        d.shot("21-toggle").await;
        d.click_p("param-style-select").await;
        let open = d.read(|w, _| w.open_select.clone());
        d.shot("22-select-open").await;
        d.click_p("param-style-opt-1").await;
        d.idle().await;
        let st = d.read(|w, _| {
            w.snap
                .params
                .iter()
                .find(|p| p.name == "style")
                .map(|p| p.value.clone())
        });
        d.check(
            "choice param: dropdown opens and picking an option applies it",
            open.is_some() && matches!(&st, Some(Value::Str(s)) if s == "square"),
            format!("open={open:?} style={st:?}"),
        );
        d.shot("23-select-picked").await;
    }

    if d.want("tools") {
        // ---- workspace tools (T26): params manager, parts tree, Create dialogs, sketch mode ----
        use super::tools::DialogKind;
        let src = "unit mm\nparam w = 40 [10..100] \"Width\"\nparam t = 6 [2..20] \"Thick\"\npart \"base\" = box(w, w, t)\npart \"post\" = cyl(d = 10, h = 30) |> move(0, 0, t)\nlet sk = sketch on xy {\n  point a = [0, 0]; point b = [20, 0]; point c = [20, 20]; point d = [0, 20]\n  line ab = a b; line bc = b c; line cd = c d; line da = d a\n}\n".to_string();
        d.act(move |w, _, cx| w.open_example(src, cx));
        d.idle().await;
        d.sleep(400).await;
        // Parameters: add through the dialog.
        d.act(|w, win, cx| {
            w.open_dialog(DialogKind::AddParam, win, cx);
            let ins = w.tools.dialog.as_ref().map(|d| d.inputs.clone()).unwrap_or_default();
            for (e, t) in ins.iter().zip(["gap", "3", "0", "10", "1", "Gap"]) {
                e.update(cx, |e, cx| e.set_text(t, cx));
            }
        });
        d.shot("30-add-param-dialog").await;
        d.act(|w, _, cx| w.submit_dialog(cx));
        d.idle().await;
        let added = d.until(5_000, |w, _| w.snap.params.iter().any(|p| p.name == "gap")).await;
        d.check("params: Add parameter dialog adds `gap` to the source", added, "");
        // Adding the same name again must be refused and shown in the dialog.
        d.act(|w, win, cx| {
            w.open_dialog(DialogKind::AddParam, win, cx);
            let ins = w.tools.dialog.as_ref().map(|d| d.inputs.clone()).unwrap_or_default();
            for (e, t) in ins.iter().zip(["gap", "3"]) {
                e.update(cx, |e, cx| e.set_text(t, cx));
            }
            w.submit_dialog(cx);
        });
        d.idle().await;
        let err = d.until(5_000, |w, _| w.tools.dialog.as_ref().is_some_and(|d| d.error.is_some())).await;
        let msg = d.read(|w, _| w.tools.dialog.as_ref().and_then(|d| d.error.clone()));
        d.check("params: adding a duplicate shows the engine refusal inline", err, format!("{msg:?}"));
        d.shot("31-add-param-refused").await;
        d.act(|w, _, cx| w.close_dialog(cx));
        // Rename and delete.
        d.act(|w, _, _| w.doc.send(Request::RenameParam("gap".into(), "clearance".into())));
        d.idle().await;
        let renamed = d.until(5_000, |w, _| w.snap.params.iter().any(|p| p.name == "clearance")).await;
        d.check("params: rename gap -> clearance", renamed, "");
        d.act(|w, _, _| w.doc.send(Request::RemoveParam("w".into())));
        d.idle().await;
        let refused = d.until(5_000, |w, _| w.tools.op_errors.contains_key("w")).await;
        let still = d.read(|w, _| w.snap.params.iter().any(|p| p.name == "w"));
        d.check(
            "params: deleting a used param is refused with a message, param stays",
            refused && still,
            format!("{:?}", d.read(|w, _| w.tools.op_errors.get("w").cloned())),
        );
        d.shot("32-param-refusal").await;
        d.act(|w, _, _| w.doc.send(Request::RemoveParam("clearance".into())));
        d.idle().await;
        let gone = d.read(|w, _| !w.snap.params.iter().any(|p| p.name == "clearance"));
        d.check("params: deleting an unused param removes it", gone, "");
        // Parts tree: hide, isolate, select.
        let tris = d.tris();
        d.act(|w, _, cx| {
            let keys = vec!["i:/post".to_string()];
            w.toggle_hidden(&keys, cx);
        });
        d.idle().await;
        let hidden = d.read(|w, _| w.hidden_parts());
        d.check("tree: hiding a row drops its part from the viewport meshes", hidden.len() == 1, format!("{hidden:?} (of {tris} tris)"));
        d.shot("33-tree-hidden").await;
        d.act(|w, _, cx| w.toggle_hidden(&["i:/post".to_string()], cx));
        d.act(|w, _, cx| {
            let k = "i:/base".to_string();
            w.isolate(&k, &[k.clone()], cx);
        });
        let one = d.read(|w, cx| w.viewport.read(cx).probe().3 != (0, 0));
        d.check("tree: isolate keeps only the chosen part", one, "");
        d.shot("34-tree-isolated").await;
        d.act(|w, _, cx| {
            let k = "i:/base".to_string();
            w.isolate(&k, &[k.clone()], cx);
            w.select_part(Some(1), cx);
        });
        let sel = d.read(|w, cx| w.viewport.read(cx).selected());
        d.check("tree: selecting a row highlights the part in the viewport", sel == Some(1), format!("{sel:?}"));
        // New sketch -> sketch mode -> Finish.
        d.act(|w, win, cx| {
            w.open_dialog(DialogKind::NewSketch, win, cx);
            if let Some(d) = w.tools.dialog.as_mut() {
                d.plane = 1;
            }
            let ins = w.tools.dialog.as_ref().map(|d| d.inputs.clone()).unwrap_or_default();
            ins[0].update(cx, |e, cx| e.set_text("t * 2", cx));
        });
        d.shot("35-new-sketch-dialog").await;
        d.act(|w, _, cx| w.submit_dialog(cx));
        d.idle().await;
        let in_mode = d.until(8_000, |w, _| w.tools.sketch.is_some()).await;
        d.note("source after New sketch", d.read(|w, _| w.snap.source.clone()).replace('\n', " | "));
        d.check("sketch: New sketch appends code and enters sketch mode", in_mode, "needs pm-lang sketches (T21)");
        d.sleep(300).await;
        d.shot("36-sketch-mode").await;
        d.act(|w, _, cx| w.exit_sketch(cx));
        let out = d.read(|w, _| w.tools.sketch.is_none());
        d.check("sketch: Finish returns to the 3D view", out, "");
        // The empty sketch is an error for the evaluator; drop it so later builds can change meshes.
        d.act(|w, _, _| {
            let src = w.snap.source.replace("let sketch1 = sketch on xz offset t * 2 { }\n", "");
            w.doc.send(Request::SetSource(src));
        });
        d.idle().await;
        // Extrude dialog as a new part, with a parameter for the distance.
        let parts0 = d.read(|w, _| w.snap.parts.len());
        d.act(|w, win, cx| {
            w.open_dialog(DialogKind::Extrude, win, cx);
            if let Some(d) = w.tools.dialog.as_mut() {
                d.make_param = true;
            }
            let ins = w.tools.dialog.as_ref().map(|d| d.inputs.clone()).unwrap_or_default();
            ins[0].update(cx, |e, cx| e.set_text("12", cx));
        });
        d.shot("37-extrude-dialog").await;
        d.act(|w, _, cx| w.submit_dialog(cx));
        d.idle().await;
        d.note("source after Extrude", d.read(|w, _| w.snap.source.clone()).replace('\n', " | "));
        let parts1 = d.read(|w, _| w.snap.parts.len());
        let has_param = d.read(|w, _| w.snap.params.iter().any(|p| p.name == "extrude1_dist"));
        d.check("create: Extrude as a new part adds a part and a param", parts1 == parts0 + 1 && has_param, format!("{parts0} -> {parts1}, param {has_param}"));
        d.shot("38-after-extrude").await;
        // Join a second extrude to `base`.
        let tris0 = d.tris();
        d.act(|w, win, cx| {
            w.open_dialog(DialogKind::Extrude, win, cx);
            if let Some(d) = w.tools.dialog.as_mut() {
                d.mode = 1;
                d.target = Some("base".into());
            }
            let ins = w.tools.dialog.as_ref().map(|d| d.inputs.clone()).unwrap_or_default();
            ins[0].update(cx, |e, cx| e.set_text("t * 3", cx));
            w.submit_dialog(cx);
        });
        d.idle().await;
        let (parts2, tris1) = (d.read(|w, _| w.snap.parts.len()), d.tris());
        let joined = d.read(|w, _| w.snap.source.contains("part \"base\" = (box(w, w, t)) + (sk |> extrude(t * 3))"));
        d.check("create: Extrude with Join rewrites the target part and keeps the part count", joined && parts2 == parts1 && tris1 != tris0, format!("parts {parts1} -> {parts2}, tris {tris0} -> {tris1}, joined {joined}"));
        d.note("after Join", d.read(|w, _| format!("{} || {:?}", w.snap.source.replace('\n', " | "), w.snap.diagnostics.iter().map(|x| x.message.clone()).collect::<Vec<_>>())));
        d.shot("39-after-join").await;
    }


    if d.want("sketchloop") {
        // ---- the live sketch loop with real mouse and keys (T29): New sketch -> rectangle and
        // circle -> dimension with param expressions -> fully constrained -> Finish -> extrude as
        // a new part -> change the param and the part follows -> edit a dimension by double click
        use super::tools::DialogKind;
        let src = "unit mm\nparam w = 40 [10..100] \"Width\"\nparam h = 25 [5..60] \"Height\"\npart \"pin\" = cyl(d = 4, h = 4) |> move(-30, -30, 0)\n".to_string();
        d.act(move |w, _, cx| w.open_example(src, cx));
        d.idle().await;
        d.sleep(400).await;
        d.act(|w, win, cx| {
            w.open_dialog(DialogKind::NewSketch, win, cx);
            if let Some(d) = w.tools.dialog.as_mut() {
                d.plane = 0;
            }
        });
        d.act(|w, _, cx| w.submit_dialog(cx));
        d.idle().await;
        let in_mode = d.until(8_000, |w, _| w.tools.sketch.is_some()).await;
        d.check("loop: New sketch enters sketch mode", in_mode, "");
        d.sleep(400).await;
        // Rectangle from the origin: the first corner snaps to it.
        d.key("r").await;
        let (a, b) = (d.sk(0., 0.), d.sk(40., 25.));
        d.click(a).await;
        d.click(b).await;
        d.idle().await;
        let (n, dof, _) = d.sketch_dof();
        d.check("loop: Rectangle draws 4 lines", n == 4, format!("entities={n} dof={dof}"));
        d.key("f").await;
        d.key("c").await;
        let (c0, c1) = (d.sk(28., 12.), d.sk(33., 12.));
        d.click(c0).await;
        d.click(c1).await;
        d.idle().await;
        let (n, dof, _) = d.sketch_dof();
        d.check("loop: Circle adds a fifth entity", n == 5, format!("entities={n} dof={dof}"));
        d.shot("50-sketch-drawn").await;
        // Dimension tool: bottom line = w, left line = h, circle = h / 5 (param expressions).
        d.key("d").await;
        for (at, text) in [((20., 0.), "w"), ((0., 12.), "h"), ((33., 12.), "h / 5")] {
            let p0 = d.sk(at.0, at.1);
            d.click(p0).await;
            if at.0 != 33. {
                d.key("enter").await; // a line waits for a second pick; Enter takes its length
            }
            let open = d.read(|w, cx| w.sketch_ed.read(cx).probe().2);
            d.check(&format!("loop: Dimension at ({},{}) opens the expression field", at.0, at.1), open, "");
            if at.0 == 20. {
                d.shot("51-dimension-field").await;
            }
            d.type_text(text).await;
            d.key("enter").await;
            d.idle().await;
        }
        let dims: Vec<(String, Option<f64>)> = d.read(|w, cx| {
            w.sketch_ed.read(cx).doc().constraints.iter().filter(|c| c.kind.is_dimension()).map(|c| (c.expr.clone().unwrap_or_default(), c.value)).collect()
        });
        d.check("loop: three dimensions with their expressions", dims.len() == 3 && dims.iter().any(|x| x.0 == "w") && dims.iter().any(|x| x.0 == "h / 5"), format!("{dims:?}"));
        // Pin the circle's centre with Fix (select it, press the Fix button).
        d.key("escape").await;
        let ctr = d.sk(28., 12.);
        d.click(ctr).await;
        let sel = d.read(|w, cx| format!("{:?} tool={:?}", w.sketch_ed.read(cx).selection(), w.sketch_ed.read(cx).tool()));
        d.note("selection before Fix", sel);
        d.shot("52-before-fix").await;
        d.click((FIX_X, CONSTRAINT_Y)).await;
        d.idle().await;
        let (n, dof, conv) = d.sketch_dof();
        d.shot("53-constrained").await;
        d.check("loop: sketch is fully constrained (0 dof)", n == 5 && dof == 0 && conv, format!("entities={n} dof={dof} converged={conv}"));
        // Finish sketch with the button, then extrude as a new part.
        d.click_p("sk-finish").await;
        let out = d.until(3_000, |w, _| w.tools.sketch.is_none()).await;
        d.check("loop: Finish sketch button returns to 3D", out, "");
        d.act(|w, win, cx| {
            w.open_dialog(DialogKind::Extrude, win, cx);
            let ins = w.tools.dialog.as_ref().map(|d| d.inputs.clone()).unwrap_or_default();
            ins[0].update(cx, |e, cx| e.set_text("10", cx));
            w.submit_dialog(cx);
        });
        d.idle().await;
        d.sleep(400).await;
        d.note("source after extrude", d.read(|w, _| w.snap.source.replace('\n', " | ")));
        let part = |d: &Drv| d.read(|w, _| w.snap.summary.parts.iter().find(|p| p.name == "extrude1").map(|p| (p.size, p.volume)));
        let pv = part(d);
        let want_vol = (40. * 25. - std::f64::consts::PI * 25.) * 10.;
        d.check(
            "loop: extruded part is 40 x 25 x 10 with a hole of r=5 (h / 5)",
            pv.is_some_and(|(s, v)| (s[0] - 40.).abs() < 0.1 && (s[1] - 25.).abs() < 0.1 && (s[2] - 10.).abs() < 0.1 && (v - want_vol).abs() < want_vol * 0.02),
            format!("{pv:?} want volume ~{want_vol:.0}"),
        );
        d.click_p("vp-fit").await; // the camera still frames the old pin: Fit
        d.shot("54-extruded").await;
        // Change the params and the part follows.
        d.act(|w, _, _| w.doc.send(Request::SetParam("w".into(), Value::Num(60.))));
        d.idle().await;
        d.sleep(300).await;
        let pv = part(d);
        d.check("loop: changing param w to 60 widens the extruded part", pv.is_some_and(|(s, _)| (s[0] - 60.).abs() < 0.1 && (s[1] - 25.).abs() < 0.1), format!("{pv:?}"));
        d.act(|w, _, _| w.doc.send(Request::SetParam("h".into(), Value::Num(35.))));
        d.idle().await;
        d.sleep(300).await;
        let pv = part(d);
        d.check("loop: changing param h to 35 changes depth and the circle follows", pv.is_some_and(|(s, v)| (s[1] - 35.).abs() < 0.1 && v < 60. * 35. * 10. - 100.), format!("{pv:?}"));
        d.click_p("vp-fit").await;
        d.shot("55-param-followed").await;
        // Re-enter the sketch and edit the `w` dimension by double click.
        d.act(|w, _, cx| w.enter_sketch("sketch1", cx));
        d.sleep(500).await;
        d.shot("56-reentered").await;
        let label = d.read(|w, cx| {
            let ed = w.sketch_ed.read(cx);
            let (v, b, _) = ed.probe();
            overlay_label(ed.doc(), &v, "w").map(|r| (f32::from(b.origin.x) + r[0] as f32, f32::from(b.origin.y) + r[1] as f32))
        });
        if let Some(at) = label {
            d.dclick(at).await;
            let open = d.read(|w, cx| w.sketch_ed.read(cx).probe().2);
            d.check("loop: double-clicking a dimension opens its field", open, format!("{at:?}"));
            d.shot("57-dimension-edit").await;
            d.type_text("w / 2").await; // the field opens with its value selected: typing replaces it
            d.key("enter").await;
            d.idle().await;
            d.sleep(300).await;
            let pv = part(d);
            d.check("loop: edited dimension (w / 2) now drives the part: 30 wide", pv.is_some_and(|(s, _)| (s[0] - 30.).abs() < 0.1), format!("{pv:?}"));
            d.act(|w, _, _| w.doc.send(Request::SetParam("w".into(), Value::Num(80.))));
            d.idle().await;
            d.sleep(300).await;
            let pv = part(d);
            d.check("loop: and follows the param again: w = 80 gives 40 wide", pv.is_some_and(|(s, _)| (s[0] - 40.).abs() < 0.1), format!("{pv:?}"));
        } else {
            d.check("loop: found the w dimension label", false, "no overlay item");
        }
        d.act(|w, _, cx| w.exit_sketch(cx));
    }


    if d.want("paramsui") {
        // ---- parameters manager with real clicks and typing (T29): + dialog, rename, delete ----
        let src = "unit mm\nparam w = 40 [10..100] \"Width\"\nparam t = 6 [2..20] \"Thick\"\npart \"base\" = box(w, w, t)\n".to_string();
        d.act(move |w, _, cx| w.open_example(src, cx));
        d.idle().await;
        d.sleep(400).await;
        d.shot("60-params-before").await;
        d.click_p("param-add").await;
        let open = d.read(|w, _| w.tools.dialog.is_some());
        d.check("params ui: the + button opens the Add parameter dialog", open, "");
        d.type_text("gap").await;
        d.click((DIALOG_FIELD_X, DIALOG_VALUE_Y)).await;
        d.key("cmd-a").await; // the value field starts with 10: select it, then type over it
        d.type_text("3").await;
        d.shot("61-params-typed").await;
        d.click_p("dialog-ok").await;
        d.idle().await;
        let added = d.until(5_000, |w, _| w.snap.params.iter().any(|p| p.name == "gap")).await;
        d.check("params ui: typing a name and value and clicking Add adds the param", added && num_of(d.param("gap")) == 3., format!("{:?}", d.param("gap")));
        d.shot("62-params-added").await;
        // rename through the pencil: the name becomes a field; Enter applies
        d.click_p("param-rename-gap").await;
        d.key("cmd-a").await;
        d.type_text("clearance").await;
        d.shot("63-params-renaming").await;
        d.key("enter").await;
        d.idle().await;
        let renamed = d.until(5_000, |w, _| w.snap.params.iter().any(|p| p.name == "clearance") && !w.snap.params.iter().any(|p| p.name == "gap")).await;
        d.check("params ui: pencil, typing a new name and Enter renames the param", renamed, format!("{:?}", d.read(|w, _| w.snap.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>())));
        d.shot("64-params-renamed").await;
        // delete: the cross on a used param is refused with the lines using it, on an unused one removes it
        d.click_p("param-delete-w").await;
        let refused = d.until(5_000, |w, _| w.tools.op_errors.contains_key("w")).await;
        let still = d.read(|w, _| w.snap.params.iter().any(|p| p.name == "w"));
        d.check("params ui: the cross on a used param is refused and the param stays", refused && still, format!("{:?}", d.read(|w, _| w.tools.op_errors.get("w").cloned())));
        d.shot("65-params-refused").await;
        d.click_p("param-delete-clearance").await;
        d.idle().await;
        let gone = d.until(5_000, |w, _| !w.snap.params.iter().any(|p| p.name == "clearance")).await;
        d.check("params ui: the cross on an unused param removes it", gone, "");
    }


    if d.want("assemblyui") {
        // ---- assembly tree with real clicks (T29): collapse, eye, isolate (alt-click), select ----
        d.act(|w, _, _| w.open_path(PathBuf::from("examples/table.pmod")));
        d.idle().await;
        d.sleep(800).await;
        d.shot("70-tree-open").await;
        let leaves = d.read(|w, _| w.first_assembly().map(|a| a.1.len()).unwrap_or(0));
        d.check("assembly ui: the table opens with its instances listed", leaves >= 5, format!("{leaves} leaves"));
        // collapse and expand by clicking the assembly row
        d.click_p("part-0").await;
        let c1 = d.read(|w, _| w.tools.collapsed.len());
        d.shot("71-tree-collapsed").await;
        d.click_p("part-0").await;
        let c2 = d.read(|w, _| w.tools.collapsed.len());
        d.check("assembly ui: clicking the assembly row collapses then expands it", c1 == 1 && c2 == 0, format!("collapsed {c1} then {c2}"));
        // eye on the first leg
        d.click_p("eye-2").await;
        let h1 = d.read(|w, _| w.hidden_parts().len());
        let collapsed_by_eye = d.read(|w, _| w.tools.collapsed.len());
        d.shot("72-tree-leg-hidden").await;
        d.click_p("eye-2").await;
        let h2 = d.read(|w, _| w.hidden_parts().len());
        d.check("assembly ui: the eye hides one instance and shows it again", h1 == 1 && h2 == 0 && collapsed_by_eye == 0, format!("hidden {h1} then {h2}, collapsed {collapsed_by_eye}"));
        // eye on the assembly hides every instance
        d.click_p("eye-0").await;
        let all = d.read(|w, _| w.hidden_parts().len());
        d.shot("73-tree-all-hidden").await;
        d.click_p("eye-0").await;
        let none = d.read(|w, _| w.hidden_parts().len());
        d.check("assembly ui: the eye on the assembly hides all of its instances", all == leaves && none == 0, format!("{all} of {leaves} hidden, then {none}"));
        // alt-click isolates one instance
        let at = d.probe_pt("part-4").unwrap_or((120., 200.));
        d.mv(at, false).await;
        d.down(at, MouseButton::Left, ALT).await;
        d.up(at, MouseButton::Left, ALT).await;
        d.sleep(200).await;
        let iso = d.read(|w, _| (w.hidden_parts().len(), w.tools.isolated.clone()));
        d.shot("74-tree-isolated").await;
        d.check("assembly ui: alt-click isolates that instance", iso.0 + 1 == leaves && iso.1.is_some(), format!("{} hidden of {leaves}, isolated {:?}", iso.0, iso.1));
        d.mv(at, false).await;
        d.down(at, MouseButton::Left, ALT).await;
        d.up(at, MouseButton::Left, ALT).await;
        d.sleep(200).await;
        let back = d.read(|w, _| w.hidden_parts().len());
        d.check("assembly ui: alt-click again brings everything back", back == 0, format!("{back} hidden"));
        // click a row to select its instance in the viewport
        d.click_p("part-3").await;
        let sel = d.read(|w, cx| w.viewport.read(cx).selected());
        d.shot("75-tree-selected").await;
        d.check("assembly ui: clicking an instance row selects it in the viewport", sel.is_some(), format!("{sel:?}"));
        d.click_p("part-3").await;
        let sel2 = d.read(|w, cx| w.viewport.read(cx).selected());
        d.check("assembly ui: clicking it again clears the selection", sel2.is_none(), format!("{sel2:?}"));
        // the other two bundled assembly examples open cleanly in the app
        for (file, shot) in [("examples/caster.pmod", "76-caster"), ("examples/sketch_plate.pmod", "77-sketch-plate")] {
            d.act(move |w, _, _| w.open_path(PathBuf::from(file)));
            d.idle().await;
            d.sleep(800).await;
            let (parts, errs, tris, sketches) = d.read(|w, _| {
                (w.snap.parts.len(), w.snap.summary.errors, w.snap.meshes.iter().map(|m| m.mesh.indices.len() / 3).sum::<usize>(), w.snap.sketches.len())
            });
            let msgs = d.read(|w, _| w.snap.diagnostics.iter().map(|x| x.message.clone()).collect::<Vec<_>>());
            d.check(&format!("examples: {file} opens with parts and geometry and no errors"), parts > 0 && tris > 0 && errs == 0, format!("{parts} parts, {tris} tris, {sketches} sketches, {errs} errors, {msgs:?}"));
            d.shot(shot).await;
        }
    }

    if d.want("assembly") {
        // ---- assembly tree on the bundled table example (real file, so its imports resolve) ----
        d.act(|w, _, _| w.open_path(PathBuf::from("examples/table.pmod")));
        d.idle().await;
        d.sleep(600).await;
        let asm = d.read(|w, _| w.first_assembly());
        d.check("assembly: tree has an assembly node with instances", asm.as_ref().is_some_and(|a| !a.1.is_empty()), format!("{:?}", asm.as_ref().map(|a| (&a.0, a.1.len()))));
        d.shot("40-assembly-tree").await;
        if let Some((key, leaves)) = asm {
            // collapse
            let k2 = key.clone();
            d.act(move |w, _, cx| {
                w.tools.collapsed.insert(k2);
                cx.notify();
            });
            d.sleep(300).await;
            d.shot("41-assembly-collapsed").await;
            d.act(|w, _, cx| {
                w.tools.collapsed.clear();
                cx.notify();
            });
            // hide the whole assembly, then show it again
            let l2 = leaves.clone();
            d.act(move |w, _, cx| w.toggle_hidden(&l2, cx));
            let n = d.read(|w, _| w.hidden_parts().len());
            d.check("assembly: eye on the assembly hides every instance", n == leaves.len(), format!("{n} of {}", leaves.len()));
            d.shot("42-assembly-hidden").await;
            let l2 = leaves.clone();
            d.act(move |w, _, cx| w.toggle_hidden(&l2, cx));
            // isolate one instance
            let one = vec![leaves[0].clone()];
            let (k, o2) = (leaves[0].clone(), one.clone());
            d.act(move |w, _, cx| w.isolate(&k, &o2, cx));
            let n = d.read(|w, _| w.hidden_parts().len());
            d.check("assembly: isolate keeps one instance visible", n + 1 == leaves.len(), format!("{n} hidden of {}", leaves.len()));
            d.shot("43-assembly-isolated").await;
            d.act(|w, _, cx| {
                w.tools.hidden.clear();
                w.tools.isolated = None;
                w.push_meshes(cx);
                w.select_part(Some(0), cx);
            });
            let sel = d.read(|w, cx| w.viewport.read(cx).selected());
            d.check("assembly: selecting an instance row selects it in the viewport", sel == Some(0), format!("{sel:?}"));
            d.shot("44-assembly-selected").await;
        }
    }

    if d.want("nav") {
        nav_script(d).await;
    }
    if d.want("motion") {
        motion_script(d).await;
    }
    if std::env::var("PM_SELFTEST_ONLY").map(|v| v.split(',').any(|x| x == "v8")).unwrap_or(false) {
        // Not part of a plain run: the V8 needs a release build and 15-20 s per rebuild.
        v8_script(d).await;
    }
}

/// The real `examples/v8.pmod` (not a copy): play "show", cut it through cylinder 1 in the right
/// view, scrub, then change `stroke` and see the model rebuild and the study re-solve.
/// Run with `RELEASE=1 PM_SELFTEST_ONLY=v8 ./run.sh selftest out/v8`.
async fn v8_script(d: &mut Drv) {
    let path = PathBuf::from("examples/v8.pmod");
    d.act(move |w, _, _| w.open_path(path));
    let up = d.until(240_000, |w, _| w.title.contains("v8.pmod") && w.snap.parts.len() > 20 && !w.snap.motions.is_empty() && !w.busy && w.inflight.is_none()).await;
    let (title, errs, warns, nparts) = d.read(|w, _| (w.title.clone(), w.snap.summary.errors, w.snap.summary.warnings, w.snap.parts.len()));
    d.check("v8: the title bar reads v8.pmod", title.contains("v8.pmod") && !title.contains("work.pmod"), format!("{title:?}"));
    d.check("v8: the V8 builds without errors", up && errs == 0, format!("{nparts} parts, {errs} errors, {warns} warnings"));
    d.note("v8", format!("{warns} warnings (a B-rep timeout warning on the block means: rerun with PARAMOD_BREP_TIMEOUT=60+)"));
    d.sleep(800).await;

    // Motion tab, study "show".
    d.act(|w, _, cx| {
        w.drawer_open = true;
        w.drawer_tab = 0;
        cx.notify();
    });
    d.sleep(200).await;
    d.click_p("drawer-tab-4").await;
    let show = d.read(|w, _| w.snap.motions.iter().position(|m| m.1.name == "show"));
    d.check("v8: the model has a study called show", show.is_some(), format!("{:?}", d.read(|w, _| w.snap.motions.iter().map(|m| m.1.name.clone()).collect::<Vec<_>>())));
    d.act(move |w, _, cx| w.motion_pick_study(show.unwrap_or(0), cx));
    let solved = d.until(120_000, |w, _| w.motion.result.as_ref().is_some_and(|r| r.study.name == "show" && w.motion.result_rev == w.snap.revision)).await;
    d.check("v8: study show solves", solved, format!("error {:?}", d.read(|w, _| w.motion.error.clone())));
    let piston = d.read(|w, _| w.snap.parts.iter().position(|p| p.name.contains("piston"))).unwrap_or(0);
    let travel = |d: &Drv| {
        d.read(|w, _| {
            let mi = w.snap.meshes.iter().position(|m| m.part == piston)?;
            let r = w.motion.result.as_ref()?;
            let zs: Vec<f32> = (0..r.frames.len()).map(|f| r.part_transforms(f).get(mi).map(|m| m.w_axis.z).unwrap_or(0.0)).collect();
            Some(zs.iter().cloned().fold(f32::MIN, f32::max) - zs.iter().cloned().fold(f32::MAX, f32::min))
        })
    };
    let stroke0 = num_of(d.param("stroke"));
    let t0 = travel(d).unwrap_or(0.0) as f64;
    // The first piston runs along a bore tilted by the bank angle, so only its z share is measured:
    // travel is proportional to the stroke.
    d.check("v8: the piston moves over the cycle", t0 > 10.0, format!("z travel {t0:.2} (stroke {stroke0:.2})"));

    // Play for a moment with a real click, then pause.
    d.click((MOTION_PLAY_X, MOTION_ROW_Y)).await;
    d.sleep(1_200).await;
    let (playing, frame) = d.read(|w, _| (w.motion.playing, w.motion.frame));
    d.check("v8: Play advances the study", playing && frame > 0, format!("playing={playing} frame={frame}"));
    d.click((MOTION_PLAY_X, MOTION_ROW_Y)).await;
    d.act(|w, _, cx| w.motion_set_time(1.5, cx));
    d.sleep(600).await;
    d.shot("v8-motion").await;

    // Right view with the numpad key, then the cut through cylinder 1.
    let (area, _) = d.read(|w, cx| (w.viewport.read(cx).probe().1, ()));
    let vp_click = (f32::from(area.origin.x) + 40., f32::from(area.origin.y) + 60.);
    d.click(vp_click).await; // focus the viewport (empty corner)
    d.key("3").await;
    settle(d).await;
    d.key("home").await;
    settle(d).await;
    let k = d.view().0;
    d.check("v8: key 3 gives the orthographic Right view", super::super::viewport::nav::axis_view(&k) == Some(pm_render::ViewPreset::Right) && k.ortho, format!("yaw {:.2} ortho {}", k.yaw, k.ortho));
    for _ in 0..3 {
        d.key("+").await; // zoom in with the keypad plus
    }
    d.click_p("vp-section").await;
    d.act(|w, _, cx| {
        w.viewport.update(cx, |v, cx| {
            let mut s = v.section();
            s.axis = 0;
            s.hatch = false;
            v.set_section(s, cx);
            v.set_section_offset(-11.5, cx);
        })
    });
    d.sleep(900).await;
    let (plane, off) = d.read(|w, cx| (w.viewport.read(cx).requested_section(), w.viewport.read(cx).section_offset()));
    d.check("v8: section on, axis X, offset -11.5", plane.is_some_and(|p| p.normal.x > 0.5 && (p.offset + 11.5).abs() < 1e-3) && (off + 11.5).abs() < 1e-3, format!("{plane:?}"));

    // Two scrub positions: the pistons stand at different heights in the bores.
    let dz = |d: &Drv| d.read(|w, cx| w.viewport.read(cx).part_transform(piston).w_axis.z);
    d.act(|w, _, cx| w.motion_set_time(0.0, cx));
    d.sleep(900).await;
    let za = dz(d);
    d.shot("v8-section-a").await;
    d.act(|w, _, cx| w.motion_set_time(1.0, cx));
    d.sleep(900).await;
    let zb = dz(d);
    d.shot("v8-section-b").await;
    d.check("v8: scrubbing moves the pistons in the bores", (za - zb).abs() > 5.0, format!("piston z {za:.1} then {zb:.1}"));

    // Change the stroke with a real drag on its slider: the model rebuilds and the study re-solves.
    let (rev0, res0) = d.read(|w, _| (w.snap.revision, w.motion.result.as_ref().map(|r| std::sync::Arc::as_ptr(r) as usize)));
    let b = d.read(|w, _| w.slider_bounds.get("stroke").map(|c| c.get()));
    if let Some(b) = b {
        let y = centre(b).1;
        let (x0, wd) = (f32::from(b.origin.x), f32::from(b.size.width));
        // stroke is [60..100]: 0.5 of the track is 80
        d.drag((x0 + wd * 0.71, y), (x0 + wd * 0.5, y), 2, MouseButton::Left, NONE).await;
    }
    let rebuilt = d.until(300_000, |w, _| w.snap.revision > rev0 && !w.busy && w.inflight.is_none() && w.motion.result.is_some() && w.motion.result_rev == w.snap.revision && w.motion.result.as_ref().map(|r| std::sync::Arc::as_ptr(r) as usize) != res0).await;
    let stroke1 = num_of(d.param("stroke"));
    let t1 = travel(d).unwrap_or(0.0) as f64;
    d.check("v8: changing stroke rebuilds the model and re-solves the study", rebuilt && (stroke1 - stroke0).abs() > 3.0 && (t1 / t0 - stroke1 / stroke0).abs() < 0.02, format!("rev {rev0} -> {}, stroke {stroke0:.1} -> {stroke1:.1}, piston travel {t0:.1} -> {t1:.1}", d.rev()));
    d.sleep(600).await;
    d.shot("v8-after-stroke").await;
}

async fn settle(d: &Drv) {
    d.until(3_000, |w, cx| !w.viewport.read(cx).animating()).await;
}

/// Blender style navigation (T43) with synthetic input through the window pipeline: middle-drag
/// gestures, trackpad scroll and pinch, the numpad keys, the gizmo, and the sketch canvas.
async fn nav_script(d: &mut Drv) {
    use pm_render::ViewPreset as V;
    let cam = |d: &Drv| d.read(|w, cx| w.viewport.read(cx).probe().0);
    d.click_p("vp-view-Iso").await; // Iso (the button frames the model)
    d.click_p("vp-fit").await; // Fit
    settle(d).await;
    d.sleep(300).await;
    let (_, area, ..) = d.view();
    let c = centre(area);

    // ---- mouse ----
    let c0 = cam(d);
    d.drag(c, (c.0 + 100., c.1 - 40.), 10, MouseButton::Middle, NONE).await;
    let c1 = cam(d);
    d.check("nav: middle-drag orbits", (c1.yaw - c0.yaw).abs() > 0.3 && (c1.pitch - c0.pitch).abs() > 0.1, format!("yaw {:.2} -> {:.2}, pitch {:.2} -> {:.2}", c0.yaw, c1.yaw, c0.pitch, c1.pitch));
    d.check("nav: middle-drag right turns the model right (yaw decreases)", c1.yaw < c0.yaw, format!("{:.2} -> {:.2}", c0.yaw, c1.yaw));
    d.drag(c, (c.0 + 80., c.1 + 30.), 8, MouseButton::Middle, SHIFT).await;
    let c2 = cam(d);
    d.check("nav: shift+middle-drag pans", (c2.target - c1.target).length() > 1e-3 && (c2.yaw - c1.yaw).abs() < 1e-4, format!("target moved {:.3}", (c2.target - c1.target).length()));
    d.drag(c, (c.0, c.1 - 60.), 8, MouseButton::Middle, CTRL).await;
    let c3 = cam(d);
    d.check("nav: ctrl+middle-drag up zooms in", c3.distance < c2.distance * 0.9 && (c3.yaw - c2.yaw).abs() < 1e-4, format!("distance {:.1} -> {:.1}", c2.distance, c3.distance));
    d.drag(c, (c.0 + 90., c.1), 8, MouseButton::Left, ALT).await;
    let c4 = cam(d);
    d.check("nav: alt+left-drag orbits (three-button emulation)", (c4.yaw - c3.yaw).abs() > 0.3, format!("yaw {:.2} -> {:.2}", c3.yaw, c4.yaw));
    let shift_alt = Modifiers { shift: true, alt: true, ..NONE };
    d.drag(c, (c.0 + 60., c.1), 6, MouseButton::Left, shift_alt).await;
    let c5 = cam(d);
    d.check("nav: shift+alt+left-drag pans", (c5.target - c4.target).length() > 1e-3 && (c5.yaw - c4.yaw).abs() < 1e-4, format!("target moved {:.3}", (c5.target - c4.target).length()));

    // wheel zooms toward the cursor: the model point under the cursor stays under it
    d.click_p("vp-view-Iso").await;
    d.click_p("vp-fit").await;
    settle(d).await;
    d.sleep(200).await;
    let (cm, area, ..) = d.view();
    let at = (area.origin.x.as_f32() + area.size.width.as_f32() * 0.8, area.origin.y.as_f32() + area.size.height.as_f32() * 0.3);
    let project = |cm: &pm_render::Camera, p: pm_core::glam::Vec3, area: Bounds<Pixels>| {
        let aspect = area.size.width.as_f32() / area.size.height.as_f32();
        let q = cm.proj_matrix(aspect, 0.1, 1e6) * cm.view_matrix() * p.extend(1.0);
        (q.x / q.w, q.y / q.w)
    };
    // the world point on the target plane under `at`
    let (r, u, _) = cm.basis();
    let ndc = ((at.0 - area.origin.x.as_f32()) / area.size.width.as_f32() * 2. - 1., 1. - (at.1 - area.origin.y.as_f32()) / area.size.height.as_f32() * 2.);
    let hh = cm.view_height() * 0.5;
    let aspect = area.size.width.as_f32() / area.size.height.as_f32();
    let pt = cm.target + r * ndc.0 * hh * aspect + u * ndc.1 * hh;
    d.scroll(at, ScrollDelta::Lines(point(0., 3.)), NONE);
    d.sleep(200).await;
    let cz = cam(d);
    let (a, b) = (project(&cm, pt, area), project(&cz, pt, area));
    d.check("nav: wheel zooms in toward the cursor", cz.distance < cm.distance * 0.8 && (cz.target - cm.target).length() > 1e-3, format!("distance {:.1} -> {:.1}", cm.distance, cz.distance));
    d.check("nav: the point under the cursor stays under it (perspective, target depth)", (a.0 - b.0).abs() < 0.02 && (a.1 - b.1).abs() < 0.02, format!("{a:?} -> {b:?}"));
    d.scroll(at, ScrollDelta::Lines(point(0., 1.)), SHIFT);
    d.sleep(100).await;
    let cs = cam(d);
    d.check("nav: shift+wheel pans", (cs.target - cz.target).length() > 1e-3 && (cs.distance - cz.distance).abs() < 1e-4, format!("{:?}", cs.target - cz.target));
    d.scroll(c, ScrollDelta::Pixels(point(px(30.), px(0.))), SHIFT);
    d.sleep(100).await;
    let cp = cam(d);
    d.check("nav: trackpad shift+scroll pans", (cp.target - cs.target).length() > 1e-4, format!("{:?}", cp.target - cs.target));
    d.scroll(c, ScrollDelta::Pixels(point(px(40.), px(0.))), NONE);
    d.sleep(100).await;
    let co = cam(d);
    d.check("nav: trackpad two-finger scroll orbits", (co.yaw - cp.yaw).abs() > 0.1, format!("yaw {:.2} -> {:.2}", cp.yaw, co.yaw));
    d.dispatch(PlatformInput::Pinch(PinchEvent { position: p(at.0, at.1), delta: 0.3, modifiers: NONE, phase: TouchPhase::Moved }));
    d.sleep(100).await;
    let cq = cam(d);
    d.check("nav: pinch zooms in toward the cursor", cq.distance < co.distance * 0.85 && (cq.target - co.target).length() > 1e-4, format!("distance {:.1} -> {:.1}", co.distance, cq.distance));

    // ---- keys (the viewport has focus after the mouse down above) ----
    d.click_p("vp-view-Iso").await;
    d.click_p("vp-fit").await;
    settle(d).await;
    d.act(|w, win, cx| { let h = w.viewport.read(cx).focus_handle(cx); win.focus(&h, cx); });
    d.sleep(100).await;
    for (keys, want) in [("1", V::Front), ("ctrl-1", V::Back), ("3", V::Right), ("ctrl-3", V::Left), ("7", V::Top), ("ctrl-7", V::Bottom)] {
        d.key(keys).await;
        settle(d).await;
        let k = cam(d);
        let got = super::super::viewport::nav::axis_view(&k);
        d.check(&format!("nav: key {keys} looks {want:?} and is orthographic"), got == Some(want) && k.ortho, format!("{got:?} ortho={} yaw={:.2} pitch={:.2}", k.ortho, k.yaw, k.pitch));
    }
    d.key("1").await;
    settle(d).await;
    d.key("9").await;
    settle(d).await;
    let k = cam(d);
    d.check("nav: key 9 looks from the opposite side", super::super::viewport::nav::axis_view(&k) == Some(V::Back), format!("{:?}", super::super::viewport::nav::axis_view(&k)));
    d.shot("98-nav-ortho-back").await;
    d.key("5").await;
    let k5 = cam(d);
    d.check("nav: key 5 toggles perspective (and the Ortho pill follows)", !k5.ortho && !d.read(|w, cx| w.viewport.read(cx).display().ortho), format!("ortho={}", k5.ortho));
    d.key("5").await;
    d.check("nav: key 5 again goes orthographic", cam(d).ortho && d.read(|w, cx| w.viewport.read(cx).display().ortho), "");
    d.key("7").await;
    settle(d).await;
    d.key("5").await;
    d.key("5").await;
    d.drag(c, (c.0 + 40., c.1 + 10.), 6, MouseButton::Middle, NONE).await;
    d.check("nav: explicit ortho survives an orbit", cam(d).ortho, "");
    d.key("7").await;
    settle(d).await;
    d.key("5").await; // perspective
    d.key("1").await; // axis view -> auto ortho
    settle(d).await;
    d.drag(c, (c.0 + 40., c.1 + 10.), 6, MouseButton::Middle, NONE).await;
    let ka = cam(d);
    d.check("nav: orbiting away from an axis view returns to perspective", !ka.ortho && !d.read(|w, cx| w.viewport.read(cx).display().ortho), format!("ortho={}", ka.ortho));
    d.key("1").await;
    settle(d).await;
    let k0 = cam(d);
    d.key("6").await;
    let k1 = cam(d);
    d.check("nav: key 6 orbits 15 degrees", ((k0.yaw - k1.yaw).to_degrees().abs() - 15.0).abs() < 0.5, format!("yaw {:.1} -> {:.1} deg", k0.yaw.to_degrees(), k1.yaw.to_degrees()));
    d.key("8").await;
    let k2 = cam(d);
    d.check("nav: key 8 orbits up 15 degrees", ((k2.pitch - k1.pitch).to_degrees().abs() - 15.0).abs() < 0.5, format!("pitch {:.1} -> {:.1} deg", k1.pitch.to_degrees(), k2.pitch.to_degrees()));
    d.key("4").await;
    d.key("2").await;
    let k3 = cam(d);
    d.check("nav: keys 4 and 2 undo 6 and 8", (k3.yaw - k0.yaw).abs() < 0.01 && (k3.pitch - k0.pitch).abs() < 0.01, format!("yaw {:.3} vs {:.3}", k3.yaw, k0.yaw));
    d.key("1").await;
    settle(d).await;
    let k4 = cam(d);
    d.key("ctrl-6").await;
    let k5 = cam(d);
    d.check("nav: ctrl+6 pans right", (k5.target - k4.target).length() > 1e-3 && (k5.yaw - k4.yaw).abs() < 1e-5, format!("{:?}", k5.target - k4.target));
    d.key("+").await;
    let k6 = cam(d);
    d.key("-").await;
    let k7 = cam(d);
    d.check("nav: + zooms in and - zooms out", k6.distance < k5.distance && k7.distance > k6.distance, format!("{:.1} {:.1} {:.1}", k5.distance, k6.distance, k7.distance));
    d.key("home").await;
    settle(d).await;
    let kh = cam(d);
    d.check("nav: Home frames the whole model", (kh.target - d.read(|w, cx| w.viewport.read(cx).goal_camera().target)).length() < 1e-5 && kh.distance > 0.0, format!("distance {:.1}", kh.distance));
    // `.` frames the selection
    let n = d.read(|w, _| w.snap.parts.len());
    if n > 0 {
        d.act(|w, _, cx| w.viewport.update(cx, |v, cx| v.set_selected(Some(0), cx)));
        d.key("1").await;
        d.key(".").await;
        settle(d).await;
        let ks = cam(d);
        d.check("nav: . frames the selected part", ks.distance < kh.distance * 1.01, format!("distance {:.1} vs {:.1}", ks.distance, kh.distance));
        d.act(|w, _, cx| w.viewport.update(cx, |v, cx| v.set_selected(None, cx)));
    }
    // keys typed into a text field are not navigation
    d.act(|w, win, cx| {
        w.viewport.update(cx, |v, cx| {
            let mut s = v.section();
            s.on = true;
            v.set_section(s, cx);
        });
        let _ = win;
    });
    d.sleep(300).await;
    d.act(|w, win, cx| w.viewport.update(cx, |v, cx| v.focus_section_field(win, cx)));
    d.sleep(100).await;
    let before = cam(d);
    d.key("7").await;
    d.sleep(300).await;
    d.check("nav: a digit typed into the section field does not change the view", cam(d) == before && !d.read(|w, cx| w.viewport.read(cx).animating()), "");
    d.act(|w, _, cx| w.viewport.update(cx, |v, cx| {
        let mut s = v.section();
        s.on = false;
        v.set_section(s, cx);
    }));

    // ---- gizmo ----
    d.click_p("vp-view-Iso").await; // Iso
    settle(d).await;
    d.sleep(300).await;
    let gb = d.read(|w, cx| w.viewport.read(cx).gizmo_bounds());
    d.check("nav: the gizmo sits in the top right of the viewport", gb.size.width.as_f32() > 50. && gb.right() <= area.right() && gb.top() > area.top(), format!("{gb:?}"));
    d.shot("97-nav-gizmo").await;
    let ball = |d: &Drv, axis: usize, pos: bool| {
        d.read(|w, cx| w.viewport.read(cx).gizmo_probe().into_iter().find(|(b, _)| b.axis == axis && b.positive == pos).map(|(_, at)| at))
    };
    let zp = ball(d, 2, true).unwrap_or((0., 0.));
    d.click(zp).await;
    settle(d).await;
    let k = cam(d);
    d.check("nav: clicking the Z ball snaps to the Top view", super::super::viewport::nav::axis_view(&k) == Some(V::Top) && k.ortho, format!("{:?}", super::super::viewport::nav::axis_view(&k)));
    let zp = ball(d, 2, true).unwrap_or((0., 0.));
    d.click(zp).await;
    settle(d).await;
    let k = cam(d);
    d.check("nav: clicking it again goes to the opposite (Bottom)", super::super::viewport::nav::axis_view(&k) == Some(V::Bottom), format!("{:?}", super::super::viewport::nav::axis_view(&k)));
    let xp = ball(d, 0, true).unwrap_or((0., 0.));
    d.click(xp).await;
    settle(d).await;
    let k = cam(d);
    d.check("nav: clicking the X ball snaps to the Right view", super::super::viewport::nav::axis_view(&k) == Some(V::Right), format!("{:?}", super::super::viewport::nav::axis_view(&k)));
    d.shot("99-nav-ortho-right").await;
    let ym = ball(d, 1, false).unwrap_or((0., 0.));
    d.click(ym).await;
    settle(d).await;
    let k = cam(d);
    d.check("nav: clicking the -Y ball snaps to the Front view", super::super::viewport::nav::axis_view(&k) == Some(V::Front), format!("{:?}", super::super::viewport::nav::axis_view(&k)));
    let g = centre(gb);
    d.drag((g.0 - 20., g.1 + 25.), (g.0 + 30., g.1 + 10.), 8, MouseButton::Left, NONE).await;
    let kg = cam(d);
    d.check("nav: dragging the gizmo orbits and returns to perspective", (kg.yaw - k.yaw).abs() > 0.2 && !kg.ortho, format!("yaw {:.2} -> {:.2}", k.yaw, kg.yaw));

    // ---- the existing view buttons share the code ----
    d.click_p("vp-view-Front").await; // Front
    settle(d).await;
    let k = cam(d);
    d.check("nav: the Front button is the same orthographic Front view", super::super::viewport::nav::axis_view(&k) == Some(V::Front) && k.ortho, format!("ortho={}", k.ortho));
    d.click_p("vp-view-Iso").await; // Iso
    settle(d).await;
    d.check("nav: the Iso button is perspective", !cam(d).ortho, "");

    // ---- sketch canvas ----
    let src = "unit mm\nparam w = 40 [10..100] \"Width\"\npart \"pin\" = cyl(d = 4, h = 4)\n".to_string();
    d.act(move |w, _, cx| w.open_example(src, cx));
    d.idle().await;
    d.sleep(400).await;
    d.act(|w, win, cx| {
        w.open_dialog(super::tools::DialogKind::NewSketch, win, cx);
        if let Some(dl) = w.tools.dialog.as_mut() {
            dl.plane = 0;
        }
    });
    d.act(|w, _, cx| w.submit_dialog(cx));
    d.idle().await;
    let in_mode = d.until(8_000, |w, _| w.tools.sketch.is_some()).await;
    d.check("nav: sketch mode opens for the canvas checks", in_mode, "");
    d.sleep(500).await;
    let (v0, b0, _) = d.read(|w, cx| w.sketch_ed.read(cx).probe());
    let sc = (b0.origin.x.as_f32() + b0.size.width.as_f32() * 0.5, b0.origin.y.as_f32() + b0.size.height.as_f32() * 0.5);
    d.drag(sc, (sc.0 + 70., sc.1 + 30.), 8, MouseButton::Middle, NONE).await;
    let (v1, ..) = d.read(|w, cx| w.sketch_ed.read(cx).probe());
    d.check("nav: sketch middle-drag pans", v1.center[0] < v0.center[0] - 0.1 && v1.center[1] > v0.center[1] + 0.1, format!("{:?} -> {:?}", v0.center, v1.center));
    let at = (sc.0 + 100., sc.1 - 60.);
    let local = [at.0 as f64 - b0.origin.x.as_f32() as f64, at.1 as f64 - b0.origin.y.as_f32() as f64];
    let w_before = v1.to_world(local);
    d.scroll(at, ScrollDelta::Lines(point(0., 3.)), NONE);
    d.sleep(150).await;
    let (v2, ..) = d.read(|w, cx| w.sketch_ed.read(cx).probe());
    let w_after = v2.to_world(local);
    d.check("nav: sketch wheel zooms toward the cursor", v2.scale > v1.scale * 1.2 && (w_before[0] - w_after[0]).abs() < 1e-6 && (w_before[1] - w_after[1]).abs() < 1e-6, format!("scale {:.2} -> {:.2}", v1.scale, v2.scale));
    d.key("home").await;
    let (v3, ..) = d.read(|w, cx| w.sketch_ed.read(cx).probe());
    d.check("nav: sketch Home refits the view", (v3.scale - v2.scale).abs() > 1e-6 || (v3.center != v2.center), format!("scale {:.2} centre {:?}", v3.scale, v3.center));
    d.shot("96-nav-sketch").await;
    d.act(|w, _, cx| w.exit_sketch(cx));
}

/// Where the slider-crank piston sits (z, model units) at crank angle `theta` (radians) relative
/// to the as-built pose: pin (r, 0, 0) turning about +Y, wrist on the z axis.
fn crank_piston_dz(r: f64, l: f64, theta: f64) -> f64 {
    let z = |t: f64| -r * t.sin() + (l * l - (r * t.cos()).powi(2)).sqrt();
    z(theta) - z(0.0)
}

/// The Motion tab and the section view on the slider-crank test model: solve once, play, scrub,
/// drag a joint, and cut on each axis, with window-only screenshots.
async fn motion_script(d: &mut Drv) {
    let src = d.out.join("slider_crank.pmod");
    let _ = std::fs::copy("crates/pm-engine/tests/slider_crank.pmod", &src);
    d.act({
        let src = src.clone();
        move |w, _, _| w.open_path(src)
    });
    d.idle().await;
    let loaded = d.until(20_000, |w, _| !w.snap.motions.is_empty() && !w.snap.parts.is_empty() && w.snap.summary.errors == 0).await;
    d.check("motion: slider-crank opens with a mechanism and a study", loaded, format!("{} parts, {} studies", d.read(|w, _| w.snap.parts.len()), d.read(|w, _| w.snap.motions.len())));
    d.sleep(600).await;
    d.shot("80-motion-open-model").await;

    // Open the Motion tab by clicking it, and wait for the study to solve in the background.
    d.act(|w, _, cx| {
        w.drawer_open = true;
        w.drawer_tab = 0;
        cx.notify();
    });
    d.sleep(200).await;
    d.click_p("drawer-tab-4").await;
    let on_tab = d.read(|w, _| w.drawer_tab == motion::MOTION_TAB);
    d.check("motion: clicking the Motion tab opens it", on_tab, format!("tab {}", d.read(|w, _| w.drawer_tab)));
    let solved = d.until(30_000, |w, _| w.motion.result.is_some()).await;
    d.check("motion: the study solves off the main thread and the result arrives", solved, format!("error {:?}", d.read(|w, _| w.motion.error.clone())));
    let (frames, mob, resid, ms) = d.read(|w, _| {
        w.motion.result.as_ref().map(|r| (r.frames.len(), r.mobility, r.max_residual, r.solve_ms)).unwrap_or((0, 99, 1.0, 0.0))
    });
    d.check("motion: 25 frames, mobility 1, loops close to 1e-6", frames == 25 && mob == 1 && resid < 1e-6, format!("{frames} frames, mobility {mob}, residual {resid:.1e}, {ms:.1} ms"));
    d.sleep(400).await;
    d.shot("81-motion-tab").await;

    let piston = d.read(|w, _| w.snap.parts.iter().position(|p| p.name.contains("piston")));
    let piston = piston.unwrap_or(0);
    let dz = |d: &Drv| d.read(|w, cx| w.viewport.read(cx).part_transform(piston).w_axis.z as f64);
    let (r_crank, l_rod) = (num_of(d.param("crank_r")), num_of(d.param("rod_len")));
    let tick = |d: &Drv, f: usize| d.act(move |w, _, cx| w.motion_set_time(f as f64 / 24.0, cx));

    // Scrub: real drag on the scrub bar to 0, a quarter and a half of the study.
    let b = d.read(|w, _| w.motion.scrub.get());
    let (x0, y0, wd) = (f32::from(b.left()), f32::from(b.top()) + f32::from(b.size.height) / 2., f32::from(b.size.width));
    let mut poses = vec![];
    for (i, f) in [0.0f32, 0.25, 0.75].into_iter().enumerate() {
        let at = (x0 + wd * f.max(0.002), y0);
        d.mv(at, false).await;
        d.down(at, MouseButton::Left, NONE).await;
        d.up(at, MouseButton::Left, NONE).await;
        d.sleep(250).await;
        let (fr, z) = (d.read(|w, _| w.motion.frame), dz(d));
        poses.push((fr, z));
        d.shot(&format!("82-motion-scrub-{i}")).await;
    }
    d.check(
        "motion: scrubbing to 0, 1/4 and 3/4 puts the piston at three different heights",
        (poses[0].1 - poses[1].1).abs() > 2.0 && (poses[1].1 - poses[2].1).abs() > 2.0 && (poses[0].1 - poses[2].1).abs() > 2.0,
        format!("frames/dz {poses:?}"),
    );
    // The pushed transform follows the slider-crank formula at the same crank angle.
    let mut worst: f64 = 0.0;
    for f in [0usize, 3, 6, 12, 18] {
        tick(d, f);
        d.sleep(120).await;
        let theta = std::f64::consts::TAU * f as f64 / 24.0;
        worst = worst.max((dz(d) - crank_piston_dz(r_crank, l_rod, theta)).abs());
    }
    d.check("motion: pushed piston transforms follow the slider-crank formula (0.01 model units)", worst < 0.01, format!("worst error {worst:.5}"));

    // Playback: no re-meshing, transforms keep arriving, loop skips the duplicate last frame.
    let (sets0, rev0, pushes0) = d.read(|w, cx| (w.viewport.read(cx).mesh_sets(), w.snap.revision, w.motion.pushes));
    d.click((MOTION_SPEED2_X, MOTION_ROW_Y)).await;
    let sp = d.read(|w, _| w.motion.speed);
    d.check("motion: the 2x speed pill sets the speed", (sp - 2.0).abs() < 1e-9, format!("speed {sp}"));
    d.click((MOTION_PLAY_X, MOTION_ROW_Y)).await;
    let pl = d.read(|w, _| w.motion.playing);
    d.check("motion: clicking Play starts playback", pl, format!("playing {pl}"));
    let mut seen = std::collections::BTreeSet::new();
    let mut zs = vec![];
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(1800) {
        seen.insert(d.read(|w, _| w.motion.frame));
        zs.push(dz(d));
        d.sleep(15).await;
        if t.elapsed() > Duration::from_millis(500) && zs.len() % 20 == 0 && !d.read(|w, _| w.motion.playing) {
            break;
        }
    }
    d.shot("83-motion-playing").await;
    let (sets1, rev1, pushes1, playing) = d.read(|w, cx| (w.viewport.read(cx).mesh_sets(), w.snap.revision, w.motion.pushes, w.motion.playing));
    let (zmin, zmax) = zs.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    d.check("motion: playback pushes transforms without re-meshing", sets1 == sets0 && rev1 == rev0 && pushes1 > pushes0 + 20 && playing, format!("mesh sets {sets0}->{sets1}, revision {rev0}->{rev1}, {} transform pushes", pushes1 - pushes0));
    d.check("motion: the piston travels during playback", zmax - zmin > 2.0 * r_crank * 0.9, format!("dz range {zmin:.2} .. {zmax:.2} (stroke {})", 2.0 * r_crank));
    d.check("motion: looping wraps and never shows the duplicate last frame", seen.contains(&0) && !seen.contains(&24) && seen.len() > 10, format!("{} frames seen, max {:?}", seen.len(), seen.iter().max()));
    d.click((MOTION_PLAY_X, MOTION_ROW_Y)).await;
    d.sleep(100).await;
    let still = (dz(d), { d.sleep(150).await; dz(d) });
    d.check("motion: pause holds the pose", (still.0 - still.1).abs() < 1e-9 && !d.read(|w, _| w.motion.playing), format!("{still:?}"));

    // Drag-to-pose: real drags on the main joint's slider.
    let main = d.read(|w, _| w.motion_mech().and_then(|m| m.joints.iter().position(|j| j.name == "main")));
    let main = main.unwrap_or(0);
    let drag_main = d.read(|w, _| w.motion_mech().map(|m| motion::draggable(m, w.motion_study().map(|s| &s.1))).unwrap_or_default());
    d.check("motion: the crank is draggable and the piston slider is not", drag_main.contains(&main) && drag_main.len() == 1, format!("{drag_main:?}"));
    let jb = d.read(|w, _| w.motion.joint_bars[main].get());
    let (jx, jy, jw) = (f32::from(jb.left()), f32::from(jb.top()) + f32::from(jb.size.height) / 2., f32::from(jb.size.width));
    let mut hand = vec![];
    for (i, f) in [0.5f32, 0.625, 0.75, 0.875, 0.75].into_iter().enumerate() {
        let at = (jx + jw * f, jy);
        let from = (jx + jw * 0.5, jy);
        d.mv(from, false).await;
        d.down(from, MouseButton::Left, NONE).await;
        d.mv(at, true).await;
        d.up(at, MouseButton::Left, NONE).await;
        let got = d.until(5000, |w, _| w.motion.pose_active && w.motion.hand.last().is_some_and(|h| (h.1 - (-std::f64::consts::PI + std::f64::consts::TAU * f as f64)).abs() < 1e-6) && w.motion.pose.as_ref().is_some_and(|p| (p.0.joint_values[main] - (-std::f64::consts::PI + std::f64::consts::TAU * f as f64)).abs() < 1e-6)).await;
        d.sleep(200).await;
        let theta = -std::f64::consts::PI + std::f64::consts::TAU * f as f64;
        hand.push((got, dz(d), crank_piston_dz(r_crank, l_rod, theta)));
        d.shot(&format!("84-motion-pose-{i}")).await;
    }
    let ok = hand.iter().all(|h| h.0 && (h.1 - h.2).abs() < 0.01);
    d.check("motion: dragging the crank slider poses the mechanism (matches the slider-crank formula)", ok, format!("{hand:?}"));
    d.check("motion: hand poses differ from each other", (hand[0].1 - hand[2].1).abs() > 2.0 && (hand[2].1 - hand[3].1).abs() > 0.5, format!("{:.2} {:.2} {:.2}", hand[0].1, hand[2].1, hand[3].1));
    // A pose that cannot be reached is refused and the last good pose stays.
    d.act(|w, _, cx| w.joint_pose(main, 0.3, cx));
    d.sleep(300).await;

    // Plot selector: effort of the driver.
    let nser = d.read(|w, _| w.motion_series().len());
    d.act(move |w, _, cx| {
        w.motion.series = nser.saturating_sub(1);
        cx.notify();
    });
    d.sleep(300).await;
    d.shot("85-motion-plot-effort").await;
    let eff = d.read(|w, _| w.motion.result.as_ref().map(|r| r.efforts.iter().map(|e| e.len()).sum::<usize>()).unwrap_or(0));
    d.check("motion: the study has driver efforts to plot", eff > 0 && nser >= 5, format!("{nser} series, {eff} effort samples"));
    d.act(|w, _, cx| {
        w.motion.series = 0;
        cx.notify();
    });

    // Section view: toggle with a real click on the viewport pill, then each axis.
    d.click_p("vp-section").await;
    let on = d.read(|w, cx| w.viewport.read(cx).section().on);
    d.check("section: the Section pill toggles the cut", on, format!("on={on}"));
    d.act(|w, _, cx| w.motion_set_time(0.25, cx));
    d.sleep(500).await;
    for (axis, name) in [(0usize, "x"), (1, "y"), (2, "z")] {
        d.act(move |w, _, cx| {
            w.viewport.update(cx, |v, cx| {
                let mut s = v.section();
                s.axis = axis;
                s.hatch = false;
                v.set_section(s, cx);
            })
        });
        d.sleep(700).await;
        let (plane, lo_hi, off) = d.read(|w, cx| {
            let v = w.viewport.read(cx);
            (v.requested_section(), v.section_range(), v.section_offset())
        });
        let want_n = {
            let mut n = [0.0f32; 3];
            n[axis] = 1.0;
            n
        };
        let good = plane.is_some_and(|p| p.normal.to_array() == want_n && (p.offset - off).abs() < 1e-4 && p.caps);
        d.check(&format!("section: {name} axis cut is requested at the middle of the model"), good && (off - (lo_hi.0 + lo_hi.1) / 2.).abs() < 1e-3, format!("{plane:?} range {lo_hi:?}"));
        d.shot(&format!("86-section-{name}")).await;
    }
    // Drag the slider live on the current axis (z) and see the plane follow, with motion still on.
    let sb = d.read(|w, cx| w.viewport.read(cx).section_slider_bounds());
    let (sx, sy, sw) = (f32::from(sb.left()), f32::from(sb.top()) + f32::from(sb.size.height) / 2., f32::from(sb.size.width));
    let from = (sx + sw * 0.5, sy);
    d.mv(from, false).await;
    d.down(from, MouseButton::Left, NONE).await;
    let mut offs = vec![];
    for f in [0.6f32, 0.7, 0.8] {
        d.mv((sx + sw * f, sy), true).await;
        d.sleep(250).await;
        offs.push(d.read(|w, cx| w.viewport.read(cx).requested_section().map(|p| p.offset)));
    }
    d.up((sx + sw * 0.8, sy), MouseButton::Left, NONE).await;
    d.shot("87-section-z-dragged").await;
    d.check("section: dragging the slider moves the plane live", offs.windows(2).all(|w| matches!((w[0], w[1]), (Some(a), Some(b)) if b > a)), format!("{offs:?}"));
    // Playing while cut: slow, so the frame sampled later differs and the screenshot is mid-cycle.
    d.act(|w, _, cx| {
        w.motion.speed = 0.5;
        w.motion_set_time(0.1, cx);
    });
    d.sleep(200).await;
    let pushes_before = d.read(|w, _| w.motion.pushes);
    d.act(|w, _, cx| w.motion_play(cx));
    let plane0 = d.read(|w, cx| w.viewport.read(cx).requested_section());
    d.sleep(300).await;
    let f_a = d.read(|w, _| w.motion.frame);
    let z_a = dz(d);
    d.sleep(500).await;
    let f_b = d.read(|w, _| w.motion.frame);
    let z_b = dz(d);
    d.shot("88-section-playing").await;
    let (plane1, pushes) = d.read(|w, cx| (w.viewport.read(cx).requested_section(), w.motion.pushes));
    d.check("section: the cut stays on during playback while the pose keeps changing", plane0.is_some() && plane0 == plane1 && pushes > pushes_before + 5 && f_a != f_b && (z_a - z_b).abs() > 0.5, format!("{plane1:?} frames {f_a}->{f_b} dz {z_a:.2}->{z_b:.2}, {} pushes", pushes - pushes_before));
    d.act(|w, _, cx| w.motion_pause(cx));
    // Hatch, flip and numeric field.
    d.act(|w, _, cx| {
        w.viewport.update(cx, |v, cx| {
            let mut s = v.section();
            s.axis = 1;
            s.hatch = true;
            s.flip = true;
            v.set_section(s, cx);
        })
    });
    d.sleep(700).await;
    d.shot("89-section-y-hatch-flip").await;
    let p = d.read(|w, cx| w.viewport.read(cx).requested_section());
    d.check("section: flip negates the plane and hatch is requested", p.is_some_and(|p| p.normal.y < 0.0 && p.hatch), format!("{p:?}"));
    d.act(|w, _, cx| {
        w.viewport.update(cx, |v, cx| v.set_section_offset(0.0, cx));
    });
    d.sleep(500).await;
    let p = d.read(|w, cx| w.viewport.read(cx).requested_section());
    d.check("section: the numeric offset applies", p.is_some_and(|p| p.offset.abs() < 1e-4), format!("{p:?}"));
    d.act(|w, _, cx| {
        w.viewport.update(cx, |v, cx| {
            let mut s = v.section();
            s.on = false;
            v.set_section(s, cx);
        })
    });
    d.sleep(300).await;

    // A param change re-meshes the definitions that changed and re-solves the study; the pose
    // follows the new geometry.
    d.act(|w, _, cx| w.motion_set_time(0.25, cx));
    let (sets_a, rev_a) = d.read(|w, cx| (w.viewport.read(cx).mesh_sets(), w.snap.revision));
    d.act(|w, _, cx| w.set_param("crank_r", Value::Num(25.0), cx));
    d.idle().await;
    let resolved = d.until(20_000, |w, _| w.motion.result.is_some() && w.motion.result_rev == w.snap.revision && w.snap.revision > rev_a).await;
    d.sleep(500).await;
    let (sets_b, r2) = d.read(|w, cx| (w.viewport.read(cx).mesh_sets(), w.motion.result.as_ref().map(|r| r.study.name.clone())));
    d.act(|w, _, cx| w.motion_set_time(0.25, cx));
    d.sleep(300).await;
    let z_new = dz(d);
    d.check("motion: a param change re-solves and re-poses on the new geometry", resolved && sets_b > sets_a && (z_new - crank_piston_dz(25.0, l_rod, std::f64::consts::FRAC_PI_2)).abs() < 0.01, format!("resolved {resolved} {r2:?}, mesh sets {sets_a}->{sets_b}, dz {z_new:.3} (want {:.3})", crank_piston_dz(25.0, l_rod, std::f64::consts::FRAC_PI_2)));
    d.shot("90-motion-param-changed").await;

    // A model without a mechanism clears the pose and says so in the tab.
    d.act(|w, _, _| w.open_path(PathBuf::from("examples/table.pmod")));
    d.idle().await;
    d.sleep(800).await;
    let (none, xf) = d.read(|w, cx| (w.snap.motions.is_empty() && w.motion.result.is_none(), w.viewport.read(cx).part_transform(0)));
    d.check("motion: a model without a mechanism has no study and no leftover pose", none && xf == pm_core::glam::Mat4::IDENTITY, format!("{none} {xf:?}"));
    d.shot("91-motion-tab-no-mechanism").await;
    // The Parts tree is capped, so Sketches and Parameters stay on screen.
    d.act(|w, _, cx| {
        w.drawer_tab = 0;
        cx.notify();
    });
    d.sleep(400).await;
    d.shot("92-parts-tree-capped-table").await;
}

/// A stand-in for the Messages API so the chat panel runs its real agent loop (HTTP, SSE, tool
/// calls into the engine) without a key: a user turn gets a `set_params` tool call, the tool result
/// gets a closing text.
fn start_fake_api() {
    use std::io::{BufRead, BufReader, Read};
    let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else {
        return;
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    // single-threaded at this point (before the app starts)
    unsafe {
        std::env::set_var("ANTHROPIC_API_KEY", "selftest-key");
        std::env::set_var("ANTHROPIC_BASE_URL", format!("http://127.0.0.1:{port}"));
    }
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let mut conn = conn;
            let mut rd = BufReader::new(conn.try_clone().expect("clone"));
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                if rd.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; len];
            let _ = rd.read_exact(&mut body);
            let req: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let last = req["messages"]
                .as_array()
                .and_then(|m| m.last())
                .cloned()
                .unwrap_or_default();
            let is_result = last["content"]
                .as_array()
                .is_some_and(|c| c.iter().any(|b| b["type"] == "tool_result"));
            let ev = |v: serde_json::Value| {
                format!(
                    "event: {}\ndata: {}\n\n",
                    v["type"].as_str().unwrap_or(""),
                    v
                )
            };
            let mut sse = ev(
                serde_json::json!({"type":"message_start","message":{"id":"msg_st","role":"assistant","content":[]}}),
            );
            if is_result {
                sse += &ev(
                    serde_json::json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                );
                for part in ["Set the ", "bolt count to 6."] {
                    sse += &ev(
                        serde_json::json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":part}}),
                    );
                }
                sse += &ev(serde_json::json!({"type":"content_block_stop","index":0}));
                sse += &ev(
                    serde_json::json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":6}}),
                );
            } else {
                sse += &ev(
                    serde_json::json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_st","name":"set_params","input":{}}}),
                );
                for part in ["{\"values\":", "{\"bolts\": 6}}"] {
                    sse += &ev(
                        serde_json::json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":part}}),
                    );
                }
                sse += &ev(serde_json::json!({"type":"content_block_stop","index":0}));
                sse += &ev(
                    serde_json::json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":9}}),
                );
            }
            sse += &ev(serde_json::json!({"type":"message_stop"}));
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                sse.len()
            );
            let _ = conn.write_all(head.as_bytes());
            let _ = conn.write_all(sse.as_bytes());
        }
    });
}
