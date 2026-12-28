//! Names shared by declaration checking, operator resolution and both backends.
use crate::{AssignmentOperator as A, BinaryOperator as B, UnaryOperator as U};

/// Parser-generated name for an explicit interpolation specifier. An
/// unrelated global function named `format` must not capture this call.
pub const FORMAT_INTERPOLATION: &str = "$candle_format";

macro_rules! arithmetic {
    ($($variant:ident => $stem:literal),* $(,)?) => {
        pub fn assignment(op: A) -> Option<B> {
            match op {
                $(A::$variant => Some(B::$variant),)*
                A::Assign | A::NullCoalesce => None,
            }
        }
        pub fn inplace(op: A) -> Option<&'static str> {
            match op {
                $(A::$variant => Some(concat!("__i", $stem, "__")),)*
                A::Assign | A::NullCoalesce => None,
            }
        }
        pub fn binary(op: B) -> Option<&'static str> {
            Some(match op {
                $(B::$variant => concat!("__", $stem, "__"),)*
                B::Equal => "__eq__", B::NotEqual => "__ne__",
                B::Less => "__lt__", B::Greater => "__gt__",
                B::LessEqual => "__le__", B::GreaterEqual => "__ge__",
                B::LogicalAnd | B::LogicalOr => return None,
            })
        }
        pub fn reflected(op: B) -> Option<&'static str> {
            Some(match op {
                $(B::$variant => concat!("__r", $stem, "__"),)*
                B::Equal => "__eq__", B::NotEqual => "__ne__",
                B::Less => "__gt__", B::Greater => "__lt__",
                B::LessEqual => "__ge__", B::GreaterEqual => "__le__",
                B::LogicalAnd | B::LogicalOr => return None,
            })
        }
        pub const ARITHMETIC: &[A] = &[$(A::$variant,)*];
    }
}
arithmetic! {
    Add => "add", Subtract => "sub", Multiply => "mul", Divide => "div",
    Remainder => "mod", Power => "pow", FloorDivide => "floordiv",
    BitwiseAnd => "and", BitwiseOr => "or", BitwiseXor => "xor",
    ShiftLeft => "lshift", ShiftRight => "rshift", UnsignedShiftRight => "urshift",
}

pub fn unary(op: U) -> &'static str {
    match op {
        U::Negate => "__neg__",
        U::Positive => "__pos__",
        U::Not => "__not__",
        U::BitwiseNot => "__invert__",
        U::PreIncrement => "__inc__",
        U::PreDecrement => "__dec__",
    }
}
pub fn complement(op: B) -> Option<&'static str> {
    match op {
        B::Equal => Some("__ne__"),
        B::NotEqual => Some("__eq__"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arity {
    Exact(usize),
    Callable,
}

pub fn arity(name: &str) -> Option<Arity> {
    use Arity::*;
    Some(match name {
        "__neg__" | "__pos__" | "__not__" | "__invert__" | "__inc__" | "__dec__" | "__len__"
        | "__int__" | "__double__" | "__bool__" | "__hash__" | "__str__" | "__repr__"
        | "__iter__" | "__next__" => Exact(0),
        "__call__" => Callable,
        "__set__" => Exact(2),
        "__get__" | "__eq__" | "__ne__" | "__gt__" | "__lt__" | "__le__" | "__ge__"
        | "__contains__" | "__format__" => Exact(1),
        _ if ARITHMETIC.iter().any(|&a| {
            let b = assignment(a).unwrap();
            [binary(b), reflected(b), inplace(a)].contains(&Some(name))
        }) =>
        {
            Exact(1)
        }
        _ => return None,
    })
}
