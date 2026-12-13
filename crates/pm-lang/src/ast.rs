//! Syntax tree.
use pm_core::{Span, Unit};

#[derive(Clone, Debug)]
pub struct Expr {
    pub k: EK,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    /// `&`, intersection.
    Inter,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Debug)]
pub enum EK {
    Num(f64, Option<Unit>),
    Bool(bool),
    Str(String),
    List(Vec<Expr>),
    Ident(String),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Call(Box<Call>),
    Index(Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Block(Vec<(String, Span, Expr)>, Box<Expr>),
    Range(Box<Expr>, Box<Expr>, bool),
    Comp { var: String, iter: Box<Expr>, filter: Option<Box<Expr>>, body: Box<Expr> },
    Sketch(Box<SketchAst>),
}

#[derive(Clone, Debug)]
pub struct Call {
    pub name: String,
    pub name_span: Span,
    pub args: Vec<Arg>,
}

#[derive(Clone, Debug)]
pub struct Arg {
    pub name: Option<String>,
    pub value: Expr,
}

#[derive(Clone, Debug)]
pub struct SketchAst {
    pub plane: pm_core::SketchPlane,
    /// `offset <expr>` after `sketch on <plane>`.
    pub offset: Option<Expr>,
    pub items: Vec<SketchItem>,
    pub span: Span,
}

pub type NameRef = (String, Span);

#[derive(Clone, Debug)]
pub enum SketchItem {
    Point { name: NameRef, at: Expr },
    Line { name: NameRef, a: NameRef, b: NameRef, construction: bool },
    Arc { name: NameRef, center: NameRef, start: NameRef, end: NameRef, construction: bool },
    Circle { name: NameRef, center: NameRef, r: Expr, construction: bool },
    Con { kind: NameRef, refs: Vec<NameRef>, value: Option<Expr> },
}

#[derive(Clone, Debug)]
pub enum Lit {
    Num(f64, Option<Unit>),
    Bool(bool),
    Str(String),
}

#[derive(Clone, Debug)]
pub struct ParamAst {
    pub name: NameRef,
    pub lit: Lit,
    pub lit_span: Span,
    pub range: Option<RangeAst>,
    pub choices: Option<Vec<String>>,
    pub doc: String,
}

pub type NumLit = (f64, Option<Unit>);

#[derive(Clone, Debug)]
pub struct RangeAst {
    pub min: NumLit,
    pub max: NumLit,
    pub step: Option<NumLit>,
}

#[derive(Clone, Debug)]
pub struct FnAst {
    pub name: NameRef,
    pub params: Vec<(String, Option<Expr>)>,
    pub body: Expr,
}

#[derive(Clone, Debug)]
pub enum ViewMod {
    Hidden,
    NoDims,
    Label(Expr),
    Scale(f64),
}

#[derive(Clone, Debug)]
pub enum DItem {
    Title(Expr),
    Sheet(NameRef),
    Scale(f64),
    Style(NameRef),
    View { kind: NameRef, mods: Vec<ViewMod> },
    Section { label: NameRef, axis: NameRef, offset: Expr },
    Note(Expr),
}

#[derive(Clone, Debug)]
pub struct DrawingAst {
    pub name: NameRef,
    pub items: Vec<DItem>,
}

/// One statement of a `motion` block.
#[derive(Clone, Debug)]
pub enum MItem {
    /// `mechanism "name"`
    Mechanism(Expr),
    Duration(Expr),
    Fps(Expr),
    /// `drive <joint name> = <expr in t>`
    Drive { joint: Expr, value: Expr },
    /// `load <joint name> = <expr in t>`
    Load { joint: Expr, value: Expr },
    /// `load <joint> by <joint> over <period> = <expr in a>`: a load that follows joint `by`'s value.
    StateLoad { joint: Expr, by: Expr, over: Expr, value: Expr },
    /// `brake <joint> = <coefficient>`: a load of `-coefficient * rate` along the joint.
    Brake { joint: Expr, value: Expr },
    Kind(NameRef),
    /// `gravity [x, y, z]`; `None` is `gravity off`.
    Gravity(Option<Expr>),
}

#[derive(Clone, Debug)]
pub struct MotionAst {
    pub name: NameRef,
    /// Each statement with the span of its keyword.
    pub items: Vec<(Span, MItem)>,
}

#[derive(Clone, Debug)]
pub enum Item {
    Unit(Unit, Span),
    Param(ParamAst),
    Let { name: NameRef, expr: Expr },
    Fn(FnAst),
    Part { name: NameRef, expr: Expr },
    Assembly { name: NameRef, expr: Expr },
    Import { file: NameRef, alias: NameRef },
    Drawing(DrawingAst),
    Mechanism { name: NameRef, expr: Expr },
    Motion(MotionAst),
}
