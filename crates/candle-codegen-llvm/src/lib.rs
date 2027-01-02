//! Textual LLVM IR backend for typed Candle IR.

mod fixed;
mod native_abi;
mod roots;
mod wasm;
pub use wasm::emit_wasm_llvm;
use roots::RootPlan;

include!("parts/part_001_emit_llvm.rs");
include!("parts/part_002_emit_instruction.rs");
include!("parts/part_003_collect_strings.rs");
include!("parts/part_004_error.rs");
include!("parts/part_005_emits_minimal_llvm_module.rs");
