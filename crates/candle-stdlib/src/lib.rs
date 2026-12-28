//! Candle standard library primitives.
//!
//! Every function here is a plain Rust `String`/`i64`/`bool` boundary so the
//! same implementation can be called from the native runtime (via `extern "C"`
//! wrappers in `candle-runtime`) and from the interpreter (which links this
//! crate directly). No unsafe, no globals: callers own all state.

pub mod agent;
pub mod console;
pub mod convolution;
pub mod datetime;
pub mod encode;
pub mod fsx;
pub mod hash;
pub mod httpx;
pub mod json;
pub mod kv;
pub mod mcp;
pub mod primitives;
pub mod processx;
pub mod regexp;
pub mod secret;
pub mod socket;
pub mod streamx;
pub mod text;
pub mod websocket;
