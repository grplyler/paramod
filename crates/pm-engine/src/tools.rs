//! The one tool registry AI agents use. pm-mcp exposes it over MCP, pm-ai gives it to the chat
//! agent, so both always have the same abilities. CONTRACT (T0): signatures fixed. Tool list and
//! schemas: docs/engine.md.
use crate::{Engine, ExportFormat, SharedEngine, ViewPreset};
use pm_core::{Diagnostic, ParamKind, Severity, Value};
use serde_json::{Value as Json, json};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema of the arguments object.
    pub input_schema: Json,
    /// True when the tool changes the model.
    pub mutates: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ToolOutput {
    pub text: String,
    /// PNG bytes for tools that return a picture (render_view).
    pub image_png: Option<Vec<u8>>,
    pub is_error: bool,
}

impl ToolOutput {
    fn ok(text: impl Into<String>) -> Self {
        Self { text: text.into(), image_png: None, is_error: false }
    }
    fn err(text: impl Into<String>) -> Self {
        Self { text: text.into(), image_png: None, is_error: true }
    }
}

const VIEWS: [&str; 7] = ["front", "back", "left", "right", "top", "bottom", "iso"];

pub fn list() -> Vec<ToolSpec> {
    let none = || json!({"type": "object", "properties": {}});
    vec![
        ToolSpec { name: "lang_reference", description: "The Pmod modelling language reference. Read it before writing or editing a model.", input_schema: none(), mutates: false },
        ToolSpec { name: "get_source", description: "The current model source with line numbers, plus current diagnostics (errors and warnings with line:col).", input_schema: none(), mutates: false },
        ToolSpec {
            name: "set_source",
            description: "Replace the whole model source, rebuild, and return diagnostics and a model summary. If the source has errors the viewport keeps the last good geometry.",
            input_schema: json!({"type": "object", "properties": {"source": {"type": "string", "description": "Complete Pmod source text"}}, "required": ["source"]}),
            mutates: true,
        },
        ToolSpec {
            name: "edit_source",
            description: "Exact string replace in the source, then rebuild. `old` must match exactly once unless `all` is true. Prefer this over set_source for small changes.",
            input_schema: json!({"type": "object", "properties": {
                "old": {"type": "string", "description": "Exact text to find (whitespace-sensitive, without line numbers)"},
                "new": {"type": "string", "description": "Replacement text"},
                "all": {"type": "boolean", "description": "Replace every occurrence"}}, "required": ["old", "new"]}),
            mutates: true,
        },
        ToolSpec { name: "list_params", description: "The model's user-tweakable params: name, value, kind, range, doc.", input_schema: none(), mutates: false },
        ToolSpec {
            name: "set_params",
            description: "Change param values (rewrites the literals in the source) and rebuild. Numbers for number params, booleans for toggles, strings for choices/text.",
            input_schema: json!({"type": "object", "properties": {"values": {"type": "object", "description": "Map of param name to new value", "additionalProperties": {"type": ["number", "boolean", "string"]}}}, "required": ["values"]}),
            mutates: true,
        },
        ToolSpec { name: "describe_model", description: "Summary JSON of the built model: unit, bounds, parts (path, def, backend brep/sdf, size, volume), drawings, error counts; for models with assemblies also the assembly tree with the part index of each instance.", input_schema: none(), mutates: false },
        ToolSpec { name: "list_sketches", description: "Every `let x = sketch { }` in the model as an editable JSON document: plane, points, entities, constraints (with their expressions and evaluated values) and the solver result (dof, converged, closed, message).", input_schema: none(), mutates: false },
        ToolSpec {
            name: "render_view",
            description: "Shaded PNG of the model from a preset view, to check the geometry visually.",
            input_schema: json!({"type": "object", "properties": {
                "view": {"type": "string", "enum": VIEWS, "description": "Default iso"},
                "width": {"type": "integer", "minimum": 64, "maximum": 2048, "description": "Default 960"},
                "height": {"type": "integer", "minimum": 64, "maximum": 2048, "description": "Default 720"}}}),
            mutates: false,
        },
        ToolSpec {
            name: "render_drawing",
            description: "PNG of a drawing sheet so you can check layout and dimensions. Models without a `drawing` block get a default sheet named `default`.",
            input_schema: json!({"type": "object", "properties": {
                "drawing": {"type": "string", "description": "Drawing name (default: the first one)"},
                "sheet": {"type": "integer", "minimum": 1, "description": "1-based sheet within the drawing (default 1)"},
                "sheet_size": {"type": "string", "enum": SHEET_SIZES, "description": "Paper size for drawings with no `sheet` line (default: the engine's default, Letter)"},
                "width": {"type": "integer", "minimum": 200, "maximum": 4000, "description": "Pixel width (default 1600)"}}}),
            mutates: false,
        },
        ToolSpec {
            name: "export",
            description: "Write the model to a file: step, stl, pdf (all drawings), svg (one file per sheet) or png (shaded iso render).",
            input_schema: json!({"type": "object", "properties": {
                "format": {"type": "string", "enum": ["step", "stl", "pdf", "svg", "png"]},
                "path": {"type": "string", "description": "Output file path"},
                "drawing": {"type": "string", "description": "Limit pdf/svg to one drawing"},
                "sheet_size": {"type": "string", "enum": SHEET_SIZES, "description": "Paper size for drawings with no `sheet` line (default: the engine's default, Letter)"}}, "required": ["format", "path"]}),
            mutates: false,
        },
        ToolSpec { name: "list_examples", description: "Names of the bundled example models.", input_schema: none(), mutates: false },
        ToolSpec {
            name: "get_example",
            description: "Source of a bundled example model, for reference or as a starting point.",
            input_schema: json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}),
            mutates: false,
        },
    ]
}

