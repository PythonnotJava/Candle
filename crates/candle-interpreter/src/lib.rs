//! Reference tree-walking interpreter for Candle MVP 0.

pub use candle_wasm::is_wasm_primitive;

include!("parts/part_001_atomicintvalue.rs");
include!("parts/part_002_clone.rs");
include!("parts/part_003_eq.rs");
include!("parts/part_004_value.rs");
include!("parts/part_005_eq.rs");
include!("parts/part_006_fmt.rs");
include!("parts/part_007_runtimeerror.rs");
include!("parts/part_008_new.rs");
include!("parts/part_009_fmt.rs");
include!("parts/part_010_std_error_error.rs");
include!("parts/part_011_execute.rs");
include!("parts/part_012_new.rs");
include!("parts/part_013_execute_statement.rs");
include!("parts/part_014_evaluate.rs");
mod scheduler;
use scheduler::{FutureHandle, World};
include!("operators.rs");
include!("places.rs");
include!("parts/part_015_evaluate_unary.rs");
include!("parts/part_016_decode_interpreter_text.rs");
include!("parts/part_017_run.rs");
include!("parts/part_018_array.rs");
include!("parts/part_019_stdlib_dispatch.rs");
include!("parts/part_020_parallel.rs");
include!("parts/part_022_cpu.rs");
mod package_ffi;
