//! The standard library primitive table.
//!
//! One list drives three places: the semantic checker (so a program may call
//! the name), CIR lowering (so the call becomes an `Instruction::Call` to the
//! runtime symbol) and the LLVM backend (the `declare` + call mapping) plus the
//! interpreter (which dispatches on the same name).
//!
//! Keeping it in one place matters: a primitive that is declared in the checker
//! but not lowered fails at CIR time with "unknown function", which is exactly
//! the class of bug that made `listDir` / `getenv` hard to extend before.

/// Parameter kinds understood by the table. `List` / `IntList` become the
/// specialized type ids of `List__String` / `List__Int` at lowering time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    Int,
    Double,
    Bool,
    String,
    StringList,
    IntList,
    DoubleList,
    Char,
    // Parallel callbacks have exact, non-nullable Function signatures. They
    // cross the runtime boundary as managed closure objects.
    IntTask,
    IntPairTask,
    IntMapper,
    IntReducer,
    DoubleMapper,
    DoubleReducer,
    /// Anything (the runtime decides); lowered as a pointer-sized value.
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ret {
    Void,
    Int,
    Double,
    Bool,
    String,
    Char,
    /// `List<String>` — needs the specialized `List__String` class id.
    StringList,
    /// `List<int>`.
    IntList,
    /// `List<double>`.
    DoubleList,
    /// The built-in `HttpResponse` class (owned object, class id from semantic).
    HttpResponse,
}

#[derive(Debug, Clone, Copy)]
pub struct Primitive {
    /// The Candle-visible name (what a program writes).
    pub name: &'static str,
    /// The `extern "C"` symbol in the runtime (or interpreter builtin key).
    pub symbol: &'static str,
    pub params: &'static [Param],
    pub ret: Ret,
}

const S: Param = Param::String;
const I: Param = Param::Int;
const D: Param = Param::Double;
const B: Param = Param::Bool;
const C: Param = Param::Char;
const Any: Param = Param::Any;

