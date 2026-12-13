//! Bridge between the UI thread and the shared `Engine`. All engine mutation happens on one
//! worker thread (rebuilds block and re-mesh); the UI only ever sees `Snapshot`s, so rendering never
//! waits on the engine lock. Changes made by other threads (MCP, chat agent) arrive through
//! `on_change`, which only queues a refresh and never touches the lock itself.
use pm_core::{Diagnostic, Material, Mechanism, MotionFrame, MotionStudy, Param, PartMesh, Value};
use pm_engine::{Engine, ExportFormat, MotionResult, SharedEngine, Summary};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

pub const NEW_MODEL: &str = "// New paramod model. Edit me, or ask the assistant.\nunit mm\n\nparam size = 40 [10..120] \"Cube size\"\nparam hole = 12 [2..30] \"Hole diameter\"\n\npart \"block\" = box(size, size, size, center = true) - cyl(d = hole, h = size * 2, center = true)\n";

pub fn lock(engine: &SharedEngine) -> MutexGuard<'_, Engine> {
    engine.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Debug)]
pub struct PartInfo {
    pub name: String,
    pub color: [f32; 4],
    #[allow(dead_code)]
    pub material: Material,
}

/// Everything the UI shows about the document, copied out of the engine after each change.
#[derive(Clone, Default)]
pub struct Snapshot {
    pub revision: u64,
    pub source: String,
    pub path: Option<PathBuf>,
    pub params: Vec<Param>,
    pub parts: Vec<PartInfo>,
    /// Line/col always filled (1-based).
    pub diagnostics: Vec<Diagnostic>,
    pub summary: Summary,
    pub meshes: Arc<Vec<PartMesh>>,
    pub drawings: Vec<String>,
    /// Every `let x = sketch { }` as an editable doc (empty when the source has none).
    pub sketches: Vec<pm_core::SketchDoc>,
    /// Mechanisms and `(mechanism, study)` pairs of the last good build (docs/motion.md).
    pub mechanisms: Arc<Vec<Mechanism>>,
    pub motions: Arc<Vec<(String, MotionStudy)>>,
}

/// A hand pose asked for by dragging a joint: joint values by name (radians for revolutes, model
/// units for sliders), solved from `guess` so the mechanism stays on its assembly branch.
#[derive(Clone, Debug)]
pub struct PoseRequest {
    pub mechanism: String,
    pub values: Vec<(String, f64)>,
    pub guess: Option<MotionFrame>,
}

