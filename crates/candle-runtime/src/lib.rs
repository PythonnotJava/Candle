//! Candle native runtime: managed objects, UTF-8 String and mark-sweep GC.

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
