//! The Pmod modeling language: parse + evaluate source into a `Scene`. CONTRACT (T0): these
//! signatures are fixed; the body is owned by the language thread. Spec: docs/lang.md.
use pm_core::{Diagnostic, Scene, Span, Value};

mod ast;
mod builtins;
mod eval;
mod lexer;
mod parser;
mod sketch;
mod value;

/// The language reference, served to AI agents verbatim.
pub const REFERENCE: &str = include_str!("../../../docs/lang.md");

/// Evaluate a model. Never panics; problems land in `Scene::diagnostics` with line/col filled.
pub fn eval(source: &str) -> Scene {
    let src = source.to_string();
    let r = std::panic::catch_unwind(move || eval_inner(&src));
    let mut scene = r.unwrap_or_else(|_| Scene {
        diagnostics: vec![Diagnostic::error("internal error in the Pmod evaluator", Span::default())],
        ..Scene::default()
    });
    fill_positions(source, &mut scene.diagnostics);
    scene
}

fn eval_inner(source: &str) -> Scene {
    let mut diags = Vec::new();
    let items = parser::parse(source, &mut diags);
    let mut scene = eval::Ev::new().run(items);
    diags.append(&mut scene.diagnostics);
    diags.sort_by_key(|d| d.span.start);
    scene.diagnostics = diags;
    scene
}

fn fill_positions(src: &str, diags: &mut [Diagnostic]) {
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
