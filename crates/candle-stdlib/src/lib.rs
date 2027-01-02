//! Candle standard library primitives.
//!
//! Every function here is a plain Rust `String`/`i64`/`bool` boundary so the
//! same implementation can be called from the native runtime (via `extern "C"`
//! wrappers in `candle-runtime`) and from the interpreter (which links this
//! crate directly). OS resources and platform calls are isolated behind that boundary.

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod agent;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod console;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod convolution;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod datetime;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod encode;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod fsx;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod hash;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod httpx;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod json;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod kv;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod mcp;
pub mod mcp_schema;
pub mod primitives;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod panum;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod processx;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod regexp;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod secret;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod socket;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod streamx;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod system;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod system_process;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod text;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub mod websocket;
