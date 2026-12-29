#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_xml_open(
    source: *mut CandleObject,
    mode: i64,
    depth: i64,
    nodes: i64,
    bytes: i64,
) -> i64 {
    let source = std_string(source);
    blocking_io(|| candle_xml::open(source, mode, depth, nodes, bytes))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_xml_read(id: i64, batch: i64) -> *mut CandleObject {
    heap_string(blocking_io(|| candle_xml::read(id, batch)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_xml_close(id: i64) {
    candle_xml::close(id);
}