const SHEET_SIZES: [&str; 8] = ["Letter", "Tabloid", "A4", "A3", "A2", "A1", "ArchC", "ArchD"];

fn sheet_size_arg(args: &Json) -> Result<Option<pm_core::SheetSize>, String> {
    match args.get("sheet_size").and_then(Json::as_str) {
        None => Ok(None),
        Some(s) => pm_core::SheetSize::parse(s).map(Some).ok_or_else(|| format!("unknown sheet_size `{s}`; use {}", SHEET_SIZES.join(", "))),
    }
}

fn lock(engine: &SharedEngine) -> std::sync::MutexGuard<'_, Engine> {
    engine.lock().unwrap_or_else(|e| e.into_inner())
}

fn diag_lines(diags: &[Diagnostic]) -> String {
    diags
        .iter()
        .map(|d| {
            let sev = match d.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Info => "info",
            };
            if d.line > 0 { format!("{sev} {}:{}: {}", d.line, d.col, d.message) } else { format!("{sev}: {}", d.message) }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn numbered(src: &str) -> String {
    let w = src.lines().count().max(1).to_string().len();
    src.lines().enumerate().map(|(i, l)| format!("{:>w$} | {l}", i + 1)).collect::<Vec<_>>().join("\n")
}

/// Diagnostics + summary after a rebuild.
fn after_rebuild(e: &Engine) -> ToolOutput {
    let d = diag_lines(e.diagnostics());
    let s = e.summary();
    let mut text = String::new();
    if d.is_empty() {
        text.push_str("No diagnostics.\n");
    } else {
        text.push_str(&d);
        text.push('\n');
    }
    if s.errors > 0 {
        text.push_str("The source has errors; the viewport keeps the last good geometry. Fix them with edit_source.\n");
    }
    text.push_str(&serde_json::to_string_pretty(&s).unwrap_or_default());
    ToolOutput { text, image_png: None, is_error: s.errors > 0 }
}

fn str_arg<'a>(args: &'a Json, key: &str) -> Result<&'a str, String> {
    args.get(key).and_then(Json::as_str).ok_or_else(|| format!("missing or non-string argument `{key}`"))
}

fn dim_arg(args: &Json, key: &str, default: u32, lo: u32, hi: u32) -> u32 {
    args.get(key).and_then(Json::as_f64).map(|v| (v as u32).clamp(lo, hi)).unwrap_or(default)
}

fn parse_view(s: &str) -> Result<ViewPreset, String> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "front" => ViewPreset::Front,
        "back" => ViewPreset::Back,
        "left" => ViewPreset::Left,
        "right" => ViewPreset::Right,
        "top" => ViewPreset::Top,
        "bottom" => ViewPreset::Bottom,
        "iso" => ViewPreset::Iso,
        o => return Err(format!("unknown view `{o}`; use one of {}", VIEWS.join(", "))),
    })
}

