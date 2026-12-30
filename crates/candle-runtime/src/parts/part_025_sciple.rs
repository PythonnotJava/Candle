#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_sciple_solve(model: *mut CandleObject) -> *mut CandleObject {
    let input = std_string(model);
    // A long solve (or waiting for another SCIP call) must not block a GC
    // safepoint. Only the copied Rust string is borrowed while parked.
    heap_string(blocking_io(|| candle_sciple::solve_json(&input)))
}