/// Every primitive exposed to Candle programs. Order is irrelevant.
///
/// Naming convention: `stdXxxYyy` — the `std` prefix keeps the language-level
/// primitives (which are not user importable modules) distinct from user
/// functions. `lib/core/*.candle` wraps most of them in a friendlier facade.
pub const PRIMITIVES: &[Primitive] = &[
    Primitive { name: "stdMcpStart", symbol: "candle_rt_mcp_start", params: &[S, Param::StringList], ret: Ret::Int },
    Primitive { name: "stdMcpNext", symbol: "candle_rt_mcp_next", params: &[], ret: Ret::String },
    Primitive { name: "stdMcpReply", symbol: "candle_rt_mcp_reply", params: &[S,B], ret: Ret::Void },
    Primitive { name: "stdMcpToken", symbol: "candle_rt_mcp_token", params: &[], ret: Ret::String },
    Primitive { name: "stdMcpNow", symbol: "candle_rt_mcp_now", params: &[], ret: Ret::Int },
    Primitive { name: "stdMcpProgress", symbol: "candle_rt_mcp_progress", params: &[D,D,S], ret: Ret::Void },
    Primitive { name: "stdConsoleTerminal", symbol: "candle_rt_std_console_terminal", params: &[I], ret: Ret::Bool },
    Primitive { name: "stdConsoleColor", symbol: "candle_rt_std_console_color", params: &[B], ret: Ret::Bool },
    // pkgs/cpu: feature detection, SIMD reductions and 64-bit operations.
    Primitive { name: "stdCpuArch", symbol: "candle_rt_cpu_arch", params: &[], ret: Ret::String },
    Primitive { name: "stdCpuLogicalCores", symbol: "candle_rt_cpu_logical_cores", params: &[], ret: Ret::Int },
    Primitive { name: "stdCpuFeatures", symbol: "candle_rt_cpu_features", params: &[], ret: Ret::StringList },
    Primitive { name: "stdCpuHas", symbol: "candle_rt_cpu_has", params: &[S], ret: Ret::Bool },
    Primitive { name: "stdCpuBackend", symbol: "candle_rt_cpu_backend", params: &[], ret: Ret::String },
    Primitive { name: "stdCpuLanes", symbol: "candle_rt_cpu_lanes", params: &[], ret: Ret::Int },
    Primitive { name: "stdCpuSum", symbol: "candle_rt_cpu_sum", params: &[Param::DoubleList], ret: Ret::Double },
    Primitive { name: "stdCpuNonzeroIndices", symbol: "candle_rt_cpu_nonzero_indices", params: &[Param::DoubleList], ret: Ret::IntList },
    Primitive { name: "stdCpuDot", symbol: "candle_rt_cpu_dot", params: &[Param::DoubleList, Param::DoubleList], ret: Ret::Double },
    Primitive { name: "stdCpuSquaredDistance", symbol: "candle_rt_cpu_squared_distance", params: &[Param::DoubleList, Param::DoubleList], ret: Ret::Double },
    Primitive { name: "stdCpuAdd", symbol: "candle_rt_cpu_add", params: &[Param::DoubleList, Param::DoubleList], ret: Ret::DoubleList },
    Primitive { name: "stdCpuSub", symbol: "candle_rt_cpu_sub", params: &[Param::DoubleList, Param::DoubleList], ret: Ret::DoubleList },
    Primitive { name: "stdCpuMul", symbol: "candle_rt_cpu_mul", params: &[Param::DoubleList, Param::DoubleList], ret: Ret::DoubleList },
    Primitive { name: "stdCpuDiv", symbol: "candle_rt_cpu_div", params: &[Param::DoubleList, Param::DoubleList], ret: Ret::DoubleList },
    Primitive { name: "stdCpuScale", symbol: "candle_rt_cpu_scale", params: &[Param::DoubleList, D], ret: Ret::DoubleList },
    Primitive { name: "stdCpuAxpy", symbol: "candle_rt_cpu_axpy", params: &[Param::DoubleList, D, Param::DoubleList], ret: Ret::DoubleList },
    Primitive { name: "stdCpuFill", symbol: "candle_rt_cpu_fill", params: &[I, D], ret: Ret::DoubleList },
    Primitive { name: "stdCpuAbs", symbol: "candle_rt_cpu_abs", params: &[Param::DoubleList], ret: Ret::DoubleList },
    Primitive { name: "stdCpuSqrt", symbol: "candle_rt_cpu_sqrt", params: &[Param::DoubleList], ret: Ret::DoubleList },
    Primitive { name: "stdCpuClamp", symbol: "candle_rt_cpu_clamp", params: &[Param::DoubleList, D, D], ret: Ret::DoubleList },
    Primitive { name: "stdCpuPopCount", symbol: "candle_rt_cpu_pop_count", params: &[I], ret: Ret::Int },
    Primitive { name: "stdCpuLeadingZeros", symbol: "candle_rt_cpu_leading_zeros", params: &[I], ret: Ret::Int },
    Primitive { name: "stdCpuTrailingZeros", symbol: "candle_rt_cpu_trailing_zeros", params: &[I], ret: Ret::Int },
    Primitive { name: "stdCpuRotateLeft", symbol: "candle_rt_cpu_rotate_left", params: &[I, I], ret: Ret::Int },
    Primitive { name: "stdCpuRotateRight", symbol: "candle_rt_cpu_rotate_right", params: &[I, I], ret: Ret::Int },
    Primitive { name: "stdCpuReverseBits", symbol: "candle_rt_cpu_reverse_bits", params: &[I], ret: Ret::Int },
    Primitive { name: "stdCpuByteSwap", symbol: "candle_rt_cpu_byte_swap", params: &[I], ret: Ret::Int },

    // Synchronous parallel regions. The worker team joins before returning.
    Primitive { name: "stdParallelMaxWorkers", symbol: "candle_rt_parallel_max_workers", params: &[], ret: Ret::Int },
    Primitive { name: "stdParallelForRange", symbol: "candle_rt_parallel_for_range", params: &[I, I, I, Param::IntTask], ret: Ret::Void },
    Primitive { name: "stdParallelForChunks", symbol: "candle_rt_parallel_for_chunks", params: &[I, I, I, Param::IntPairTask], ret: Ret::Void },
    Primitive { name: "stdParallelReduceInt", symbol: "candle_rt_parallel_reduce_int", params: &[I, I, I, Param::IntMapper, Param::IntReducer, I], ret: Ret::Int },
    Primitive { name: "stdParallelReduceDouble", symbol: "candle_rt_parallel_reduce_double", params: &[I, I, I, Param::DoubleMapper, Param::DoubleReducer, D], ret: Ret::Double },

    // Literal text, binary conversion and number formatting.
    Primitive { name: "stringIndexOf", symbol: "candle_rt_std_index_of", params: &[S, S], ret: Ret::Int },
    Primitive { name: "stringLastIndexOf", symbol: "candle_rt_std_last_index_of", params: &[S, S], ret: Ret::Int },
    Primitive { name: "stringReplaceAll", symbol: "candle_rt_std_replace_all", params: &[S, S, S], ret: Ret::String },
    Primitive { name: "stringReplaceFirst", symbol: "candle_rt_std_replace_first", params: &[S, S, S], ret: Ret::String },
    Primitive { name: "stringAsciiUpper", symbol: "candle_rt_std_ascii_upper", params: &[S], ret: Ret::String },
    Primitive { name: "stringAsciiLower", symbol: "candle_rt_std_ascii_lower", params: &[S], ret: Ret::String },
    Primitive { name: "stringSplit", symbol: "candle_rt_std_split", params: &[S, S], ret: Ret::StringList },
    Primitive { name: "stringJoin", symbol: "candle_rt_std_join", params: &[Param::StringList, S], ret: Ret::String },
    Primitive { name: "bytesFromRaw", symbol: "candle_rt_std_bytes_from_raw", params: &[S], ret: Ret::IntList },
    Primitive { name: "bytesToRaw", symbol: "candle_rt_std_bytes_to_raw", params: &[Param::IntList], ret: Ret::String },
    Primitive { name: "utf8Encode", symbol: "candle_rt_std_utf8_encode", params: &[S], ret: Ret::IntList },
    Primitive { name: "utf8Decode", symbol: "candle_rt_std_utf8_decode", params: &[Param::IntList], ret: Ret::String },
    Primitive { name: "utf8Len", symbol: "candle_rt_std_utf8_len", params: &[S], ret: Ret::Int },
    Primitive { name: "utf8Valid", symbol: "candle_rt_std_utf8_valid", params: &[Param::IntList], ret: Ret::Bool },
    Primitive { name: "formatInt", symbol: "candle_rt_std_format_int", params: &[I], ret: Ret::String },
    Primitive { name: "formatDouble", symbol: "candle_rt_std_format_double", params: &[D], ret: Ret::String },
    Primitive { name: "parseIntOr", symbol: "candle_rt_std_parse_int_or", params: &[S, I, I], ret: Ret::Int },
    Primitive { name: "parseDoubleOr", symbol: "candle_rt_std_parse_double_or", params: &[S, D], ret: Ret::Double },

    // ---------------- WebSocket ----------------
    Primitive { name: "stdWsConnect", symbol: "candle_rt_std_ws_connect", params: &[S, I, I], ret: Ret::Int },
    Primitive { name: "stdWsBind", symbol: "candle_rt_std_ws_bind", params: &[S, I, I, I], ret: Ret::Int },
    Primitive { name: "stdWsPort", symbol: "candle_rt_std_ws_port", params: &[I], ret: Ret::Int },
    Primitive { name: "stdWsAccept", symbol: "candle_rt_std_ws_accept", params: &[I], ret: Ret::Int },
    Primitive { name: "stdWsOpen", symbol: "candle_rt_std_ws_open", params: &[I], ret: Ret::Bool },
    Primitive { name: "stdWsSendText", symbol: "candle_rt_std_ws_send_text", params: &[I, S], ret: Ret::Bool },
    Primitive { name: "stdWsSendBytes", symbol: "candle_rt_std_ws_send_bytes", params: &[I, I, Param::IntList], ret: Ret::Bool },
    Primitive { name: "stdWsReceive", symbol: "candle_rt_std_ws_receive", params: &[I], ret: Ret::String },
    Primitive { name: "stdWsTakeText", symbol: "candle_rt_std_ws_take_text", params: &[], ret: Ret::String },
    Primitive { name: "stdWsTakeBytes", symbol: "candle_rt_std_ws_take_bytes", params: &[], ret: Ret::IntList },
    Primitive { name: "stdWsCloseCode", symbol: "candle_rt_std_ws_close_code", params: &[], ret: Ret::Int },
    Primitive { name: "stdWsClose", symbol: "candle_rt_std_ws_close", params: &[I, I, S], ret: Ret::Bool },
    Primitive { name: "stdWsLastError", symbol: "candle_rt_std_ws_last_error", params: &[], ret: Ret::String },

    // ---------------- JSON ----------------
    Primitive { name: "jsonParse", symbol: "candle_rt_std_json_parse", params: &[S], ret: Ret::Int },
    Primitive { name: "jsonRelease", symbol: "candle_rt_std_json_release", params: &[I], ret: Ret::Void },
    Primitive { name: "jsonRoot", symbol: "candle_rt_std_json_root", params: &[I], ret: Ret::Int },
    Primitive { name: "jsonPath", symbol: "candle_rt_std_json_path", params: &[I, I, S], ret: Ret::Int },
    Primitive { name: "jsonChild", symbol: "candle_rt_std_json_child", params: &[I, I, S], ret: Ret::Int },
    Primitive { name: "jsonAt", symbol: "candle_rt_std_json_at", params: &[I, I, I], ret: Ret::Int },
    Primitive { name: "jsonCount", symbol: "candle_rt_std_json_count", params: &[I, I], ret: Ret::Int },
    Primitive { name: "jsonKind", symbol: "candle_rt_std_json_kind", params: &[I, I], ret: Ret::Int },
    Primitive { name: "jsonIsNull", symbol: "candle_rt_std_json_is_null", params: &[I, I], ret: Ret::Int },
    Primitive { name: "jsonAsString", symbol: "candle_rt_std_json_as_string", params: &[I, I], ret: Ret::String },
    Primitive { name: "jsonAsInt", symbol: "candle_rt_std_json_as_int", params: &[I, I], ret: Ret::Int },
    Primitive { name: "jsonAsDouble", symbol: "candle_rt_std_json_as_double", params: &[I, I], ret: Ret::Double },
    Primitive { name: "jsonAsBool", symbol: "candle_rt_std_json_as_bool", params: &[I, I], ret: Ret::Int },
    Primitive { name: "jsonStringify", symbol: "candle_rt_std_json_stringify", params: &[I, I], ret: Ret::String },
    Primitive { name: "jsonKeys", symbol: "candle_rt_std_json_keys", params: &[I, I], ret: Ret::StringList },
    Primitive { name: "jsonQuote", symbol: "candle_rt_std_json_quote", params: &[S], ret: Ret::String },

    // ---------------- encodings ----------------
    Primitive { name: "base64Encode", symbol: "candle_rt_std_base64_encode", params: &[S], ret: Ret::String },
    Primitive { name: "base64Decode", symbol: "candle_rt_std_base64_decode", params: &[S], ret: Ret::String },
    Primitive { name: "base64UrlEncode", symbol: "candle_rt_std_base64url_encode", params: &[S], ret: Ret::String },
    Primitive { name: "hexEncode", symbol: "candle_rt_std_hex_encode", params: &[S], ret: Ret::String },
    Primitive { name: "hexDecode", symbol: "candle_rt_std_hex_decode", params: &[S], ret: Ret::String },
    Primitive { name: "urlEncode", symbol: "candle_rt_std_url_encode", params: &[S], ret: Ret::String },
    Primitive { name: "urlEncodePath", symbol: "candle_rt_std_url_encode_path", params: &[S], ret: Ret::String },
    Primitive { name: "gzipText", symbol: "candle_rt_std_gzip", params: &[S], ret: Ret::String },
    Primitive { name: "gunzipText", symbol: "candle_rt_std_gunzip", params: &[S], ret: Ret::String },
    Primitive { name: "urlDecode", symbol: "candle_rt_std_url_decode", params: &[S], ret: Ret::String },

    // ---------------- hashing / ids ----------------
    Primitive { name: "hashSha256", symbol: "candle_rt_std_sha256", params: &[S], ret: Ret::String },
    Primitive { name: "hashSha1", symbol: "candle_rt_std_sha1", params: &[S], ret: Ret::String },
    Primitive { name: "hashHmacSha256", symbol: "candle_rt_std_hmac_sha256", params: &[S, S], ret: Ret::String },
    Primitive { name: "uuid4", symbol: "candle_rt_std_uuid", params: &[], ret: Ret::String },
    Primitive { name: "rngInt", symbol: "candle_rt_std_random_int", params: &[I], ret: Ret::Int },
    Primitive { name: "rngDouble", symbol: "candle_rt_std_random_double", params: &[], ret: Ret::Double },
    Primitive { name: "rngSeed", symbol: "candle_rt_std_random_seed", params: &[I], ret: Ret::Void },

    // ---------------- date / time ----------------
    Primitive { name: "dateTimeField", symbol: "candle_rt_std_datetime_field", params: &[I, I, S], ret: Ret::Int },
    Primitive { name: "dateTimeFormat", symbol: "candle_rt_std_datetime_format", params: &[I, I, S], ret: Ret::String },
    Primitive { name: "dateTimeParse", symbol: "candle_rt_std_datetime_parse", params: &[S], ret: Ret::Int },

    // ---------------- regex ----------------
    Primitive { name: "regexMatches", symbol: "candle_rt_std_regex_test", params: &[S, S], ret: Ret::Int },
    Primitive { name: "regexFind", symbol: "candle_rt_std_regex_find", params: &[S, S], ret: Ret::StringList },
    Primitive { name: "regexFindAll", symbol: "candle_rt_std_regex_find_all", params: &[S, S], ret: Ret::StringList },
    Primitive { name: "regexReplaceAll", symbol: "candle_rt_std_regex_replace_all", params: &[S, S, S], ret: Ret::String },
    Primitive { name: "regexReplaceFirst", symbol: "candle_rt_std_regex_replace_first", params: &[S, S, S], ret: Ret::String },
    Primitive { name: "regexSplit", symbol: "candle_rt_std_regex_split", params: &[S, S, I], ret: Ret::StringList },
    Primitive { name: "regexCount", symbol: "candle_rt_std_regex_count", params: &[S, S], ret: Ret::Int },

    // ---------------- filesystem ----------------
    Primitive { name: "fileReadText", symbol: "candle_rt_std_file_read_text", params: &[S], ret: Ret::String },
    Primitive { name: "fileWriteText", symbol: "candle_rt_std_file_write_text", params: &[S, S], ret: Ret::Int },
    Primitive { name: "fileAppendText", symbol: "candle_rt_std_file_append_text", params: &[S, S], ret: Ret::Int },
    Primitive { name: "fileWriteBytes", symbol: "candle_rt_std_file_write_bytes", params: &[S, S], ret: Ret::Int },
    Primitive { name: "fileReadBytes", symbol: "candle_rt_std_file_read_bytes", params: &[S], ret: Ret::String },
    Primitive { name: "pathExists", symbol: "candle_rt_std_path_exists", params: &[S], ret: Ret::Int },
    Primitive { name: "pathIsDir", symbol: "candle_rt_std_path_is_dir", params: &[S], ret: Ret::Int },
    Primitive { name: "pathRename", symbol: "candle_rt_std_path_rename", params: &[S, S], ret: Ret::Int },
    Primitive { name: "pathCopy", symbol: "candle_rt_std_path_copy", params: &[S, S], ret: Ret::Int },
    Primitive { name: "pathDelete", symbol: "candle_rt_std_path_delete", params: &[S], ret: Ret::Int },
    Primitive { name: "pathSize", symbol: "candle_rt_std_path_size", params: &[S], ret: Ret::Int },
    Primitive { name: "pathModified", symbol: "candle_rt_std_path_modified", params: &[S], ret: Ret::Int },
    Primitive { name: "pathJoin", symbol: "candle_rt_std_path_join", params: &[S, S], ret: Ret::String },
    Primitive { name: "pathNormalize", symbol: "candle_rt_std_path_normalize", params: &[S], ret: Ret::String },
    Primitive { name: "pathParent", symbol: "candle_rt_std_path_parent", params: &[S], ret: Ret::String },
    Primitive { name: "pathBasename", symbol: "candle_rt_std_path_basename", params: &[S], ret: Ret::String },
    Primitive { name: "pathExtname", symbol: "candle_rt_std_path_extname", params: &[S], ret: Ret::String },
    Primitive { name: "pathWalk", symbol: "candle_rt_std_path_walk", params: &[S, I, I], ret: Ret::StringList },
    Primitive { name: "pathGlob", symbol: "candle_rt_std_path_glob", params: &[S, S], ret: Ret::StringList },
    Primitive { name: "fsGrep", symbol: "candle_rt_std_fs_grep", params: &[S, S], ret: Ret::StringList },

    // TCP sockets, listeners and UDP datagrams.
    Primitive { name: "stdSocketConnect", symbol: "candle_rt_std_socket_connect", params: &[S, I, I], ret: Ret::Int },
    Primitive { name: "stdSocketBind", symbol: "candle_rt_std_socket_bind", params: &[S, I, I, B], ret: Ret::Int },
    Primitive { name: "stdSocketAccept", symbol: "candle_rt_std_socket_accept", params: &[I], ret: Ret::Int },
    Primitive { name: "stdSocketRead", symbol: "candle_rt_std_socket_read", params: &[I, I, B], ret: Ret::IntList },
    Primitive { name: "stdSocketWrite", symbol: "candle_rt_std_socket_write", params: &[I, Param::IntList], ret: Ret::Int },
    Primitive { name: "stdSocketSendTo", symbol: "candle_rt_std_socket_send_to", params: &[I, S, I, Param::IntList], ret: Ret::Int },
    Primitive { name: "stdSocketReceive", symbol: "candle_rt_std_socket_receive", params: &[I], ret: Ret::IntList },
    Primitive { name: "stdSocketHost", symbol: "candle_rt_std_socket_host", params: &[I, I], ret: Ret::String },
    Primitive { name: "stdSocketPort", symbol: "candle_rt_std_socket_port", params: &[I, I], ret: Ret::Int },
    Primitive { name: "stdSocketSetTimeout", symbol: "candle_rt_std_socket_set_timeout", params: &[I, I], ret: Ret::Bool },
    Primitive { name: "stdSocketNoDelay", symbol: "candle_rt_std_socket_no_delay", params: &[I, B], ret: Ret::Bool },
    Primitive { name: "stdSocketFinish", symbol: "candle_rt_std_socket_finish", params: &[I], ret: Ret::Bool },
    Primitive { name: "stdSocketClose", symbol: "candle_rt_std_socket_close", params: &[I], ret: Ret::Void },
    Primitive { name: "stdSocketError", symbol: "candle_rt_std_socket_error", params: &[], ret: Ret::String },
    Primitive { name: "stdSocketTimeoutError", symbol: "candle_rt_std_socket_timeout_error", params: &[], ret: Ret::Bool },
    Primitive { name: "stdSocketOk", symbol: "candle_rt_std_socket_ok", params: &[], ret: Ret::Bool },

    // ---------------- processes ----------------
    Primitive { name: "execCommand", symbol: "candle_rt_std_exec", params: &[S, S, S], ret: Ret::Int },
    Primitive { name: "execCommandEnv", symbol: "candle_rt_std_exec_env", params: &[S, S, S, S, I, I], ret: Ret::Int },
    Primitive { name: "execCommandTimeout", symbol: "candle_rt_std_exec_timeout", params: &[S, S, S, I], ret: Ret::Int },
    Primitive { name: "spawnProcess", symbol: "candle_rt_std_spawn", params: &[S, S, S], ret: Ret::Int },
    Primitive { name: "spawnRunning", symbol: "candle_rt_std_spawn_running", params: &[I], ret: Ret::Int },
    Primitive { name: "spawnKill", symbol: "candle_rt_std_spawn_kill", params: &[I], ret: Ret::Int },
    Primitive { name: "cancelTokenNew", symbol: "candle_rt_std_cancel_new", params: &[], ret: Ret::Int },
    Primitive { name: "cancelTokenSignal", symbol: "candle_rt_std_cancel_signal", params: &[I], ret: Ret::Void },
    Primitive { name: "cancelTokenFlag", symbol: "candle_rt_std_cancel_flag", params: &[I], ret: Ret::Int },
    Primitive { name: "cancelTokenWait", symbol: "candle_rt_std_cancel_wait", params: &[I, I], ret: Ret::Int },
    Primitive { name: "cancelTokenRelease", symbol: "candle_rt_std_cancel_release", params: &[I], ret: Ret::Void },
    Primitive { name: "lastStdout", symbol: "candle_rt_std_last_stdout", params: &[], ret: Ret::String },
    Primitive { name: "lastStderr", symbol: "candle_rt_std_last_stderr", params: &[], ret: Ret::String },

    // ---------------- persistent key/value + credentials ----------------
    Primitive { name: "kvLoad", symbol: "candle_rt_std_kv_load", params: &[S], ret: Ret::Int },
    Primitive { name: "kvSave", symbol: "candle_rt_std_kv_save", params: &[S, S], ret: Ret::Int },
    Primitive { name: "kvAppendLine", symbol: "candle_rt_std_kv_append_line", params: &[S, S], ret: Ret::Int },
    Primitive { name: "kvReadLines", symbol: "candle_rt_std_kv_read_lines", params: &[S], ret: Ret::StringList },
    Primitive { name: "secretGet", symbol: "candle_rt_std_secret_get", params: &[S], ret: Ret::String },
    Primitive { name: "secretSet", symbol: "candle_rt_std_secret_set", params: &[S, S], ret: Ret::Int },
    Primitive { name: "secretDelete", symbol: "candle_rt_std_secret_delete", params: &[S], ret: Ret::Int },

    // ---------------- one-shot HTTP with headers ----------------
    Primitive { name: "httpGetWithHeaders", symbol: "candle_rt_std_http_get", params: &[S, S], ret: Ret::HttpResponse },
    Primitive { name: "httpPostWithHeaders", symbol: "candle_rt_std_http_post", params: &[S, S, S], ret: Ret::HttpResponse },
    Primitive { name: "httpGetTimeout", symbol: "candle_rt_std_http_get_timeout", params: &[S, S, I], ret: Ret::HttpResponse },
    Primitive { name: "httpDownload", symbol: "candle_rt_std_http_download", params: &[S, S, S, I], ret: Ret::Int },
    Primitive { name: "httpPostTimeout", symbol: "candle_rt_std_http_post_timeout", params: &[S, S, S, I], ret: Ret::HttpResponse },
    Primitive { name: "httpResponseStatus", symbol: "candle_rt_std_http_response_status", params: &[Any, ], ret: Ret::Int },
    Primitive { name: "httpResponseBody", symbol: "candle_rt_std_http_response_body", params: &[Any, ], ret: Ret::String },
    Primitive { name: "httpResponseHeader", symbol: "candle_rt_std_http_response_header", params: &[Any, S], ret: Ret::String },

    // ---------------- logging / diff / channels / token budget ----------------
    Primitive { name: "logWrite", symbol: "candle_rt_std_log_write", params: &[I, S], ret: Ret::Void },
    Primitive { name: "logSetPath", symbol: "candle_rt_std_log_set_path", params: &[S], ret: Ret::Void },
    Primitive { name: "logSetLevel", symbol: "candle_rt_std_log_set_level", params: &[I], ret: Ret::Void },
    Primitive { name: "logLevel", symbol: "candle_rt_std_log_level", params: &[], ret: Ret::Int },
    Primitive { name: "diffUnified", symbol: "candle_rt_std_diff_unified", params: &[S, S], ret: Ret::String },
    Primitive { name: "diffChanged", symbol: "candle_rt_std_diff_changed", params: &[S, S], ret: Ret::Int },
    Primitive { name: "chanOpen", symbol: "candle_rt_std_chan_open", params: &[], ret: Ret::Int },
    Primitive { name: "chanSend", symbol: "candle_rt_std_chan_send", params: &[I, S], ret: Ret::Int },
    Primitive { name: "chanRecv", symbol: "candle_rt_std_chan_recv", params: &[I, I], ret: Ret::String },
    Primitive { name: "chanPending", symbol: "candle_rt_std_chan_pending", params: &[I], ret: Ret::Int },
    Primitive { name: "chanClose", symbol: "candle_rt_std_chan_close", params: &[I], ret: Ret::Void },
    Primitive { name: "chanAlive", symbol: "candle_rt_std_chan_alive", params: &[I], ret: Ret::Int },
    Primitive { name: "tokensEstimate", symbol: "candle_rt_std_tokens_estimate", params: &[S], ret: Ret::Int },
    Primitive { name: "tokensTruncate", symbol: "candle_rt_std_tokens_truncate", params: &[S, I], ret: Ret::String },

    // ---------------- streaming HTTP (SSE) ----------------
    Primitive { name: "httpStreamStart", symbol: "candle_rt_std_http_stream_start", params: &[S, S, S], ret: Ret::Int },
    Primitive { name: "httpStreamStartGet", symbol: "candle_rt_std_http_stream_start_get", params: &[S, S], ret: Ret::Int },
    Primitive { name: "httpStreamPoll", symbol: "candle_rt_std_http_stream_poll", params: &[I], ret: Ret::String },
    Primitive { name: "httpStreamPollChunk", symbol: "candle_rt_std_http_stream_poll_chunk", params: &[I], ret: Ret::String },
    Primitive { name: "httpStreamPendingChunks", symbol: "candle_rt_std_http_stream_pending_chunks", params: &[I], ret: Ret::Int },
    Primitive { name: "httpStreamPending", symbol: "candle_rt_std_http_stream_pending", params: &[I], ret: Ret::Int },
    Primitive { name: "httpStreamDone", symbol: "candle_rt_std_http_stream_done", params: &[I], ret: Ret::Int },
    Primitive { name: "httpStreamStop", symbol: "candle_rt_std_http_stream_stop", params: &[I], ret: Ret::Void },
    Primitive { name: "httpStreamStartToken", symbol: "candle_rt_std_http_stream_start_token", params: &[S, S, S, I], ret: Ret::Int },
    Primitive { name: "httpStreamStartGetToken", symbol: "candle_rt_std_http_stream_start_get_token", params: &[S, S, I], ret: Ret::Int },
    Primitive { name: "httpStreamStatus", symbol: "candle_rt_std_http_stream_status", params: &[I], ret: Ret::String },

    // ---------------- sciple package ----------------
    Primitive { name: "scipleSolveJson", symbol: "candle_rt_sciple_solve", params: &[S], ret: Ret::String },

    // ---------------- XML package ----------------
    Primitive { name: "stdXmlOpen", symbol: "candle_rt_xml_open", params: &[S, I, I, I, I], ret: Ret::Int },
    Primitive { name: "stdXmlRead", symbol: "candle_rt_xml_read", params: &[I, I], ret: Ret::String },
    Primitive { name: "stdXmlClose", symbol: "candle_rt_xml_close", params: &[I], ret: Ret::Void },
];

/// Looks a primitive up by its Candle-visible name.
pub fn primitive(name: &str) -> Option<&'static Primitive> {
    PRIMITIVES.iter().find(|entry| entry.name == name)
}

pub fn is_primitive(name: &str) -> bool {
    primitive(name).is_some()
}