#[derive(Debug)]
pub enum Request {
    /// Solve a study (cached by the engine per revision); answers `DocMsg::Motion`.
    RunMotion(String),
    /// Pose a mechanism by hand; answers `DocMsg::Pose`. Only the newest in a batch is solved.
    Pose(PoseRequest),
    SetSource(String),
    DrawingEdit(u64, pm_sheet::manual::Book),
    SetParam(String, Value),
    Open(PathBuf),
    New,
    /// A fresh untitled document holding this source (bundled examples).
    NewFrom(String),
    Save(Option<PathBuf>),
    Export(ExportFormat, PathBuf),
    /// Re-snapshot if the engine changed (sent by `on_change`).
    Refresh,
    /// Design tools. Each answers with `DocMsg::OpDone(key, ..)` so the UI can show the engine's
    /// refusal where the user acted.
    UpdateSketch(pm_core::SketchDoc),
    AddParam {
        name: String,
        value: Value,
        kind: pm_core::ParamKind,
        doc: String,
    },
    RenameParam(String, String),
    RemoveParam(String),
    /// The sheet drawings use when they have no `sheet` line.
    SetSheet(pm_core::SheetSize),
    /// Append source text (a new `let` or `part`).
    Append(String),
    /// Rewrite `part "name" = e` as `part "name" = (e) <op> <tool>` (join `+` or cut `-`).
    WrapPart {
        part: String,
        op: char,
        tool: String,
        /// The `let` the tool uses; the part moves below it when it was written above.
        needs: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

pub enum DocMsg {
    Snapshot(Box<Snapshot>),
    Busy(bool),
    Log(LogLevel, String),
    Saved(PathBuf, String),
    /// A design-tool request finished: its key and the engine's refusal, if any.
    OpDone(String, Option<String>),
    /// A study finished solving (or failed) for engine revision `rev`.
    Motion {
        rev: u64,
        study: String,
        result: Result<Arc<MotionResult>, String>,
    },
    /// A hand pose finished solving (or failed) for engine revision `rev`.
    Pose {
        rev: u64,
        result: Result<(MotionFrame, Vec<pm_core::glam::Mat4>), String>,
    },
}

pub struct DocWorker {
    tx: mpsc::Sender<Request>,
}

impl DocWorker {
    /// Start the worker. `out` receives snapshots and log lines for the UI.
    pub fn start(
        engine: SharedEngine,
        out: futures::channel::mpsc::UnboundedSender<DocMsg>,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Request>();
        let notify_tx = Mutex::new(tx.clone());
        let on_change: Arc<dyn Fn(u64) + Send + Sync> = Arc::new(move |_rev| {
            let _ = notify_tx
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .send(Request::Refresh);
        });
        {
            let f = on_change.clone();
            lock(&engine).set_on_change(move |r| f(r));
        }
        std::thread::Builder::new()
            .name("pm-doc".into())
            .spawn(move || worker(engine, rx, out, on_change))
            .expect("spawn doc worker");
        let w = Self { tx };
        w.send(Request::Refresh);
        w
    }

    pub fn send(&self, r: Request) {
        let _ = self.tx.send(r);
    }
}

fn worker(
    engine: SharedEngine,
    rx: mpsc::Receiver<Request>,
    out: futures::channel::mpsc::UnboundedSender<DocMsg>,
    on_change: Arc<dyn Fn(u64) + Send + Sync>,
) {
    let mut last_rev: Option<u64> = None;
    let mut last_path: Option<PathBuf> = None;
    let send = |m: DocMsg| {
        let _ = out.unbounded_send(m);
    };
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while let Ok(r) = rx.try_recv() {
            batch.push(r);
        }
        // Coalesce: the last SetSource wins over earlier edits; params keep their last value.
        let mut steps: Vec<Request> = vec![];
        for r in batch {
            match r {
                Request::SetSource(s) => {
                    steps.retain(|x| !matches!(x, Request::SetSource(_) | Request::SetParam(..)));
                    steps.push(Request::SetSource(s));
                }
                Request::SetParam(n, v) => {
                    steps.retain(|x| !matches!(x, Request::SetParam(m, _) if *m == n));
                    steps.push(Request::SetParam(n, v));
                }
                Request::Refresh => {
                    if !steps.iter().any(|x| matches!(x, Request::Refresh)) {
                        steps.push(Request::Refresh);
                    }
                }
                Request::Pose(p) => {
                    steps.retain(|x| !matches!(x, Request::Pose(_)));
                    steps.push(Request::Pose(p));
                }
                Request::RunMotion(n) => {
                    steps.retain(|x| !matches!(x, Request::RunMotion(m) if *m == n));
                    steps.push(Request::RunMotion(n));
                }
                other => steps.push(other),
            }
        }
        let rebuilds = steps.iter().any(|x| {
            matches!(
                x,
                Request::SetSource(_)
                    | Request::DrawingEdit(..)
                    | Request::SetParam(..)
                    | Request::Open(_)
                    | Request::New
                    | Request::NewFrom(_)
                    | Request::UpdateSketch(_)
                    | Request::AddParam { .. }
                    | Request::RenameParam(..)
                    | Request::RemoveParam(_)
                    | Request::Append(_)
                    | Request::WrapPart { .. }
            )
        });
        if rebuilds {
            send(DocMsg::Busy(true));
        }
        let t0 = Instant::now();
        let mut force = false;
        for step in steps {
            let res = catch_unwind(AssertUnwindSafe(|| -> anyhow::Result<Option<DocMsg>> {
                match step {
                    Request::DrawingEdit(rev, book) => {
                        let mut g = lock(&engine);
                        anyhow::ensure!(g.revision() == rev, "Drawing changed during edit. Please retry.");
                        let source = pm_sheet::manual::write(g.source(), &book)?;
                        g.set_source(source);
                        Ok(None)
                    }
                    Request::SetSource(s) => {
                        lock(&engine).set_source(s);
                        Ok(None)
                    }
                    Request::SetParam(n, v) => {
                        lock(&engine).set_param(&n, v)?;
                        Ok(None)
                    }
                    Request::Open(p) => {
                        let mut e = Engine::open(&p)?;
                        e.set_default_sheet(lock(&engine).default_sheet());
                        let f = on_change.clone();
                        e.set_on_change(move |r| f(r));
                        *lock(&engine) = e;
                        Ok(Some(DocMsg::Log(
                            LogLevel::Info,
                            format!("Opened {}", p.display()),
                        )))
                    }
                    Request::New => {
                        let mut e = Engine::new();
                        e.set_default_sheet(lock(&engine).default_sheet());
                        let f = on_change.clone();
                        e.set_on_change(move |r| f(r));
                        e.set_source(NEW_MODEL);
                        *lock(&engine) = e;
                        Ok(None)
                    }
                    Request::NewFrom(src) => {
                        let mut e = Engine::new();
                        e.set_default_sheet(lock(&engine).default_sheet());
                        let f = on_change.clone();
                        e.set_on_change(move |r| f(r));
                        e.set_source(src);
                        *lock(&engine) = e;
                        Ok(None)
                    }
                    Request::Save(p) => {
                        let mut g = lock(&engine);
                        g.save(p.as_deref())?;
                        let path = g.path().map(|p| p.to_path_buf()).unwrap_or_default();
                        Ok(Some(DocMsg::Saved(path, g.source().to_string())))
                    }
                    Request::Export(fmt, p) => {
                        let t = Instant::now();
                        let files = lock(&engine).export_to(fmt, None, &p)?;
                        let names: Vec<String> =
                            files.iter().map(|f| f.display().to_string()).collect();
                        Ok(Some(DocMsg::Log(
                            LogLevel::Info,
                            format!(
                                "Exported {:?} in {} ms: {}",
                                fmt,
                                t.elapsed().as_millis(),
                                names.join(", ")
                            ),
                        )))
                    }
                    Request::Refresh => Ok(None),
                    Request::RunMotion(study) => {
                        let g = lock(&engine);
                        let result = g.run_motion(&study).map_err(|e| format!("{e:#}"));
                        Ok(Some(DocMsg::Motion { rev: g.revision(), study, result }))
                    }
                    Request::Pose(p) => {
                        let g = lock(&engine);
                        let vals: Vec<(&str, f64)> = p.values.iter().map(|(n, v)| (n.as_str(), *v)).collect();
                        let result = g
                            .pose_from(&p.mechanism, &vals, p.guess.as_ref())
                            .map(|r| (r.frame, r.part_transforms))
                            .map_err(|e| format!("{e:#}"));
                        Ok(Some(DocMsg::Pose { rev: g.revision(), result }))
                    }
                    Request::SetSheet(z) => {
                        lock(&engine).set_default_sheet(z);
                        Ok(None)
                    }
                    Request::UpdateSketch(d) => {
                        let r = lock(&engine).update_sketch(&d);
                        Ok(Some(done("sketch", r)))
                    }
                    Request::AddParam {
                        name,
                        value,
                        kind,
                        doc,
                    } => {
                        let r = lock(&engine).add_param(&name, &value, &kind, &doc);
                        Ok(Some(done("add-param", r)))
                    }
                    Request::RenameParam(a, b) => {
                        let r = lock(&engine).rename_param(&a, &b);
                        Ok(Some(done(&format!("param:{a}"), r)))
                    }
                    Request::RemoveParam(n) => {
                        let r = lock(&engine).remove_param(&n);
                        Ok(Some(done(&format!("param:{n}"), r)))
                    }
                    Request::Append(code) => {
                        lock(&engine).append_code(&code);
                        Ok(None)
                    }
                    Request::WrapPart { part, op, tool, needs } => {
                        let mut g = lock(&engine);
                        let r = wrap_part(g.source(), &part, op, &tool, &needs).map(|s| g.set_source(s));
                        Ok(Some(done("wrap", r.map_err(anyhow::Error::msg))))
                    }
                }
            }));
            match res {
                Ok(Ok(Some(m))) => {
                    if matches!(m, DocMsg::Saved(..) | DocMsg::Log(..) | DocMsg::OpDone(..)) {
                        force = true;
                    }
                    send(m)
                }
                Ok(Ok(None)) => {}
                Ok(Err(e)) => send(DocMsg::Log(LogLevel::Error, format!("{e:#}"))),
                Err(p) => send(DocMsg::Log(
                    LogLevel::Error,
                    format!("internal error: {}", panic_text(&p)),
                )),
            }
        }
        // Snapshot when something changed.
        let snap = {
            let g = lock(&engine);
            let changed = Some(g.revision()) != last_rev
                || g.path().map(|p| p.to_path_buf()) != last_path
                || force;
            changed.then(|| take_snapshot(&g))
        };
        if let Some(s) = snap {
            if rebuilds {
                send(DocMsg::Log(
                    LogLevel::Info,
                    format!(
                        "Rebuilt rev {} in {} ms: {} parts, {} errors, {} warnings",
                        s.revision,
                        t0.elapsed().as_millis(),
                        s.parts.len(),
                        s.summary.errors.max(count(&s, true)),
                        s.summary.warnings.max(count(&s, false))
                    ),
                ));
            }
            last_rev = Some(s.revision);
            last_path = s.path.clone();
            send(DocMsg::Snapshot(Box::new(s)));
        }
        if rebuilds {
            send(DocMsg::Busy(false));
        }
    }
}

fn done(key: &str, r: anyhow::Result<()>) -> DocMsg {
    DocMsg::OpDone(key.to_string(), r.err().map(|e| format!("{e:#}")))
}

/// Turn `part "name" = e` into `part "name" = (e) op tool`: the statement runs from the `=` to the
/// next line that starts a new top-level statement (or the end of the text, minus trailing blank
/// and comment lines).
pub fn wrap_part(src: &str, part: &str, op: char, tool: &str, needs: &str) -> Result<String, String> {
    const STARTS: [&str; 12] = [
        "part", "let", "param", "drawing", "assembly", "unit", "import", "fn", "comp", "asm",
        "sketch", "//",
    ];
    let mut off = 0usize;
    let mut found: Option<(usize, usize, usize)> = None; // (line start, expression start, end of the statement's lines)
    let lines: Vec<&str> = src.split_inclusive('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim_start();
        if l.len() == t.len() && t.starts_with("part") {
            let rest = t["part".len()..].trim_start();
            if let Some(r) = rest.strip_prefix('"')
                && let Some(end) = r.find('"')
                && &r[..end] == part
                && let Some(eq) = r[end + 1..].trim_start().strip_prefix('=')
            {
                let expr_off = off + (l.len() - eq.len());
                // Extent: following lines until a new statement at column 0.
                let mut j = i + 1;
                while j < lines.len() {
                    let n = lines[j];
                    let starts = n.len() == n.trim_start().len()
                        && STARTS.iter().any(|k| n.starts_with(k));
                    if starts {
                        break;
                    }
                    j += 1;
                }
                // Drop trailing blank / comment lines from the statement.
                while j > i + 1 {
                    let n = lines[j - 1].trim();
                    if n.is_empty() || n.starts_with("//") {
                        j -= 1;
                    } else {
                        break;
                    }
                }
                let end: usize = lines[..j].iter().map(|l| l.len()).sum();
                found = Some((off, expr_off, end));
                break;
            }
        }
        off += l.len();
        i += 1;
    }
    let Some((ls, a, b)) = found else {
        return Err(format!("no part named \"{part}\" at the top level of the source"));
    };
    let body = src[a..b].trim_end_matches(['\n', '\r', ' ', '\t']);
    let last = body.rsplit('\n').next().unwrap_or("");
    let close = if last.contains("//") { "\n)" } else { ")" };
    let stmt = format!(
        "{} ({}{close} {op} ({tool})",
        &src[ls..a],
        body.trim_start()
    );
    // The tool uses a `let` written further down: move the statement below it (to the end).
    let needs_at = src.lines().scan(0usize, |o, l| {
        let at = *o;
        *o += l.len() + 1;
        Some((at, l))
    }).find(|(_, l)| {
        l.strip_prefix("let ").is_some_and(|r| r.trim_start().starts_with(needs) && !r.trim_start()[needs.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    }).map(|(at, _)| at);
    let mut out = String::with_capacity(src.len() + tool.len() + 16);
    if needs_at.is_some_and(|n| n > ls) {
        out.push_str(&src[..ls]);
        out.push_str(src[b..].trim_start_matches('\n'));
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
        out.push_str(&stmt);
        out.push_str(&src[a + body.len()..b]);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    } else {
        out.push_str(&src[..ls]);
        out.push_str(&stmt);
        out.push_str(&src[a + body.len()..]);
    }
    Ok(out)
}

fn count(s: &Snapshot, errors: bool) -> usize {
    s.diagnostics
        .iter()
        .filter(|d| {
            (d.severity == pm_core::Severity::Error) == errors
                && d.severity != pm_core::Severity::Info
        })
        .count()
}

fn panic_text(p: &Box<dyn std::any::Any + Send>) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

fn take_snapshot(e: &Engine) -> Snapshot {
    let source = e.source().to_string();
    let diagnostics = e
        .diagnostics()
        .iter()
        .cloned()
        .map(|mut d| {
            if d.line == 0 {
                let (l, c) = line_col(&source, d.span.start);
                d.line = l;
                d.col = c;
            }
            d
        })
        .collect();
    let scene = e.scene();
    let summary = catch_unwind(AssertUnwindSafe(|| e.summary())).unwrap_or_default();
    let mut drawings: Vec<String> = scene.drawings.iter().map(|d| d.name.clone()).collect();
    if drawings.is_empty() {
        drawings = summary.drawings.clone();
    }
    Snapshot {
        revision: e.revision(),
        source,
        path: e.path().map(|p| p.to_path_buf()),
        params: e.params().to_vec(),
        parts: scene
            .parts
            .iter()
            .map(|p| PartInfo {
                name: p.name.clone(),
                color: p.color,
                material: p.material,
            })
            .collect(),
        diagnostics,
        summary,
        meshes: Arc::new(e.meshes().to_vec()),
        drawings,
        sketches: catch_unwind(AssertUnwindSafe(|| e.sketches())).unwrap_or_default(),
        mechanisms: Arc::new(e.mechanisms().to_vec()),
        motions: Arc::new(e.motions().to_vec()),
    }
}

/// 1-based line and column of a byte offset.
pub fn line_col(src: &str, off: usize) -> (u32, u32) {
    let off = off.min(src.len());
    let before = &src.as_bytes()[..off];
    let line = before.iter().filter(|b| **b == b'\n').count() + 1;
    let ls = before
        .iter()
        .rposition(|b| *b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let col = String::from_utf8_lossy(&before[ls..]).chars().count() + 1;
    (line as u32, col as u32)
}

pub fn format_ext(f: ExportFormat) -> &'static str {
    match f {
        ExportFormat::Step => "step",
        ExportFormat::Stl => "stl",
        ExportFormat::Pdf => "pdf",
        ExportFormat::Svg => "svg",
        ExportFormat::Png => "png",
    }
}

#[cfg(test)]
mod tests {
    use super::wrap_part;

    #[test]
    fn wraps_a_part_statement() {
        let src = "param a = 1\npart \"block\" = box(1, 2, 3)\n  |> color(\"red\") // keep\n\n// next\nlet z = 2\n";
        let out = wrap_part(src, "block", '+', "s |> extrude(a)", "s").unwrap();
        assert_eq!(
            out,
            "param a = 1\npart \"block\" = (box(1, 2, 3)\n  |> color(\"red\") // keep\n) + (s |> extrude(a))\n\n// next\nlet z = 2\n"
        );
        let out = wrap_part("part \"b\" = box(1,1,1)", "b", '-', "t", "t").unwrap();
        assert_eq!(out, "part \"b\" = (box(1,1,1)) - (t)");
        let moved = "param a = 1\npart \"b\" = box(1, 1, 1)\n  |> color(\"red\")\nlet s = sketch { }\n\ndrawing \"d\" { }\n";
        let out = wrap_part(moved, "b", '+', "s |> extrude(a)", "s").unwrap();
        assert_eq!(
            out,
            "param a = 1\nlet s = sketch { }\n\ndrawing \"d\" { }\n\npart \"b\" = (box(1, 1, 1)\n  |> color(\"red\")) + (s |> extrude(a))\n"
        );
        assert!(wrap_part(src, "nope", '+', "t", "t").is_err());
    }
}
