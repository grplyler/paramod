use crate::Span;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Num(f64),
    Bool(bool),
    Str(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ParamKind {
    Number { min: Option<f64>, max: Option<f64>, step: Option<f64> },
    Bool,
    Choice(Vec<String>),
    Text,
}

/// A `param` declaration. `value` is the literal currently in the source; editing a param rewrites
/// the literal at `value_span` and re-evaluates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub value: Value,
    pub kind: ParamKind,
    pub doc: String,
    pub value_span: Span,
}
