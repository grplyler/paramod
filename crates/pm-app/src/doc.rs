//! Bridge between the UI thread and the shared `Engine`. All engine mutation happens on one
//! worker thread (rebuilds block and re-mesh); the UI only ever sees `Snapshot`s, so rendering never
//! waits on the engine lock. Changes made by other threads (MCP, chat agent) arrive through
//! `on_change`, which only queues a refresh and never touches the lock itself.
use pm_core::{Diagnostic, Material, Param, PartMesh, Value};
use pm_engine::{Engine, ExportFormat, SharedEngine, Summary};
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
}

#[derive(Debug)]
pub enum Request {
    SetSource(String),
    SetParam(String, Value),
    Open(PathBuf),
    New,
    /// A fresh untitled document holding this source (bundled examples).
    NewFrom(String),
    Save(Option<PathBuf>),
    Export(ExportFormat, PathBuf),
    /// Re-snapshot if the engine changed (sent by `on_change`).
    Refresh,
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
                other => steps.push(other),
            }
        }
        let rebuilds = steps.iter().any(|x| {
            matches!(
                x,
                Request::SetSource(_)
                    | Request::SetParam(..)
                    | Request::Open(_)
                    | Request::New
                    | Request::NewFrom(_)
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
                        let f = on_change.clone();
                        e.set_on_change(move |r| f(r));
                        e.set_source(NEW_MODEL);
                        *lock(&engine) = e;
                        Ok(None)
                    }
                    Request::NewFrom(src) => {
                        let mut e = Engine::new();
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
                }
            }));
            match res {
                Ok(Ok(Some(m))) => {
                    if matches!(m, DocMsg::Saved(..) | DocMsg::Log(..)) {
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
