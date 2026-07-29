use std::collections::{HashMap, HashSet};

use candle_ast::*;
use candle_diagnostics::Diagnostic;
use candle_source::Span;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Int,
    Double,
    Bool,
    Char,
    String,
    Void,
    Null,
    Nullable(Box<Type>),
    Class(String, Vec<Type>),
    TypeParameter(String),
    Function {
        return_type: Box<Type>,
        parameters: Vec<Type>,
    },
    Error,
}

