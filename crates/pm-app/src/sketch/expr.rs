//! The dimension field's pure parts: single-line text editing, param-name completion and checking
//! an expression with the language's own evaluator (so a bad expression is refused with the
//! engine's message, not one invented here).

/// One-line text with a cursor (char index).
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub text: String,
    pub cursor: usize,
    /// The whole text is selected (a field opened on an existing value): the next typed character,
    /// Backspace or Delete replaces it, a cursor key keeps it.
    pub all: bool,
}

impl Field {
    pub fn new(text: &str) -> Self {
        Self { text: text.to_string(), cursor: text.chars().count(), all: !text.is_empty() }
    }
    fn byte(&self, chars: usize) -> usize {
        self.text.char_indices().nth(chars).map_or(self.text.len(), |(i, _)| i)
    }
    pub fn insert(&mut self, s: &str) {
        if std::mem::take(&mut self.all) {
            self.text.clear();
            self.cursor = 0;
        }
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        let at = self.byte(self.cursor);
        self.text.insert_str(at, &s);
        self.cursor += s.chars().count();
    }
    pub fn backspace(&mut self) {
        if std::mem::take(&mut self.all) {
            self.text.clear();
            self.cursor = 0;
        } else if self.cursor > 0 {
            let (a, b) = (self.byte(self.cursor - 1), self.byte(self.cursor));
            self.text.replace_range(a..b, "");
            self.cursor -= 1;
        }
    }
    pub fn delete(&mut self) {
        if std::mem::take(&mut self.all) {
            self.text.clear();
            self.cursor = 0;
        } else if self.cursor < self.text.chars().count() {
            let (a, b) = (self.byte(self.cursor), self.byte(self.cursor + 1));
            self.text.replace_range(a..b, "");
        }
    }
    pub fn left(&mut self) {
        self.all = false;
        self.cursor = self.cursor.saturating_sub(1);
    }
    pub fn right(&mut self) {
        self.all = false;
        self.cursor = (self.cursor + 1).min(self.text.chars().count());
    }
    pub fn home(&mut self) {
        self.all = false;
        self.cursor = 0;
    }
    pub fn end(&mut self) {
        self.all = false;
        self.cursor = self.text.chars().count();
    }
    pub fn before_cursor(&self) -> &str {
        &self.text[..self.byte(self.cursor)]
    }
    /// Apply one key (as gpui names it, plus the typed character). Returns false for keys the
    /// field does not handle (Enter, Escape, Tab and arrows up/down belong to the caller).
    pub fn key(&mut self, key: &str, typed: Option<&str>) -> bool {
        match key {
            "backspace" => self.backspace(),
            "delete" => self.delete(),
            "left" => self.left(),
            "right" => self.right(),
            "home" => self.home(),
            "end" => self.end(),
            _ => match typed {
                Some(t) if !t.is_empty() && !t.chars().any(char::is_control) => self.insert(t),
                _ => return false,
            },
        }
        true
    }
    /// Replace the identifier being typed (the word before the cursor) with `name`.
    pub fn complete(&mut self, name: &str) {
        let n = word_before(self.before_cursor()).chars().count();
        for _ in 0..n {
            self.backspace();
        }
        self.insert(name);
    }
}

/// The identifier (letters, digits, `_`, not starting with a digit) ending `s`; "" if none.
pub fn word_before(s: &str) -> &str {
    let start = s
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .last()
        .map_or(s.len(), |(i, _)| i);
    let w = &s[start..];
    if w.chars().next().is_some_and(|c| c.is_ascii_digit()) { "" } else { w }
}

/// Param names that start with the word being typed (case-insensitive), best first. Nothing for an
/// empty word, and nothing when the only match is already fully typed.
pub fn completions(before_cursor: &str, params: &[String]) -> Vec<String> {
    let w = word_before(before_cursor);
    if w.is_empty() {
        return vec![];
    }
    let lw = w.to_lowercase();
    let mut out: Vec<String> = params.iter().filter(|p| p.to_lowercase().starts_with(&lw)).cloned().collect();
    out.sort_by(|a, b| (a.len(), a).cmp(&(b.len(), b)));
    out.dedup();
    if out.len() == 1 && out[0] == w {
        out.clear();
    }
    out
}

/// Evaluate `expr` with the language, `params` bound as `let`s. Err is the engine's first error
/// message (or a short note when the expression is not a finite number).
pub fn validate(expr: &str, params: &[(String, f64)]) -> Result<f64, String> {
    let expr = expr.trim();
    if expr.is_empty() {
        return Err("enter a value or an expression".into());
    }
    if expr.contains('\n') || expr.contains(';') {
        return Err("a dimension is a single expression".into());
    }
    let mut head = String::new();
    for (n, v) in params {
        head.push_str(&format!("let {n} = {v}\n"));
    }
    // Stage 1: the plain evaluator, for its error message.
    let scene = pm_lang::eval(&format!("{head}let __dim = {expr}\n"));
    if let Some(d) = scene.diagnostics.iter().find(|d| matches!(d.severity, pm_core::Severity::Error)) {
        return Err(clean_message(&d.message));
    }
    // Stage 2: the value, read the way a sketch constraint reads it.
    let src = format!(
        "{head}let __s = sketch {{\n point a = [0, 0]\n point b = [1, 0]\n line l = a b\n length l = {expr}\n}}\n"
    );
    let value = pm_lang::sketches(&src).into_iter().next().and_then(|d| d.constraints.first().and_then(|c| c.value));
    match value {
        Some(v) if v.is_finite() => Ok(v),
        _ => Err("that expression is not a number".into()),
    }
}

fn clean_message(m: &str) -> String {
    m.lines().next().unwrap_or(m).trim().to_string()
}

/// Dimension text: a plain number shows as itself, an expression as `expr = value`.
pub fn dim_label(expr: Option<&str>, value: Option<f64>, angle: bool) -> String {
    let num = |v: f64| {
        let t = format!("{:.3}", v);
        let t = t.trim_end_matches('0').trim_end_matches('.').to_string();
        if t == "-0" { "0".into() } else if angle { format!("{t}\u{b0}") } else { t }
    };
    match (expr.map(str::trim), value) {
        (Some(e), Some(v)) if e.parse::<f64>().is_err() => format!("{e} = {}", num(v)),
        (_, Some(v)) => num(v),
        (Some(e), None) => e.to_string(),
        _ => "?".into(),
    }
}
