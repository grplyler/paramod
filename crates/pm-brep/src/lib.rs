//! Exact B-rep path (truck) and STEP export. CONTRACT (T0): signatures fixed, bodies owned by the
//! B-rep thread.
use pm_core::{Mesh, Part, Shape, Unit};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

mod build;
mod mesh;
mod step;

/// Default wall-clock cap on one `build` (truck booleans can be very slow on hard inputs).
const DEFAULT_TIMEOUT_SECS: f64 = 60.0;

/// The cap on one `build`: `PARAMOD_BREP_TIMEOUT` seconds (a positive number), else 60.
pub fn build_timeout() -> Duration {
    let secs = std::env::var("PARAMOD_BREP_TIMEOUT")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(DEFAULT_TIMEOUT_SECS);
    Duration::from_secs_f64(secs.min(86_400.0))
}

fn panic_msg(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| e.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

/// Context for a failed operation, independent of the current source revision.
#[derive(Debug)]
pub struct FailedOperand {
    pub key: String,
    pub operation: &'static str,
    pub index: usize,
}

impl std::fmt::Display for FailedOperand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hint = match self.operation {
            "difference" => "extend cutters past both faces or use hole() for a through cut",
            "union" => "avoid touching or coplanar faces, or extrude one combined outline",
            _ => "check that both operands overlap by a nonzero volume",
        };
        write!(f, "{} operand {} ({hint})", self.operation, self.index)
    }
}

/// Opaque exact solid.
pub struct Brep(pub(crate) Box<dyn std::any::Any + Send + Sync>);

/// Build an exact solid. Errors (never panics) when the tree `needs_sdf()` or a boolean fails;
/// callers then fall back to the SDF mesher.
pub fn build(shape: &Shape) -> anyhow::Result<Brep> {
    if shape.needs_sdf() {
        anyhow::bail!("shape uses an SDF-only feature (fillet, shell, offset, blend, thread, twist or taper)");
    }
    // Run on a worker thread so a slow or looping boolean cannot hang the caller; a timed-out
    // worker is abandoned and its result dropped.
    let shape = shape.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("pm-brep-build".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = catch_unwind(AssertUnwindSafe(|| build::build_bodies(&shape)))
                .unwrap_or_else(|e| Err(anyhow::anyhow!("B-rep kernel panicked: {}", panic_msg(&*e))));
            let _ = tx.send(r);
        })?;
    match rx.recv_timeout(build_timeout()) {
        Ok(r) => Ok(Brep(Box::new(r?))),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => anyhow::bail!("B-rep build timed out after {:.0} s (PARAMOD_BREP_TIMEOUT sets the limit)", build_timeout().as_secs_f64()),
        Err(_) => anyhow::bail!("B-rep build thread died"),
    }
}

/// The exact solid moved by `xf` (no boolean is redone, so it is cheap). `None` when the transform is
/// degenerate or the kernel panics. Used to export a placed instance of an already built definition.
pub fn place(brep: &Brep, xf: &glam::DAffine3) -> Option<Brep> {
    let bodies = brep.0.downcast_ref::<Vec<build::Body>>()?;
    let moved = catch_unwind(AssertUnwindSafe(|| {
        bodies.iter().map(|b| build::place_body(b, xf)).collect::<anyhow::Result<Vec<_>>>()
    }))
    .ok()?
    .ok()?;
    Some(Brep(Box::new(moved)))
}

/// Tessellate to `tolerance` (model units). `Mesh::edges` holds the B-rep edges.
pub fn tessellate(brep: &Brep, tolerance: f64) -> Mesh {
    let Some(bodies) = brep.0.downcast_ref::<Vec<build::Body>>() else { return Mesh::default() };
    catch_unwind(AssertUnwindSafe(|| mesh::tessellate_bodies(bodies, tolerance))).unwrap_or_default()
}

/// One part to export: exact when `brep` is `Some`, else the mesh is written as a faceted B-rep.
pub struct StepPart<'a> {
    pub part: &'a Part,
    pub brep: Option<&'a Brep>,
    pub mesh: &'a Mesh,
}

/// Write an AP214/AP242 STEP file with one named, coloured solid per part.
pub fn write_step(parts: &[StepPart<'_>], unit: Unit) -> anyhow::Result<String> {
    match catch_unwind(AssertUnwindSafe(|| step::write(parts, unit))) {
        Ok(r) => r,
        Err(e) => anyhow::bail!("STEP export panicked: {}", panic_msg(&*e)),
    }
}
