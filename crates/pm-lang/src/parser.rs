//! Recursive-descent parser. Errors recover per top-level item.
use crate::ast::*;
use crate::lexer::{describe, lex, Token, T};
use pm_core::{Diagnostic, Span, Unit};

pub struct PErr(pub String, pub Span);
type PR<T> = Result<T, PErr>;

const RESERVED: [&str; 9] = ["if", "then", "else", "for", "in", "and", "or", "not", "let"];

pub fn parse(src: &str, diags: &mut Vec<Diagnostic>) -> Vec<Item> {
    let toks = lex(src, diags);
    let mut p = Parser { toks, p: 0, depth: 0 };
    let mut items = Vec::new();
    loop {
        p.skip_seps();
        if *p.peek() == T::Eof {
            break;
        }
        let start = p.p;
        match p.item() {
            Ok(it) => {
                if matches!(p.peek(), T::Newline { .. } | T::Semi | T::Eof) {
                    items.push(it);
                } else {
                    let e = PErr(format!("unexpected {} after the end of the item", describe(p.peek())), p.span());
                    diags.push(Diagnostic::error(e.0, e.1));
                    items.push(it);
                    p.recover(start);
                }
            }
            Err(PErr(m, s)) => {
                diags.push(Diagnostic::error(m, s));
                p.recover(start);
            }
        }
    }
    items
}

struct Parser {
    toks: Vec<Token>,
    p: usize,
    depth: u32,
}

fn sp(a: Span, b: Span) -> Span {
    Span { start: a.start, end: b.end }
}

fn ex(k: EK, span: Span) -> Expr {
    Expr { k, span }
}