fn param_json(p: &pm_core::Param) -> Json {
    let (kind, extra) = match &p.kind {
        ParamKind::Number { min, max, step } => ("number", json!({"min": min, "max": max, "step": step})),
        ParamKind::Bool => ("bool", json!({})),
        ParamKind::Choice(c) => ("choice", json!({"choices": c})),
        ParamKind::Text => ("text", json!({})),
    };
    let mut o = json!({"name": p.name, "value": p.value, "kind": kind, "doc": p.doc});
    if let (Some(o), Some(x)) = (o.as_object_mut(), extra.as_object()) {
        o.extend(x.clone());
    }
    o
}

/// Indented tree text; empty when the model has no assembly.
fn tree_text(nodes: &[crate::TreeNode]) -> String {
    fn walk(nodes: &[crate::TreeNode], depth: usize, out: &mut String) {
        for n in nodes {
            let pad = "  ".repeat(depth);
            match (n.kind, n.part) {
                (crate::NodeKind::Instance, Some(i)) => out.push_str(&format!("{pad}{}: #{i}, {}\n", n.name, n.def)),
                _ => {
                    out.push_str(&format!("{pad}{}/\n", n.name));
                    walk(&n.children, depth + 1, out);
                }
            }
        }
    }
    if !nodes.iter().any(|n| n.kind == crate::NodeKind::Assembly) {
        return String::new();
    }
    let mut out = String::new();
    walk(nodes, 0, &mut out);
    out
}

