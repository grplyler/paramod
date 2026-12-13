//! The Pmod modeling language: parse + evaluate source into a `Scene`. CONTRACT (T0): these
//! signatures are fixed; the body is owned by the language thread. Spec: docs/lang.md.
use pm_core::{Diagnostic, Scene, Span, Value};

mod asm;
mod ast;
mod builtins;
mod doc;
mod eval;
mod hardware;
mod lexer;
mod motion;
mod parser;
mod sketch;
mod value;

/// The language reference, served to AI agents verbatim.
pub const REFERENCE: &str = include_str!("../../../docs/lang.md");

/// Evaluate a model. Never panics; problems land in `Scene::diagnostics` with line/col filled.
pub fn eval(source: &str) -> Scene {
    eval_at(source, None)
}

/// Source locations live outside the geometry and mesh cache. Re-resolve them
/// after every edit, including whitespace changes and cached geometry failures.
#[derive(Default)]
pub struct Locations {
    operands: std::collections::HashMap<String, Option<Span>>,
    parts: Vec<Span>,
}

impl Locations {
    pub fn location(&self, part: usize, operand: Option<&str>) -> Span {
        operand.and_then(|k| self.operands.get(k).copied().flatten()).or_else(|| self.parts.get(part).copied()).unwrap_or_default()
    }
    fn record(&mut self, op: &str, shape: &pm_core::Shape, span: Span) {
        // Ambiguous identical operands fall back to the enclosing part.
        self.operands
            .entry(format!("{op}:{shape:?}"))
            .and_modify(|s| {
                if *s != Some(span) {
                    *s = None;
                }
            })
            .or_insert(Some(span));
    }
}

pub fn eval_with_locations(source: &str, dir: Option<&std::path::Path>) -> (Scene, Locations) {
    let src = source.to_string();
    let dir = dir.map(std::path::Path::to_path_buf);
    let r = std::panic::catch_unwind(move || eval_inner(&src, dir));
    let (mut scene, locations) = r.unwrap_or_else(|_| {
        (
            Scene { diagnostics: vec![Diagnostic::error("internal error in the Pmod evaluator", Span::default())], ..Scene::default() },
            Locations::default(),
        )
    });
    fill_positions(source, &mut scene.diagnostics);
    (scene, locations)
}

fn eval_inner(source: &str, dir: Option<std::path::PathBuf>) -> (Scene, Locations) {
    let mut diags = Vec::new();
    let items = parser::parse(source, &mut diags);
    let mut ev = eval::Ev::new();
    ev.dir = dir;
    let mut scene = ev.run_items(items);
    diags.append(&mut scene.diagnostics);
    diags.sort_by_key(|d| d.span.start);
    scene.diagnostics = diags;
    (scene, ev.locations)
}

pub fn fill_positions(src: &str, diags: &mut [Diagnostic]) {
    for d in diags {
        let upto = d.span.start.min(src.len());
        let upto = (0..=upto).rev().find(|i| src.is_char_boundary(*i)).unwrap_or(0);
        let before = &src[..upto];
        d.line = before.matches('\n').count() as u32 + 1;
        let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
        d.col = before[line_start..].chars().count() as u32 + 1;
    }
}

/// Return `source` with param `name`'s literal replaced by `value` (formatting otherwise kept).
pub fn set_param(source: &str, name: &str, value: &Value) -> Result<String, String> {
    let mut diags = Vec::new();
    let items = parser::parse(source, &mut diags);
    let p = items
        .iter()
        .find_map(|it| match it {
            ast::Item::Param(p) if p.name.0 == name => Some(p),
            _ => None,
        })
        .ok_or_else(|| format!("unknown param {name}"))?;
    let text = match (&p.lit, value) {
        (ast::Lit::Num(..), Value::Num(n)) => {
            if !n.is_finite() {
                return Err(format!("param {name} needs a finite number"));
            }
            builtins::fmt_num(*n)
        }
        (ast::Lit::Bool(_), Value::Bool(b)) => b.to_string(),
        (ast::Lit::Str(_), Value::Str(s)) => {
            if let Some(c) = &p.choices {
                if !c.contains(s) {
                    return Err(format!("param {name} must be one of: {}", c.join(", ")));
                }
            }
            let mut q = String::from("\"");
            for ch in s.chars() {
                match ch {
                    '"' => q.push_str("\\\""),
                    '\\' => q.push_str("\\\\"),
                    '\n' => q.push_str("\\n"),
                    c => q.push(c),
                }
            }
            q.push('"');
            q
        }
        (ast::Lit::Num(..), _) => return Err(format!("param {name} is a number")),
        (ast::Lit::Bool(_), _) => return Err(format!("param {name} is a bool")),
        (ast::Lit::Str(_), _) => return Err(format!("param {name} is a string")),
    };
    let Span { start, end } = p.lit_span;
    let mut out = String::with_capacity(source.len() + text.len());
    out.push_str(&source[..start]);
    out.push_str(&text);
    out.push_str(&source[end..]);
    Ok(out)
}

// ---- CONTRACT (T20): sketch editing, param editing, imports. Signatures fixed; bodies owned by the
// language threads. Spec: docs/lang.md ("v1 additions") and docs/sketch-ui.md.

/// Evaluate with a base directory for `import "file.pmod"` (relative paths resolve against it).
pub fn eval_at(source: &str, dir: Option<&std::path::Path>) -> Scene {
    eval_with_locations(source, dir).0
}

/// Every `let name = sketch { }` in the source as an editable doc, solved with the current params.
pub fn sketches(source: &str) -> Vec<pm_core::SketchDoc> {
    doc::sketches(source)
}

/// Print `doc` back into the source: replaces the sketch bound to `doc.name`, or appends
/// `let <name> = sketch ... { }` when there is none. Other text is untouched.
pub fn write_sketch(source: &str, doc: &pm_core::SketchDoc) -> Result<String, String> {
    doc::write_sketch(source, doc)
}

/// Solve a doc in memory from its point guesses and each constraint's `value` (no source, no
/// params): what the sketch tools call on every drag step. Returns the new `solved`.
pub fn solve_doc(doc: &pm_core::SketchDoc) -> pm_core::SketchSolved {
    doc::solve_doc(doc)
}

/// Insert a `param` declaration after the last existing one. Errors on a duplicate/invalid name.
pub fn add_param(source: &str, name: &str, value: &Value, kind: &pm_core::ParamKind, doc: &str) -> Result<String, String> {
    doc::add_param(source, name, value, kind, doc)
}

/// Rename a param and every use of it (identifier tokens only, never inside strings/comments).
pub fn rename_param(source: &str, old: &str, new: &str) -> Result<String, String> {
    doc::rename_param(source, old, new)
}

/// Remove a param declaration. Errors, naming the lines, if it is still used.
pub fn remove_param(source: &str, name: &str) -> Result<String, String> {
    doc::remove_param(source, name)
}
