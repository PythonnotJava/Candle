use std::{
    cell::RefCell,
    collections::HashMap,
    fmt,
    fs::File as OsFile,
    io::{Read, Seek, SeekFrom, Write},
    rc::Rc,
};

use candle_ast::*;

/// Wrapper for AtomicI64 that implements Clone, Debug, and PartialEq
/// (by comparing loaded values) so it can live inside the interpreter's Value enum.
#[derive(Debug)]
pub struct AtomicIntValue(pub std::sync::atomic::AtomicI64);