fn run(engine: &SharedEngine, name: &str, args: &Json) -> Result<ToolOutput, String> {
    match name {
        "lang_reference" => Ok(ToolOutput::ok(pm_lang::REFERENCE)),
        "get_source" => {
            let e = lock(engine);
            let d = diag_lines(e.diagnostics());
            let src = e.source();
            let body = if src.is_empty() { "(empty source)".to_string() } else { numbered(src) };
            Ok(ToolOutput::ok(format!("{body}\n\n--- diagnostics ---\n{}", if d.is_empty() { "none".into() } else { d })))
        }
        "set_source" => {
            let src = str_arg(args, "source")?;
            let mut e = lock(engine);
            e.set_source(src);
            Ok(after_rebuild(&e))
        }
        "edit_source" => {
            let old = str_arg(args, "old")?;
            let new = str_arg(args, "new")?;
            let all = args.get("all").and_then(Json::as_bool).unwrap_or(false);
            if old.is_empty() {
                return Err("`old` must not be empty".into());
            }
            let mut e = lock(engine);
            let n = e.source().matches(old).count();
            if n == 0 {
                return Err("`old` was not found in the source. Copy it exactly from get_source (without the line-number prefix, same whitespace).".into());
            }
            if n > 1 && !all {
                return Err(format!("`old` matches {n} places; add surrounding context so it matches once, or pass all=true"));
            }
            let src = if all { e.source().replace(old, new) } else { e.source().replacen(old, new, 1) };
            e.set_source(src);
            Ok(after_rebuild(&e))
        }
        "list_params" => {
            let e = lock(engine);
            if e.params().is_empty() {
                return Ok(ToolOutput::ok("The model has no params. Declare them with `param name = value` (see lang_reference)."));
            }
            Ok(ToolOutput::ok(serde_json::to_string_pretty(&e.params().iter().map(param_json).collect::<Vec<_>>()).unwrap_or_default()))
        }
        "set_params" => {
            let values = args.get("values").and_then(Json::as_object).ok_or("missing object argument `values` (param name -> value)")?;
            let mut e = lock(engine);
            let known: Vec<String> = e.params().iter().map(|p| p.name.clone()).collect();
            let mut src = e.source().to_string();
            for (k, v) in values {
                if !known.contains(k) {
                    return Err(format!("no param named `{k}`; params are: {}", known.join(", ")));
                }
                let val: Value = serde_json::from_value(v.clone()).map_err(|_| format!("param `{k}`: value must be a number, boolean or string"))?;
                src = pm_lang::set_param(&src, k, &val).map_err(|m| format!("param `{k}`: {m}"))?;
            }
            e.set_source(src);
            Ok(after_rebuild(&e))
        }
        "describe_model" => {
            let e = lock(engine);
            let mut text = serde_json::to_string_pretty(&e.summary()).unwrap_or_default();
            let tree = tree_text(&e.tree());
            if !tree.is_empty() {
                text.push_str("\n\nAssembly tree (instance: part index, component):\n");
                text.push_str(&tree);
            }
            Ok(ToolOutput::ok(text))
        }
        "list_sketches" => {
            let e = lock(engine);
            let docs = e.sketches();
            if docs.is_empty() {
                return Ok(ToolOutput::ok("The model has no sketches. Declare one with `let name = sketch { ... }` (see lang_reference)."));
            }
            Ok(ToolOutput::ok(serde_json::to_string_pretty(&docs).unwrap_or_default()))
        }
        "render_view" => {
            let view = parse_view(args.get("view").and_then(Json::as_str).unwrap_or("iso"))?;
            let (w, h) = (dim_arg(args, "width", 960, 64, 2048), dim_arg(args, "height", 720, 64, 2048));
            let e = lock(engine);
            let png = e.render_png(view, w, h).map_err(|x| x.to_string())?;
            Ok(ToolOutput { text: format!("Rendered {w}x{h} PNG."), image_png: Some(png), is_error: false })
        }
        "render_drawing" => {
            let drawing = args.get("drawing").and_then(Json::as_str);
            let sheet = args.get("sheet").and_then(Json::as_u64).unwrap_or(1) as usize;
            let w = dim_arg(args, "width", 1600, 200, 4000);
            let size = sheet_size_arg(args)?;
            let mut e = lock(engine);
            // With no name, render the first drawing only.
            let name = match drawing {
                Some(n) => Some(n.to_string()),
                None => e.drawing_names().into_iter().next(),
            };
            let (sheets, png) = e
                .with_sheet(size, |e| Ok((e.sheets(name.as_deref())?, e.render_sheet_png(name.as_deref(), sheet, w)?)))
                .map_err(|x: anyhow::Error| x.to_string())?;
            let lint: Vec<String> = sheets.get(sheet.saturating_sub(1)).map(|s| s.lint.clone()).unwrap_or_default();
            let mut text = format!("Drawing `{}`, sheet {sheet} of {}.", name.unwrap_or_default(), sheets.len());
            if !lint.is_empty() {
                text.push_str("\nLayout lint (labels that could not be placed cleanly):\n");
                text.push_str(&lint.join("\n"));
            }
            Ok(ToolOutput { text, image_png: Some(png), is_error: false })
        }
        "export" => {
            let fmt = match str_arg(args, "format")?.to_ascii_lowercase().as_str() {
                "step" | "stp" => ExportFormat::Step,
                "stl" => ExportFormat::Stl,
                "pdf" => ExportFormat::Pdf,
                "svg" => ExportFormat::Svg,
                "png" => ExportFormat::Png,
                o => return Err(format!("unknown format `{o}`; use step, stl, pdf, svg or png")),
            };
            let path = str_arg(args, "path")?;
            let drawing = args.get("drawing").and_then(Json::as_str);
            let size = sheet_size_arg(args)?;
            let mut e = lock(engine);
            let written = e.with_sheet(size, |e| e.export_to(fmt, drawing, Path::new(path))).map_err(|x| x.to_string())?;
            Ok(ToolOutput::ok(format!("Wrote {}", written.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "))))
        }
        "list_examples" => Ok(ToolOutput::ok(crate::examples().iter().map(|(n, _)| *n).collect::<Vec<_>>().join("\n"))),
        "get_example" => {
            let n = str_arg(args, "name")?;
            crate::examples().iter().find(|(k, _)| *k == n).map(|(_, s)| ToolOutput::ok(*s)).ok_or_else(|| {
                format!("no example named `{n}`; available: {}", crate::examples().iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", "))
            })
        }
        _ => Err(format!("unknown tool `{name}`; available: {}", list().iter().map(|t| t.name).collect::<Vec<_>>().join(", "))),
    }
}

/// Run a tool. Never panics; failures come back with `is_error` and a message the model can act on.
pub fn call(engine: &SharedEngine, name: &str, args: &Json) -> ToolOutput {
    let args = if args.is_null() { json!({}) } else { args.clone() };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(engine, name, &args))) {
        Ok(Ok(o)) => o,
        Ok(Err(m)) => ToolOutput::err(m),
        Err(_) => ToolOutput::err(format!("tool `{name}` crashed internally; the model source is unchanged or at its last good state")),
    }
}