impl Parser {
    fn peek(&self) -> &T {
        &self.toks[self.p.min(self.toks.len() - 1)].t
    }
    fn peek_n(&self, n: usize) -> &T {
        &self.toks[(self.p + n).min(self.toks.len() - 1)].t
    }
    fn span(&self) -> Span {
        self.toks[self.p.min(self.toks.len() - 1)].span
    }
    fn prev_span(&self) -> Span {
        self.toks[self.p.saturating_sub(1).min(self.toks.len() - 1)].span
    }
    fn bump(&mut self) -> Token {
        let t = self.toks[self.p.min(self.toks.len() - 1)].clone();
        if self.p < self.toks.len() - 1 {
            self.p += 1;
        }
        t
    }
    fn eat(&mut self, t: &T) -> bool {
        if self.peek() == t {
            self.bump();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, t: &T) -> PR<Span> {
        if self.peek() == t {
            Ok(self.bump().span)
        } else {
            Err(PErr(format!("expected {}, found {}", describe(t), describe(self.peek())), self.span()))
        }
    }
    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), T::Ident(s) if s == w)
    }
    fn eat_word(&mut self, w: &str) -> bool {
        if self.is_word(w) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn expect_word(&mut self, w: &str) -> PR<Span> {
        if self.is_word(w) {
            Ok(self.bump().span)
        } else {
            Err(PErr(format!("expected `{w}`, found {}", describe(self.peek())), self.span()))
        }
    }
    fn ident(&mut self, what: &str) -> PR<NameRef> {
        match self.peek().clone() {
            T::Ident(s) => {
                let span = self.bump().span;
                Ok((s, span))
            }
            other => Err(PErr(format!("expected {what}, found {}", describe(&other)), self.span())),
        }
    }
    fn skip_seps(&mut self) {
        while matches!(self.peek(), T::Newline { .. } | T::Semi) {
            self.bump();
        }
    }

    fn recover(&mut self, start: usize) {
        self.depth = 0;
        self.p = start;
        let mut depth: i32 = 0;
        loop {
            match self.peek() {
                T::Eof => return,
                T::Newline { hard: true } if self.p > start => return,
                T::Newline { .. } | T::Semi if depth <= 0 && self.p > start => {
                    self.bump();
                    return;
                }
                T::LParen | T::LBracket | T::LBrace => depth += 1,
                T::RParen | T::RBracket | T::RBrace => depth -= 1,
                _ => {}
            }
            self.bump();
        }
    }

    // ---- items ----

    fn item(&mut self) -> PR<Item> {
        let (word, span) = match self.peek().clone() {
            T::Ident(s) => (s, self.span()),
            other => {
                return Err(PErr(
                    format!("expected an item (unit, param, let, fn, part, assembly, import, drawing, mechanism, motion), found {}", describe(&other)),
                    self.span(),
                ));
            }
        };
        match word.as_str() {
            "unit" => {
                self.bump();
                let (u, us) = self.ident("a unit (mm, cm, m, in, ft)")?;
                let unit = match u.as_str() {
                    "mm" => Unit::Mm,
                    "cm" => Unit::Cm,
                    "m" => Unit::M,
                    "in" => Unit::In,
                    "ft" => Unit::Ft,
                    _ => return Err(PErr(format!("unknown unit `{u}` (use mm, cm, m, in or ft)"), us)),
                };
                Ok(Item::Unit(unit, sp(span, us)))
            }
            "param" => self.param(),
            "let" => {
                self.bump();
                let name = self.ident("a name")?;
                self.expect(&T::Eq)?;
                let expr = self.expr()?;
                Ok(Item::Let { name, expr })
            }
            "fn" => self.func(),
            "part" => {
                self.bump();
                let name = self.string("a part name in quotes")?;
                self.expect(&T::Eq)?;
                let expr = self.expr()?;
                Ok(Item::Part { name, expr })
            }
            "assembly" => {
                self.bump();
                let name = self.string("an assembly name in quotes")?;
                self.expect(&T::Eq)?;
                let expr = self.expr()?;
                Ok(Item::Assembly { name, expr })
            }
            "import" => {
                self.bump();
                let file = self.string("a file name in quotes")?;
                self.expect_word("as")?;
                let alias = self.ident("a name for the imported model")?;
                Ok(Item::Import { file, alias })
            }
            "drawing" => self.drawing(),
            "mechanism" => {
                self.bump();
                let name = self.string("a mechanism name in quotes")?;
                self.expect(&T::Eq)?;
                let expr = self.expr()?;
                Ok(Item::Mechanism { name, expr })
            }
            "motion" => self.motion(),
            other => Err(PErr(
                format!("expected an item (unit, param, let, fn, part, assembly, import, drawing, mechanism, motion), found `{other}`"),
                span,
            )),
        }
    }

    fn string(&mut self, what: &str) -> PR<NameRef> {
        match self.peek().clone() {
            T::Str(s) => {
                let span = self.bump().span;
                Ok((s, span))
            }
            other => Err(PErr(format!("expected {what}, found {}", describe(&other)), self.span())),
        }
    }

    fn signed_num(&mut self) -> PR<(NumLit, Span)> {
        let start = self.span();
        let neg = self.eat(&T::Minus);
        match self.peek().clone() {
            T::Num(v, u) => {
                let s = self.bump().span;
                Ok((((if neg { -v } else { v }), u), sp(start, s)))
            }
            other => Err(PErr(format!("expected a number, found {}", describe(&other)), self.span())),
        }
    }

    fn param(&mut self) -> PR<Item> {
        self.bump();
        let name = self.ident("a param name")?;
        self.expect(&T::Eq)?;
        let (lit, lit_span) = match self.peek().clone() {
            T::Ident(s) if s == "true" || s == "false" => {
                let s2 = self.bump().span;
                (Lit::Bool(s == "true"), s2)
            }
            T::Str(s) => {
                let s2 = self.bump().span;
                (Lit::Str(s), s2)
            }
            T::Minus | T::Num(..) => {
                let ((v, u), s) = self.signed_num()?;
                (Lit::Num(v, u), s)
            }
            other => {
                return Err(PErr(
                    format!("a param default must be a number, true/false or a string, found {}", describe(&other)),
                    self.span(),
                ));
            }
        };
        let mut range = None;
        let mut choices = None;
        if *self.peek() == T::LBracket {
            self.bump();
            let (min, _) = self.signed_num()?;
            self.expect(&T::DotDot)?;
            let (max, _) = self.signed_num()?;
            let step = if self.eat_word("step") { Some(self.signed_num()?.0) } else { None };
            self.expect(&T::RBracket)?;
            range = Some(RangeAst { min, max, step });
        } else if self.is_word("in") {
            self.bump();
            self.expect(&T::LBracket)?;
            let mut v = Vec::new();
            while *self.peek() != T::RBracket {
                v.push(self.string("a choice string")?.0);
                if !self.eat(&T::Comma) {
                    break;
                }
            }
            self.expect(&T::RBracket)?;
            choices = Some(v);
        }
        let doc = if let T::Str(s) = self.peek().clone() {
            self.bump();
            s
        } else {
            String::new()
        };
        Ok(Item::Param(ParamAst { name, lit, lit_span, range, choices, doc }))
    }

    fn func(&mut self) -> PR<Item> {
        self.bump();
        let name = self.ident("a function name")?;
        self.expect(&T::LParen)?;
        let mut params = Vec::new();
        while *self.peek() != T::RParen {
            let (pn, _) = self.ident("a parameter name")?;
            let def = if self.eat(&T::Eq) { Some(self.expr()?) } else { None };
            params.push((pn, def));
            if !self.eat(&T::Comma) {
                break;
            }
        }
        self.expect(&T::RParen)?;
        self.expect(&T::Eq)?;
        let body = self.expr()?;
        Ok(Item::Fn(FnAst { name, params, body }))
    }

    fn drawing(&mut self) -> PR<Item> {
        self.bump();
        let name = self.string("the part name in quotes")?;
        self.expect(&T::LBrace)?;
        let mut items = Vec::new();
        loop {
            self.skip_seps();
            if self.eat(&T::RBrace) {
                break;
            }
            let (w, ws) = self.ident("a drawing statement (title, sheet, scale, style, view, section, note)")?;
            match w.as_str() {
                "title" => items.push(DItem::Title(self.expr()?)),
                "note" => items.push(DItem::Note(self.expr()?)),
                "sheet" => items.push(DItem::Sheet(self.ident("a sheet size (A4, A3, ...)")?)),
                "style" => items.push(DItem::Style(self.ident("mechanical or architectural")?)),
                "scale" => items.push(DItem::Scale(self.scale_ratio()?)),
                "view" => {
                    let kind = self.ident("a view (front, back, left, right, top, bottom, iso)")?;
                    let mut mods = Vec::new();
                    loop {
                        if self.eat_word("hidden") {
                            mods.push(ViewMod::Hidden);
                        } else if self.eat_word("nodims") {
                            mods.push(ViewMod::NoDims);
                        } else if self.eat_word("label") {
                            mods.push(ViewMod::Label(self.expr()?));
                        } else if self.eat_word("scale") {
                            mods.push(ViewMod::Scale(self.scale_ratio()?));
                        } else {
                            break;
                        }
                    }
                    items.push(DItem::View { kind, mods });
                }
                "section" => {
                    let label = self.ident("a section label")?;
                    let axis = self.ident("x, y or z")?;
                    self.expect(&T::Eq)?;
                    let offset = self.expr()?;
                    items.push(DItem::Section { label, axis, offset });
                }
                _ => {
                    return Err(PErr(
                        format!("unknown drawing statement `{w}` (title, sheet, scale, style, view, section, note)"),
                        ws,
                    ));
                }
            }
            if !matches!(self.peek(), T::Newline { .. } | T::Semi | T::RBrace) {
                return Err(PErr(format!("unexpected {} in drawing", describe(self.peek())), self.span()));
            }
        }
        Ok(Item::Drawing(DrawingAst { name, items }))
    }

    fn motion(&mut self) -> PR<Item> {
        self.bump();
        let name = self.string("the motion study name in quotes")?;
        self.expect(&T::LBrace)?;
        let mut items = Vec::new();
        loop {
            self.skip_seps();
            if self.eat(&T::RBrace) {
                break;
            }
            let (w, ws) = self.ident("a motion statement (mechanism, duration, fps, drive, load, brake, kind, gravity)")?;
            let it = match w.as_str() {
                "mechanism" => MItem::Mechanism(self.expr()?),
                "duration" => MItem::Duration(self.expr()?),
                "fps" => MItem::Fps(self.expr()?),
                "drive" | "load" | "brake" => {
                    let joint = self.expr()?;
                    let by = if w == "load" && self.eat_word("by") {
                        let by = self.expr()?;
                        self.expect_word("over")?;
                        Some((by, self.expr()?))
                    } else {
                        None
                    };
                    self.expect(&T::Eq)?;
                    let value = self.expr()?;
                    match (w.as_str(), by) {
                        ("drive", _) => MItem::Drive { joint, value },
                        ("brake", _) => MItem::Brake { joint, value },
                        (_, Some((by, over))) => MItem::StateLoad { joint, by, over, value },
                        _ => MItem::Load { joint, value },
                    }
                }
                "kind" => MItem::Kind(self.ident("kinematic or dynamic")?),
                "gravity" => {
                    if self.eat_word("off") { MItem::Gravity(None) } else { MItem::Gravity(Some(self.expr()?)) }
                }
                _ => {
                    return Err(PErr(
                        format!("unknown motion statement `{w}` (mechanism, duration, fps, drive, load, brake, kind, gravity)"),
                        ws,
                    ));
                }
            };
            items.push((ws, it));
            if !matches!(self.peek(), T::Newline { .. } | T::Semi | T::RBrace) {
                return Err(PErr(format!("unexpected {} in motion", describe(self.peek())), self.span()));
            }
        }
        Ok(Item::Motion(MotionAst { name, items }))
    }

    /// `1:2` (paper:model) or a plain number.
    fn scale_ratio(&mut self) -> PR<f64> {
        let (a, _) = self.signed_num()?;
        let v = if self.eat(&T::Colon) {
            let (b, bs) = self.signed_num()?;
            if b.0 == 0.0 {
                return Err(PErr("scale denominator is zero".into(), bs));
            }
            a.0 / b.0
        } else {
            a.0
        };
        Ok(v)
    }

    // ---- expressions ----

    fn expr(&mut self) -> PR<Expr> {
        self.depth += 1;
        if self.depth > 120 {
            return Err(PErr("expression nested too deeply".into(), self.span()));
        }
        let r = self.pipe();
        self.depth -= 1;
        r
    }

    fn pipe(&mut self) -> PR<Expr> {
        let mut lhs = self.or()?;
        while *self.peek() == T::Pipe {
            self.bump();
            let rhs = self.postfix()?;
            let span = sp(lhs.span, rhs.span);
            let first = Arg { name: None, value: lhs };
            lhs = match rhs.k {
                EK::Call(mut c) => {
                    c.args.insert(0, first);
                    ex(EK::Call(c), span)
                }
                EK::Ident(name) => ex(EK::Call(Box::new(Call { name, name_span: rhs.span, args: vec![first] })), span),
                _ => return Err(PErr("the right side of `|>` must be a function call".into(), rhs.span)),
            };
        }
        Ok(lhs)
    }

    fn bin(op: BinOp, l: Expr, r: Expr) -> Expr {
        let span = sp(l.span, r.span);
        ex(EK::Bin(op, Box::new(l), Box::new(r)), span)
    }

    fn or(&mut self) -> PR<Expr> {
        let mut l = self.and()?;
        while self.eat_word("or") {
            let r = self.and()?;
            l = Self::bin(BinOp::Or, l, r);
        }
        Ok(l)
    }

    fn and(&mut self) -> PR<Expr> {
        let mut l = self.not()?;
        while self.eat_word("and") {
            let r = self.not()?;
            l = Self::bin(BinOp::And, l, r);
        }
        Ok(l)
    }

    fn not(&mut self) -> PR<Expr> {
        if self.is_word("not") {
            let s = self.bump().span;
            let e = self.not()?;
            let span = sp(s, e.span);
            return Ok(ex(EK::Not(Box::new(e)), span));
        }
        self.cmp()
    }

    fn cmp(&mut self) -> PR<Expr> {
        let mut l = self.range()?;
        loop {
            let op = match self.peek() {
                T::EqEq => BinOp::Eq,
                T::Ne => BinOp::Ne,
                T::Lt => BinOp::Lt,
                T::Le => BinOp::Le,
                T::Gt => BinOp::Gt,
                T::Ge => BinOp::Ge,
                _ => break,
            };
            self.bump();
            let r = self.range()?;
            l = Self::bin(op, l, r);
        }
        Ok(l)
    }

    fn range(&mut self) -> PR<Expr> {
        let a = self.add()?;
        let incl = match self.peek() {
            T::DotDot => false,
            T::DotDotEq => true,
            _ => return Ok(a),
        };
        self.bump();
        let b = self.add()?;
        let span = sp(a.span, b.span);
        Ok(ex(EK::Range(Box::new(a), Box::new(b), incl), span))
    }

    fn add(&mut self) -> PR<Expr> {
        let mut l = self.mul()?;
        loop {
            let op = match self.peek() {
                T::Plus => BinOp::Add,
                T::Minus => BinOp::Sub,
                _ => break,
            };
            self.bump();
            let r = self.mul()?;
            l = Self::bin(op, l, r);
        }
        Ok(l)
    }

    fn mul(&mut self) -> PR<Expr> {
        let mut l = self.unary()?;
        loop {
            let op = match self.peek() {
                T::Star => BinOp::Mul,
                T::Slash => BinOp::Div,
                T::Percent => BinOp::Mod,
                T::Amp => BinOp::Inter,
                _ => break,
            };
            self.bump();
            let r = self.unary()?;
            l = Self::bin(op, l, r);
        }
        Ok(l)
    }

    fn unary(&mut self) -> PR<Expr> {
        if *self.peek() == T::Minus {
            let s = self.bump().span;
            self.depth += 1;
            if self.depth > 120 {
                return Err(PErr("expression nested too deeply".into(), s));
            }
            let e = self.unary()?;
            self.depth -= 1;
            let span = sp(s, e.span);
            return Ok(ex(EK::Neg(Box::new(e)), span));
        }
        self.power()
    }

    fn power(&mut self) -> PR<Expr> {
        let base = self.postfix()?;
        if *self.peek() == T::Caret {
            self.bump();
            let e = self.unary()?;
            return Ok(Self::bin(BinOp::Pow, base, e));
        }
        Ok(base)
    }

    fn postfix(&mut self) -> PR<Expr> {
        let mut e = self.primary()?;
        // Indexing needs the `[` directly after the value, so `f(x) [..]` is not an index.
        while *self.peek() == T::LBracket && self.span().start == e.span.end {
            self.bump();
            let i = self.expr()?;
            let end = self.expect(&T::RBracket)?;
            let span = sp(e.span, end);
            e = ex(EK::Index(Box::new(e), Box::new(i)), span);
        }
        Ok(e)
    }

    fn primary(&mut self) -> PR<Expr> {
        let tok = self.toks[self.p.min(self.toks.len() - 1)].clone();
        match tok.t {
            T::Num(v, u) => {
                self.bump();
                Ok(ex(EK::Num(v, u), tok.span))
            }
            T::Str(s) => {
                self.bump();
                Ok(ex(EK::Str(s), tok.span))
            }
            T::LParen => {
                self.bump();
                let e = self.expr()?;
                let end = self.expect(&T::RParen)?;
                Ok(Expr { k: e.k, span: sp(tok.span, end) })
            }
            T::LBracket => self.list(),
            T::LBrace => self.block(),
            T::Ident(name) => match name.as_str() {
                "true" | "false" => {
                    self.bump();
                    Ok(ex(EK::Bool(name == "true"), tok.span))
                }
                "if" => {
                    self.bump();
                    let c = self.expr()?;
                    self.expect_word("then")?;
                    let a = self.expr()?;
                    self.expect_word("else")?;
                    let b = self.expr()?;
                    let span = sp(tok.span, b.span);
                    Ok(ex(EK::If(Box::new(c), Box::new(a), Box::new(b)), span))
                }
                "sketch" if *self.peek_n(1) == T::LBrace => self.sketch(),
                "sketch" if matches!(self.peek_n(1), T::Ident(w) if w == "on") => self.sketch(),
                w if RESERVED.contains(&w) => {
                    Err(PErr(format!("unexpected keyword `{w}`"), tok.span))
                }
                _ => {
                    self.bump();
                    if *self.peek() == T::LParen {
                        let args = self.args()?;
                        let span = sp(tok.span, self.prev_span());
                        Ok(ex(EK::Call(Box::new(Call { name, name_span: tok.span, args })), span))
                    } else {
                        Ok(ex(EK::Ident(name), tok.span))
                    }
                }
            },
            other => Err(PErr(format!("expected an expression, found {}", describe(&other)), tok.span)),
        }
    }

    fn args(&mut self) -> PR<Vec<Arg>> {
        self.expect(&T::LParen)?;
        let mut args: Vec<Arg> = Vec::new();
        while *self.peek() != T::RParen {
            let named = matches!(self.peek(), T::Ident(_)) && *self.peek_n(1) == T::Eq;
            if named {
                let (n, _) = self.ident("an argument name")?;
                self.bump();
                let v = self.expr()?;
                args.push(Arg { name: Some(n), value: v });
            } else {
                let sp0 = self.span();
                let v = self.expr()?;
                if args.iter().any(|a| a.name.is_some()) {
                    return Err(PErr("positional argument after a named argument".into(), sp0));
                }
                args.push(Arg { name: None, value: v });
            }
            if !self.eat(&T::Comma) {
                break;
            }
        }
        self.expect(&T::RParen)?;
        Ok(args)
    }

    fn list(&mut self) -> PR<Expr> {
        let start = self.expect(&T::LBracket)?;
        if self.is_word("for") {
            self.bump();
            let (var, _) = self.ident("a loop variable")?;
            self.expect_word("in")?;
            let iter = self.expr()?;
            let filter = if self.eat_word("if") { Some(Box::new(self.expr()?)) } else { None };
            self.expect(&T::Colon)?;
            let body = self.expr()?;
            let end = self.expect(&T::RBracket)?;
            return Ok(ex(EK::Comp { var, iter: Box::new(iter), filter, body: Box::new(body) }, sp(start, end)));
        }
        let mut items = Vec::new();
        while *self.peek() != T::RBracket {
            items.push(self.expr()?);
            if !self.eat(&T::Comma) {
                break;
            }
        }
        let end = self.expect(&T::RBracket)?;
        Ok(ex(EK::List(items), sp(start, end)))
    }

    fn block(&mut self) -> PR<Expr> {
        let start = self.expect(&T::LBrace)?;
        let mut lets = Vec::new();
        loop {
            self.skip_seps();
            if self.is_word("let") {
                self.bump();
                let (n, ns) = self.ident("a name")?;
                self.expect(&T::Eq)?;
                let e = self.expr()?;
                lets.push((n, ns, e));
                continue;
            }
            if *self.peek() == T::RBrace {
                return Err(PErr("a block needs a final expression".into(), self.span()));
            }
            let last = self.expr()?;
            self.skip_seps();
            let end = self.expect(&T::RBrace)?;
            return Ok(ex(EK::Block(lets, Box::new(last)), sp(start, end)));
        }
    }

    fn sketch(&mut self) -> PR<Expr> {
        let start = self.bump().span;
        let mut plane = pm_core::SketchPlane::Xy;
        let mut offset = None;
        if matches!(self.peek(), T::Ident(w) if w == "on") {
            self.bump();
            let (p, ps) = self.ident("a plane (xy, xz or yz)")?;
            plane = match p.as_str() {
                "xy" => pm_core::SketchPlane::Xy,
                "xz" => pm_core::SketchPlane::Xz,
                "yz" => pm_core::SketchPlane::Yz,
                o => return Err(PErr(format!("unknown sketch plane `{o}` (xy, xz or yz)"), ps)),
            };
            if matches!(self.peek(), T::Ident(w) if w == "offset") {
                self.bump();
                offset = Some(self.expr()?);
            }
        }
        self.expect(&T::LBrace)?;
        let mut items = Vec::new();
        loop {
            self.skip_seps();
            if *self.peek() == T::RBrace {
                break;
            }
            let (mut w, mut ws) = self.ident("a sketch statement")?;
            let mut construction = false;
            if w == "construction" && matches!(self.peek(), T::Ident(n) if matches!(n.as_str(), "line" | "arc" | "circle")) {
                construction = true;
                (w, ws) = self.ident("line, arc or circle")?;
            }
            match w.as_str() {
                "point" => {
                    let name = self.ident("a point name")?;
                    self.expect(&T::Eq)?;
                    let at = self.expr()?;
                    items.push(SketchItem::Point { name, at });
                }
                "line" => {
                    let name = self.ident("a line name")?;
                    self.expect(&T::Eq)?;
                    let a = self.ident("a point name")?;
                    let b = self.ident("a point name")?;
                    items.push(SketchItem::Line { name, a, b, construction });
                }
                "arc" => {
                    let name = self.ident("an arc name")?;
                    self.expect(&T::Eq)?;
                    let center = self.ident("the center point")?;
                    let start = self.ident("the start point")?;
                    let end = self.ident("the end point")?;
                    items.push(SketchItem::Arc { name, center, start, end, construction });
                }
                "circle" => {
                    let name = self.ident("a circle name")?;
                    self.expect(&T::Eq)?;
                    let center = self.ident("the center point")?;
                    let r = self.expr()?;
                    items.push(SketchItem::Circle { name, center, r, construction });
                }
                _ => {
                    let mut refs = Vec::new();
                    while matches!(self.peek(), T::Ident(_)) {
                        refs.push(self.ident("a name")?);
                    }
                    let value = if self.eat(&T::Eq) { Some(self.expr()?) } else { None };
                    items.push(SketchItem::Con { kind: (w, ws), refs, value });
                }
            }
            if !matches!(self.peek(), T::Newline { .. } | T::Semi | T::RBrace) {
                return Err(PErr(format!("unexpected {} in sketch", describe(self.peek())), self.span()));
            }
        }
        let end = self.expect(&T::RBrace)?;
        let span = sp(start, end);
        Ok(ex(EK::Sketch(Box::new(SketchAst { plane, offset, items, span })), span))
    }
}
