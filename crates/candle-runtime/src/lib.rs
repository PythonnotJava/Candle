#![allow(unsafe_op_in_unsafe_fn)]

//! Candle native runtime: managed objects, UTF-8 String and mark-sweep GC.
//!
//! `unsafe_op_in_unsafe_fn` 在这里显式放开：`parts/` 下的 FFI 入口一律是
//! `unsafe extern "C" fn`，在 Rust 2024 edition 里函数体本身是“安全”的，
//! 逐条补 `unsafe {}` 只是噪音（22 条全是同一模式）。这个 crate 的契约就是
//! “调用方保证指针有效”，所以整 crate 统一放开、集中在这一行说明。

mod array_read;
#[cfg(feature = "devtools")]
mod devtools;
mod managed_string;
mod panum_matrix;
mod parallel_range;
mod parallel_signals;
use managed_string::ManagedString;

include!("parts/part_001_candleobject.rs");
include!("parts/part_002_send.rs");
include!("parts/part_003_scheduler.rs");
include!("parts/part_004_enter.rs");
include!("parts/part_005_drop.rs");
include!("parts/part_006_parallel_region_active.rs");
include!("parts/part_007_new.rs");
include!("parts/part_008_safepoint_barrier_poll.rs");
include!("parts/part_009_default.rs");
include!("parts/part_010_send.rs");
include!("parts/part_011_allocate.rs");
include!("parts/part_012_candle_rt_exception_report_unhandle.rs");
include!("parts/part_013_candle_rt_future_value.rs");
include!("parts/part_014_set_io_exception.rs");
include!("parts/part_015_http_failure.rs");
include!("parts/part_016_perform_http_request.rs");
include!("parts/part_017_correct_parallel_workers.rs");
include!("parts/part_018_test_lock.rs");
include!("parts/part_019_codegen_aliases.rs");
include!("parts/part_020_array.rs");  // Panum Array 支持
include!("parts/part_021_stdlib_bridge.rs");
include!("parts/part_022_stdlib_process.rs");
include!("parts/part_026_socket.rs");
include!("parts/part_025_sciple.rs");
include!("parts/part_026_xml.rs");
include!("parts/part_023_websocket.rs");
include!("parts/part_024_cpu.rs");
pub mod package_ffi;
