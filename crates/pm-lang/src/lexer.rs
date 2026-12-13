//! Tokenizer. Newlines are tokens, but only where they can end an item: inside `(` and `[` they
//! vanish, and a newline next to an operator (or before `|>`) is a continuation.
use pm_core::{Diagnostic, Span, Unit};

#[derive(Clone, Debug, PartialEq)]
pub enum T {
    Num(f64, Option<Unit>),
    Ident(String),
    Str(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Semi,
    Colon,
    DotDot,
    DotDotEq,
    Eq,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Amp,
    Pipe,
    /// `hard`: the next line starts (at column 0) with a top-level keyword; recovery stops here.
    Newline { hard: bool },
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub t: T,
    pub span: Span,
}

const TOP_KEYWORDS: [&str; 9] = ["unit", "param", "let", "fn", "part", "assembly", "import", "drawing", "motion"];

pub fn describe(t: &T) -> String {
    match t {
        T::Num(v, _) => format!("number `{v}`"),
        T::Ident(s) => format!("`{s}`"),
        T::Str(_) => "a string".into(),
        T::LParen => "`(`".into(),
        T::RParen => "`)`".into(),
        T::LBracket => "`[`".into(),
        T::RBracket => "`]`".into(),
        T::LBrace => "`{`".into(),
        T::RBrace => "`}`".into(),
        T::Comma => "`,`".into(),
        T::Semi => "`;`".into(),
        T::Colon => "`:`".into(),
        T::DotDot => "`..`".into(),
        T::DotDotEq => "`..=`".into(),
        T::Eq => "`=`".into(),
        T::EqEq => "`==`".into(),
        T::Ne => "`!=`".into(),
        T::Lt => "`<`".into(),
        T::Le => "`<=`".into(),
        T::Gt => "`>`".into(),
        T::Ge => "`>=`".into(),
        T::Plus => "`+`".into(),
        T::Minus => "`-`".into(),
        T::Star => "`*`".into(),
        T::Slash => "`/`".into(),
        T::Percent => "`%`".into(),
        T::Caret => "`^`".into(),
        T::Amp => "`&`".into(),
        T::Pipe => "`|>`".into(),
        T::Newline { .. } => "end of line".into(),
        T::Eof => "end of file".into(),
    }
}

fn push_nl(toks: &mut Vec<Token>, at: usize, hard: bool) {
    if let Some(last) = toks.last_mut() {
        if let T::Newline { hard: h } = &mut last.t {
            *h |= hard;
            return;
        }
    }
    toks.push(Token { t: T::Newline { hard }, span: Span { start: at, end: at + 1 } });
}

fn unit_of(s: &str) -> Option<Unit> {
    Some(match s {
        "mm" => Unit::Mm,
        "cm" => Unit::Cm,
        "m" => Unit::M,
        "in" => Unit::In,
        "ft" => Unit::Ft,
        _ => return None,
    })
}

pub fn lex(src: &str, diags: &mut Vec<Diagnostic>) -> Vec<Token> {
    let chars: Vec<(usize, char)> = src.char_indices().collect();
    let n = chars.len();
    let at = |i: usize| if i < n { chars[i].0 } else { src.len() };
    let ch = |i: usize| if i < n { chars[i].1 } else { '\0' };
    let mut toks: Vec<Token> = Vec::new();
    let mut stack: Vec<char> = Vec::new();
    let mut i = 0;
    while i < n {
        let c = ch(i);
        let b = at(i);
        let simple = |t: T, len: usize, i: &mut usize, toks: &mut Vec<Token>| {
            toks.push(Token { t, span: Span { start: b, end: at(*i + len) } });
            *i += len;
        };
        match c {
            ' ' | '\t' | '\r' => i += 1,
            '\n' => {
                i += 1;
                if !matches!(stack.last(), Some('(') | Some('[')) {
                    push_nl(&mut toks, b, false);
                }
            }
            '/' if ch(i + 1) == '/' => {
                while i < n && ch(i) != '\n' {
                    i += 1;
                }
            }
            '/' if ch(i + 1) == '*' => {
                i += 2;
                while i < n && !(ch(i) == '*' && ch(i + 1) == '/') {
                    i += 1;
                }
                i = (i + 2).min(n);
            }
            '0'..='9' => {
                let s = i;
                while ch(i).is_ascii_digit() {
                    i += 1;
                }
                if ch(i) == '.' && ch(i + 1).is_ascii_digit() {
                    i += 1;
                    while ch(i).is_ascii_digit() {
                        i += 1;
                    }
                }
                if matches!(ch(i), 'e' | 'E')
                    && (ch(i + 1).is_ascii_digit() || (matches!(ch(i + 1), '+' | '-') && ch(i + 2).is_ascii_digit()))
                {
                    i += 2;
                    while ch(i).is_ascii_digit() {
                        i += 1;
                    }
                }
                let text = &src[at(s)..at(i)];
                let v: f64 = text.parse().unwrap_or(0.0);
                let mut unit = None;
                if ch(i).is_alphabetic() || ch(i) == '_' {
                    let us = i;
                    while ch(i).is_alphanumeric() || ch(i) == '_' {
                        i += 1;
                    }
                    let suffix = &src[at(us)..at(i)];
                    match unit_of(suffix) {
                        Some(u) => unit = Some(u),
                        None => diags.push(Diagnostic::error(
                            format!("unknown unit suffix `{suffix}` (use mm, cm, m, in or ft)"),
                            Span { start: at(us), end: at(i) },
                        )),
                    }
                }
                toks.push(Token { t: T::Num(v, unit), span: Span { start: at(s), end: at(i) } });
            }
            c if c.is_alphabetic() || c == '_' => {
                let s = i;
                while ch(i).is_alphanumeric() || ch(i) == '_' {
                    i += 1;
                }
                let word = &src[at(s)..at(i)];
                let line_start = s == 0 || ch(s - 1) == '\n';
                if line_start && TOP_KEYWORDS.contains(&word) {
                    stack.clear();
                    push_nl(&mut toks, at(s), true);
                }
                toks.push(Token { t: T::Ident(word.to_string()), span: Span { start: at(s), end: at(i) } });
            }
            '"' => {
                let s = i;
                i += 1;
                let mut out = String::new();
                let mut closed = false;
                while i < n {
                    match ch(i) {
                        '"' => {
                            closed = true;
                            i += 1;
                            break;
                        }
                        '\\' if i + 1 < n => {
                            out.push(match ch(i + 1) {
                                'n' => '\n',
                                't' => '\t',
                                o => o,
                            });
                            i += 2;
                        }
                        '\n' => break,
                        o => {
                            out.push(o);
                            i += 1;
                        }
                    }
                }
                if !closed {
                    diags.push(Diagnostic::error("unterminated string", Span { start: at(s), end: at(i) }));
                }
                toks.push(Token { t: T::Str(out), span: Span { start: at(s), end: at(i) } });
            }
            '(' | '[' | '{' => {
                stack.push(c);
                let t = match c {
                    '(' => T::LParen,
                    '[' => T::LBracket,
                    _ => T::LBrace,
                };
                simple(t, 1, &mut i, &mut toks);
            }
            ')' | ']' | '}' => {
                let open = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if stack.last() == Some(&open) {
                    stack.pop();
                }
                let t = match c {
                    ')' => T::RParen,
                    ']' => T::RBracket,
                    _ => T::RBrace,
                };
                simple(t, 1, &mut i, &mut toks);
            }
            ',' => simple(T::Comma, 1, &mut i, &mut toks),
            ';' => simple(T::Semi, 1, &mut i, &mut toks),
            ':' => simple(T::Colon, 1, &mut i, &mut toks),
            '+' => simple(T::Plus, 1, &mut i, &mut toks),
            '-' => simple(T::Minus, 1, &mut i, &mut toks),
            '*' => simple(T::Star, 1, &mut i, &mut toks),
            '/' => simple(T::Slash, 1, &mut i, &mut toks),
            '%' => simple(T::Percent, 1, &mut i, &mut toks),
            '^' => simple(T::Caret, 1, &mut i, &mut toks),
            '&' => simple(T::Amp, 1, &mut i, &mut toks),
            '.' if ch(i + 1) == '.' && ch(i + 2) == '=' => simple(T::DotDotEq, 3, &mut i, &mut toks),
            '.' if ch(i + 1) == '.' => simple(T::DotDot, 2, &mut i, &mut toks),
            '=' if ch(i + 1) == '=' => simple(T::EqEq, 2, &mut i, &mut toks),
            '=' => simple(T::Eq, 1, &mut i, &mut toks),
            '!' if ch(i + 1) == '=' => simple(T::Ne, 2, &mut i, &mut toks),
            '<' if ch(i + 1) == '=' => simple(T::Le, 2, &mut i, &mut toks),
            '<' => simple(T::Lt, 1, &mut i, &mut toks),
            '>' if ch(i + 1) == '=' => simple(T::Ge, 2, &mut i, &mut toks),
            '>' => simple(T::Gt, 1, &mut i, &mut toks),
            '|' if ch(i + 1) == '>' => simple(T::Pipe, 2, &mut i, &mut toks),
            other => {
                diags.push(Diagnostic::error(
                    format!("unexpected character `{other}`"),
                    Span { start: b, end: at(i + 1) },
                ));
                i += 1;
            }
        }
    }
    push_nl(&mut toks, src.len(), false);
    toks.push(Token { t: T::Eof, span: Span { start: src.len(), end: src.len() } });
    fix_newlines(toks)
}

fn continues_after(t: &T) -> bool {
    match t {
        T::Plus | T::Minus | T::Star | T::Slash | T::Percent | T::Caret | T::Amp | T::Pipe | T::Eq | T::EqEq
        | T::Ne | T::Lt | T::Le | T::Gt | T::Ge | T::Comma | T::Colon | T::DotDot | T::DotDotEq | T::LParen
        | T::LBracket | T::LBrace => true,
        T::Ident(s) => matches!(s.as_str(), "and" | "or" | "not" | "then" | "else"),
        _ => false,
    }
}

fn continues_before(t: &T) -> bool {
    match t {
        T::Plus | T::Star | T::Slash | T::Percent | T::Caret | T::Amp | T::Pipe | T::EqEq | T::Ne | T::DotDot
        | T::DotDotEq => true,
        T::Ident(s) => matches!(s.as_str(), "and" | "or" | "then" | "else"),
        _ => false,
    }
}

fn fix_newlines(toks: Vec<Token>) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::with_capacity(toks.len());
    for (i, tok) in toks.iter().enumerate() {
        if let T::Newline { hard: false } = tok.t {
            let prev_cont = out.last().map(|p| continues_after(&p.t)).unwrap_or(false);
            let next_cont = toks.get(i + 1).map(|n| continues_before(&n.t)).unwrap_or(false);
            if prev_cont || next_cont {
                continue;
            }
        }
        out.push(tok.clone());
    }
    out
}
