// Standard library primitives in the interpreter.
//
// Mirrors `crates/candle-stdlib/src/primitives.rs` (the native side): same
// names, same semantics, implemented by calling `candle-stdlib` directly so
// there is exactly one implementation of every primitive.

/// Returns `Some(value)` when `name` is a standard library primitive.
pub fn call_stdlib(
    name: &str,
    arguments: &[Value],
) -> Option<Result<Value, RuntimeError>> {
    if name.starts_with("stdCpu") {
        return Some(call_cpu(name, arguments));
    }
    use candle_stdlib::{datetime, encode, fsx, hash, json, processx, regexp};
    let text = |index: usize| -> Option<String> {
        match arguments.get(index) {
            Some(Value::String(value)) => Some(value.clone()),
            other => other.map(|value| value.to_string()),
        }
    };
    let integer = |index: usize| -> i64 {
        match arguments.get(index) {
            Some(Value::Int(value)) => *value,
            Some(Value::Double(value)) => *value as i64,
            Some(Value::Bool(value)) => i64::from(*value),
            _ => 0,
        }
    };
    let boolean = |index: usize| -> bool { integer(index) != 0 };
    let strings = |index: usize| -> Vec<String> {
        match arguments.get(index) {
            Some(Value::List(items)) => items
                .borrow()
                .iter()
                .map(|item| item.to_string())
                .collect(),
            Some(Value::String(single)) => single
                .split('\n')
                .filter(|part| !part.is_empty())
                .map(|part| part.to_string())
                .collect(),
            _ => Vec::new(),
        }
    };
    let list = |items: Vec<String>| -> Value {
        Value::list(items.into_iter().map(Value::String).collect())
    };

    let double = |i: usize| match arguments.get(i) {
        Some(Value::Double(x)) => *x,
        _ => integer(i) as f64,
    };
    let bytes = |i: usize| -> Vec<u8> {
        match arguments.get(i) {
            Some(Value::List(items)) => items.borrow().iter().map(|v| match v {
                Value::Int(n) => *n as u8,
                _ => 0,
            }).collect(),
            _ => Vec::new(),
        }
    };
    use candle_stdlib::text as std_text;
    let result = match name {
        "stdMcpStart" => Value::Int(candle_stdlib::mcp::start(&text(0)?, strings(1), true)),
        "stdMcpNext" => Value::String(candle_stdlib::mcp::next_call()),
        "stdMcpReply" => { candle_stdlib::mcp::reply(&text(0)?, boolean(1)); Value::Void },
        "stdMcpToken" => Value::String(candle_stdlib::mcp::token()),
        "stdMcpNow" => Value::Int(candle_stdlib::mcp::now()),
        "stdMcpProgress" => { candle_stdlib::mcp::progress(double(0), double(1), &text(2)?); Value::Void },
        "stdConsoleTerminal" => Value::Bool(candle_stdlib::console::is_terminal(integer(0))),
        "stdConsoleColor" => Value::Bool(candle_stdlib::console::supports_color(boolean(0))),
        "stdParallelMaxWorkers" => Value::Int(1),
        "stdSocketConnect" => Value::Int(candle_stdlib::socket::connect(&text(0)?, integer(1), integer(2))),
        "stdSocketBind" => Value::Int(candle_stdlib::socket::bind(&text(0)?, integer(1), integer(2), boolean(3))),
        "stdSocketAccept" => Value::Int(candle_stdlib::socket::accept(integer(0))),
        "stdSocketRead" => Value::list(candle_stdlib::socket::read(integer(0), integer(1), boolean(2)).into_iter().map(|b| Value::Int(b as i64)).collect()),
        "stdSocketWrite" => Value::Int(candle_stdlib::socket::write(integer(0), &bytes(1))),
        "stdSocketSendTo" => Value::Int(candle_stdlib::socket::send_to(integer(0), &text(1)?, integer(2), &bytes(3))),
        "stdSocketReceive" => Value::list(candle_stdlib::socket::receive(integer(0)).into_iter().map(|b| Value::Int(b as i64)).collect()),
        "stdSocketHost" => Value::String(candle_stdlib::socket::host(integer(0), integer(1))),
        "stdSocketPort" => Value::Int(candle_stdlib::socket::port(integer(0), integer(1))),
        "stdSocketSetTimeout" => Value::Bool(candle_stdlib::socket::set_timeout(integer(0), integer(1))),
        "stdSocketNoDelay" => Value::Bool(candle_stdlib::socket::no_delay(integer(0), boolean(1))),
        "stdSocketFinish" => Value::Bool(candle_stdlib::socket::finish(integer(0))),
        "stdSocketClose" => { candle_stdlib::socket::close(integer(0)); Value::Void },
        "stdSocketError" => Value::String(candle_stdlib::socket::error()),
        "stdSocketTimeoutError" => Value::Bool(candle_stdlib::socket::timeout_error()),
        "stdSocketOk" => Value::Bool(candle_stdlib::socket::ok()),
        "stringIndexOf" | "stringLastIndexOf" =>
            Value::Int(std_text::position(&text(0)?, &text(1)?, name == "stringLastIndexOf")),
        "stringReplaceAll" => Value::String(text(0)?.replace(&text(1)?, &text(2)?)),
        "stringReplaceFirst" => Value::String(text(0)?.replacen(&text(1)?, &text(2)?, 1)),
        "stringAsciiUpper" => Value::String(text(0)?.to_ascii_uppercase()),
        "stringAsciiLower" => Value::String(text(0)?.to_ascii_lowercase()),
        "stringSplit" => list(std_text::split(&text(0)?, &text(1)?)),
        "stringJoin" => Value::String(strings(0).join(&text(1)?)),
        "bytesFromRaw" => Value::list(text(0)?.chars().map(|c| Value::Int(c as u8 as i64)).collect()),
        "bytesToRaw" => Value::String(bytes(0).into_iter().map(char::from).collect()),
        "utf8Encode" => Value::list(text(0)?.bytes().map(|b| Value::Int(b as i64)).collect()),
        "utf8Decode" => Value::String(String::from_utf8_lossy(&bytes(0)).into_owned()),
        "utf8Len" => Value::Int(text(0)?.len() as i64),
        "utf8Valid" => Value::Bool(std::str::from_utf8(&bytes(0)).is_ok()),
        "formatInt" => Value::String(integer(0).to_string()),
        "formatDouble" => Value::String(std_text::format_double(double(0))),
        "parseIntOr" => Value::Int(std_text::parse_int_or(&text(0)?, integer(1), integer(2))),
        "parseDoubleOr" => Value::Double(text(0)?.trim().parse().unwrap_or(double(1))),
        // ---------------- WebSocket ----------------
        "stdWsConnect" => Value::Int(candle_stdlib::websocket::connect(&text(0)?, integer(1), integer(2))),
        "stdWsBind" => Value::Int(candle_stdlib::websocket::bind(&text(0)?, integer(1), integer(2), integer(3))),
        "stdWsPort" => Value::Int(candle_stdlib::websocket::port(integer(0))),
        "stdWsAccept" => Value::Int(candle_stdlib::websocket::accept(integer(0))),
        "stdWsOpen" => Value::Bool(candle_stdlib::websocket::is_open(integer(0))),
        "stdWsSendText" => Value::Bool(candle_stdlib::websocket::send_text(integer(0), text(1)?)),
        "stdWsSendBytes" => Value::Bool(candle_stdlib::websocket::send_bytes(integer(0), integer(1), bytes(2))),
        "stdWsReceive" => Value::String(candle_stdlib::websocket::receive(integer(0)).to_owned()),
        "stdWsTakeText" => Value::String(candle_stdlib::websocket::take_text()),
        "stdWsTakeBytes" => Value::list(candle_stdlib::websocket::take_bytes().into_iter().map(|b| Value::Int(i64::from(b))).collect()),
        "stdWsCloseCode" => Value::Int(candle_stdlib::websocket::close_code()),
        "stdWsClose" => Value::Bool(candle_stdlib::websocket::close(integer(0), integer(1), text(2)?)),
        "stdWsLastError" => Value::String(candle_stdlib::websocket::last_error()),

        // ---------------- JSON ----------------
        "jsonParse" => Value::Int(json::parse(&text(0)?)),
        "jsonRelease" => {
            json::release(integer(0));
            Value::Void
        }
        "jsonRoot" => Value::Int(json::root(integer(0))),
        "jsonPath" => Value::Int(json::path_at(
            integer(0),
            if integer(1) < 0 { json::root(integer(0)) } else { integer(1) },
            &text(2)?,
        )),
        "jsonChild" => Value::Int(json::child(integer(0), integer(1), &text(2)?)),
        "jsonAt" => Value::Int(json::at(integer(0), integer(1), integer(2))),
        "jsonCount" => Value::Int(json::count(integer(0), integer(1))),
        "jsonKind" => Value::Int(json::kind(integer(0), integer(1))),
        "jsonIsNull" => Value::Int(i64::from(json::is_null(integer(0), integer(1)))),
        "jsonAsString" => Value::String(json::as_string(integer(0), integer(1))),
        "jsonAsInt" => Value::Int(json::as_int(integer(0), integer(1))),
        "jsonAsDouble" => Value::Double(json::as_double(integer(0), integer(1))),
        "jsonAsBool" => Value::Int(i64::from(json::as_bool(integer(0), integer(1)))),
        "jsonStringify" => Value::String(json::stringify(integer(0), integer(1))),
        "jsonKeys" => list(json::keys(integer(0), integer(1))),
        "jsonQuote" => {
            let raw = text(0)?;
            let mut out = String::with_capacity(raw.len() + 2);
            out.push('"');
            for ch in raw.chars() {
                match ch {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    other if (other as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", other as u32)),
                    other => out.push(other),
                }
            }
            out.push('"');
            Value::String(out)
        }

        // ---------------- encodings ----------------
        "base64Encode" => Value::String(encode::base64_encode(text(0)?.as_bytes())),
        "base64Decode" => Value::String(
            String::from_utf8_lossy(&encode::base64_decode(&text(0)?)).into_owned(),
        ),
        "base64UrlEncode" => Value::String(encode::base64url_encode(text(0)?.as_bytes())),
        "hexEncode" => Value::String(encode::hex_encode(text(0)?.as_bytes())),
        "hexDecode" => {
            Value::String(String::from_utf8_lossy(&encode::hex_decode(&text(0)?)).into_owned())
        }
        "urlEncode" => Value::String(encode::url_encode(&text(0)?, false)),
        "urlEncodePath" => Value::String(encode::url_encode(&text(0)?, true)),
        "gzipText" => Value::String(encode::hex_encode(&encode::gzip(text(0)?.as_bytes()))),
        "gunzipText" => Value::String(String::from_utf8_lossy(&encode::gunzip(&encode::hex_decode(&text(0)?))).into_owned()),
        "urlDecode" => Value::String(encode::url_decode(&text(0)?)),

        // ---------------- hashing / ids ----------------
        "hashSha256" => Value::String(hash::sha256_hex(text(0)?.as_bytes())),
        "hashSha1" => Value::String(hash::sha1_hex(text(0)?.as_bytes())),
        "hashHmacSha256" => Value::String(hash::hmac_sha256_hex(
            text(0)?.as_bytes(),
            text(1)?.as_bytes(),
        )),
        "uuid4" => Value::String(hash::uuid_v4()),
        "rngInt" => Value::Int(hash::random_int(integer(0))),
        "rngDouble" => Value::Double(hash::random_double()),
        "rngSeed" => {
            hash::seed_random(integer(0));
            Value::Void
        }

        // ---------------- date / time ----------------
        "dateTimeField" => Value::Int(datetime::field(
            datetime::from_epoch_millis(integer(0), integer(1)),
            &text(2)?,
        )),
        "dateTimeFormat" => Value::String(datetime::format(integer(0), integer(1), &text(2)?)),
        "dateTimeParse" => Value::Int(datetime::parse_iso(&text(0)?)),

        // ---------------- regex ----------------
        "regexMatches" => Value::Int(i64::from(regexp::test(&text(0)?, &text(1)?))),
        "regexFind" => list(regexp::find(&text(0)?, &text(1)?)),
        "regexFindAll" => list(regexp::find_all(&text(0)?, &text(1)?)),
        "regexReplaceAll" => {
            Value::String(regexp::replace_all(&text(0)?, &text(1)?, &text(2)?))
        }
        "regexReplaceFirst" => {
            Value::String(regexp::replace_first(&text(0)?, &text(1)?, &text(2)?))
        }
        "regexSplit" => list(regexp::split(&text(0)?, &text(1)?, integer(2))),
        "regexCount" => Value::Int(regexp::count(&text(0)?, &text(1)?)),

        // ---------------- filesystem ----------------
        "fileReadText" => Value::String(fsx::read_text(&text(0)?)),
        "fileWriteText" => Value::Int(i64::from(fsx::write_text(&text(0)?, &text(1)?))),
        "fileAppendText" => Value::Int(i64::from(fsx::append_text(&text(0)?, &text(1)?))),
        "fileWriteBytes" => Value::Int(i64::from(candle_stdlib::fsx::write_bytes(&text(0)?, &text(1)?))),
        "fileReadBytes" => Value::String(candle_stdlib::fsx::read_bytes(&text(0)?)),
        "pathExists" => Value::Int(i64::from(fsx::exists(&text(0)?))),
        "pathIsDir" => Value::Int(i64::from(fsx::is_dir(&text(0)?))),
        "pathRename" => Value::Int(i64::from(fsx::rename(&text(0)?, &text(1)?))),
        "pathCopy" => Value::Int(i64::from(fsx::copy(&text(0)?, &text(1)?))),
        "pathDelete" => Value::Int(i64::from(fsx::delete(&text(0)?))),
        "pathSize" => Value::Int(fsx::stat(&text(0)?).size),
        "pathModified" => Value::Int(fsx::stat(&text(0)?).modified),
        "pathJoin" => Value::String(fsx::join(&text(0)?, &text(1)?)),
        "pathNormalize" => Value::String(fsx::normalize(&text(0)?)),
        "pathParent" => Value::String(fsx::parent(&text(0)?)),
        "pathBasename" => Value::String(fsx::basename(&text(0)?)),
        "pathExtname" => Value::String(fsx::extname(&text(0)?)),
        "pathWalk" => list(fsx::walk(&text(0)?, boolean(1), integer(2), false)),
        "pathGlob" => list(fsx::glob(&text(0)?, &text(1)?)),
        "fsGrep" => list(fsx::grep(&text(0)?, &text(1)?, None, true)),

        // ---------------- processes ----------------
        "execCommandEnv" => {
            let env_pairs: Vec<(String, String)> = text(3)?
                .lines()
                .filter(|line| !line.is_empty())
                .filter_map(|line| line.split_once('='))
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect();
            let result = processx::exec_ex(
                &text(0)?,
                &strings(1),
                &text(2)?,
                &env_pairs,
                integer(4),
                integer(5),
            );
            *interpreter_last_stdout().lock().unwrap() = result.stdout.clone();
            *interpreter_last_stderr().lock().unwrap() = result.stderr.clone();
            Value::Int(if result.timed_out { -2 } else { result.status })
        }
        "execCommand" => {
            let result = processx::exec(&text(0)?, &strings(1), &text(2)?, &[], -1);
            *interpreter_last_stdout().lock().unwrap() = result.stdout.clone();
            *interpreter_last_stderr().lock().unwrap() = result.stderr.clone();
            Value::Int(result.status)
        }
        "execCommandTimeout" => {
            let result = processx::exec(&text(0)?, &strings(1), &text(2)?, &[], integer(3));
            *interpreter_last_stdout().lock().unwrap() = result.stdout.clone();
            *interpreter_last_stderr().lock().unwrap() = result.stderr.clone();
            Value::Int(if result.timed_out { -2 } else { result.status })
        }
        "spawnProcess" => Value::Int(processx::spawn(&text(0)?, &strings(1), &text(2)?)),
        "spawnRunning" => Value::Int(processx::running(integer(0))),
        "spawnKill" => Value::Int(i64::from(processx::kill(integer(0)))),
        "cancelTokenNew" => Value::Int(processx::cancel_new()),
        "cancelTokenSignal" => {
            processx::cancel_signal(integer(0));
            Value::Void
        }
        "cancelTokenFlag" => Value::Int(i64::from(processx::cancel_flag(integer(0)))),
        "cancelTokenWait" => Value::Int(processx::cancel_wait(integer(0), integer(1))),
        "cancelTokenRelease" => {
            processx::cancel_release(integer(0));
            Value::Void
        }
        "lastStdout" => Value::String(interpreter_last_stdout().lock().unwrap().clone()),
        "lastStderr" => Value::String(interpreter_last_stderr().lock().unwrap().clone()),

        // ---------------- streaming HTTP ----------------
        "logWrite" => {
            candle_stdlib::agent::log::write(integer(0), &text(1)?);
            Value::Void
        }
        "logSetPath" => {
            candle_stdlib::agent::log::set_path(&text(0)?);
            Value::Void
        }
        "logSetLevel" => {
            candle_stdlib::agent::log::set_level(integer(0));
            Value::Void
        }
        "logLevel" => Value::Int(candle_stdlib::agent::log::level()),
        "diffUnified" => Value::String(candle_stdlib::agent::diffx::unified(&text(0)?, &text(1)?)),
        "diffChanged" => Value::Int(candle_stdlib::agent::diffx::changed(&text(0)?, &text(1)?)),
        "chanOpen" => Value::Int(candle_stdlib::agent::chan::open()),
        "chanSend" => Value::Int(i64::from(candle_stdlib::agent::chan::send(integer(0), &text(1)?))),
        "chanRecv" => Value::String(
            candle_stdlib::agent::chan::recv(integer(0), integer(1)).unwrap_or_default(),
        ),
        "chanPending" => Value::Int(candle_stdlib::agent::chan::pending(integer(0))),
        "chanClose" => {
            candle_stdlib::agent::chan::close(integer(0));
            Value::Void
        }
        "chanAlive" => Value::Int(i64::from(candle_stdlib::agent::chan::alive(integer(0)))),
        "tokensEstimate" => Value::Int(candle_stdlib::agent::tokens::estimate(&text(0)?)),
        "tokensTruncate" => {
            Value::String(candle_stdlib::agent::tokens::truncate(&text(0)?, integer(1)))
        }
        "kvLoad" => Value::Int(candle_stdlib::kv::load(&text(0)?)),
        "kvSave" => Value::Int(i64::from(candle_stdlib::kv::save(&text(0)?, &text(1)?))),
        "kvAppendLine" => Value::Int(i64::from(candle_stdlib::kv::append_line(
            &text(0)?,
            &text(1)?,
        ))),
        "kvReadLines" => list(candle_stdlib::kv::read_lines(&text(0)?)),
        "secretGet" => Value::String(candle_stdlib::secret::get(&text(0)?)),
        "secretSet" => Value::Int(i64::from(candle_stdlib::secret::set(
            &text(0)?,
            &text(1)?,
        ))),
        "secretDelete" => Value::Int(i64::from(candle_stdlib::secret::delete(&text(0)?))),
        "httpGetWithHeaders" => match candle_stdlib::httpx::get(&text(0)?, &text(1)?) {
            Ok(response) => Value::HttpResponse {
                status_code: response.status,
                headers: response.headers,
                body: response.body,
            },
            Err(error) => {
                return Some(Err(RuntimeError::typed("HttpException", error)));
            }
        },
        "httpDownload" => match candle_stdlib::httpx::download(&text(0)?, &text(1)?, &text(2)?, integer(3)) {
            Ok(size) => Value::Int(size),
            Err(error) => return Some(Err(RuntimeError::typed("HttpException", error))),
        },
        "httpGetTimeout" => match candle_stdlib::httpx::get_timeout(&text(0)?, &text(1)?, integer(2)) {
            Ok(response) => Value::HttpResponse {
                status_code: response.status,
                headers: response.headers,
                body: response.body,
            },
            Err(error) => return Some(Err(RuntimeError::typed("HttpException", error))),
        },
        "httpPostTimeout" => match candle_stdlib::httpx::post_timeout(&text(0)?, &text(1)?, &text(2)?, integer(3)) {
            Ok(response) => Value::HttpResponse {
                status_code: response.status,
                headers: response.headers,
                body: response.body,
            },
            Err(error) => return Some(Err(RuntimeError::typed("HttpException", error))),
        },
        "httpPostWithHeaders" => match candle_stdlib::httpx::post(&text(0)?, &text(1)?, &text(2)?) {
            Ok(response) => Value::HttpResponse {
                status_code: response.status,
                headers: response.headers,
                body: response.body,
            },
            Err(error) => {
                return Some(Err(RuntimeError::typed("HttpException", error)));
            }
        },
        "httpResponseStatus" => match arguments.first() {
            Some(Value::HttpResponse { status_code, .. }) => Value::Int(*status_code),
            _ => Value::Int(0),
        },
        "httpResponseBody" => match arguments.first() {
            Some(Value::HttpResponse { body, .. }) => Value::String(body.clone()),
            _ => Value::String(String::new()),
        },
        "httpResponseHeader" => {
            let name = text(1)?.to_ascii_lowercase();
            match arguments.first() {
                Some(Value::HttpResponse { headers, .. }) => Value::String(
                    headers
                        .iter()
                        .find(|(key, _)| key.to_ascii_lowercase() == name)
                        .map(|(_, value)| value.clone())
                        .unwrap_or_default(),
                ),
                _ => Value::String(String::new()),
            }
        }
        "httpStreamStartToken" => Value::Int(candle_stdlib::streamx::start_with_token(
            &text(0)?,
            "POST",
            &text(1)?,
            &text(2)?,
            integer(3),
        )),
        "httpStreamStartGetToken" => Value::Int(candle_stdlib::streamx::start_with_token(
            &text(0)?,
            "GET",
            "",
            &text(1)?,
            integer(2),
        )),
        "httpStreamPollChunk" => Value::String(candle_stdlib::streamx::poll_chunk(integer(0))),
        "httpStreamPendingChunks" => Value::Int(candle_stdlib::streamx::pending_chunks(integer(0))),
        "httpStreamStart" => Value::Int(std_stream_start(
            &text(0)?,
            "POST",
            &text(1)?,
            &text(2)?,
        )),
        "httpStreamStartGet" => Value::Int(std_stream_start(&text(0)?, "GET", "", &text(1)?)),
        "httpStreamPoll" => Value::String(std_stream_poll(integer(0))),
        "httpStreamPending" => Value::Int(std_stream_pending(integer(0))),
        "httpStreamDone" => Value::Int(i64::from(std_stream_done(integer(0)))),
        "httpStreamStop" => {
            std_stream_stop(integer(0));
            Value::Void
        }
        "httpStreamStatus" => Value::String(std_stream_status(integer(0))),
        "scipleSolveJson" => Value::String(candle_sciple::solve_json(&text(0)?)),
        "stdXmlOpen" => Value::Int(candle_xml::open(text(0)?, integer(1), integer(2), integer(3), integer(4))),
        "stdXmlRead" => Value::String(candle_xml::read(integer(0), integer(1))),
        "stdXmlClose" => { candle_xml::close(integer(0)); Value::Void },

        _ => return None,
    };
    Some(Ok(result))
}

// --- tiny stdio state used by the process primitives ---

fn interpreter_last_stdout() -> &'static std::sync::Mutex<String> {
    static LAST: std::sync::OnceLock<std::sync::Mutex<String>> = std::sync::OnceLock::new();
    LAST.get_or_init(|| std::sync::Mutex::new(String::new()))
}

fn interpreter_last_stderr() -> &'static std::sync::Mutex<String> {
    static LAST: std::sync::OnceLock<std::sync::Mutex<String>> = std::sync::OnceLock::new();
    LAST.get_or_init(|| std::sync::Mutex::new(String::new()))
}

// The streaming reader is process-wide in the native runtime; the interpreter
// keeps its own copy of the same logic in `candle-stdlib::streamx` so both
// backends share one implementation. See `std_stream_*` below.
fn std_stream_start(url: &str, method: &str, body: &str, headers: &str) -> i64 {
    candle_stdlib::streamx::start(url, method, body, headers)
}

fn std_stream_poll(handle: i64) -> String {
    candle_stdlib::streamx::poll(handle)
}

fn std_stream_pending(handle: i64) -> i64 {
    candle_stdlib::streamx::pending(handle)
}

fn std_stream_done(handle: i64) -> bool {
    candle_stdlib::streamx::done(handle)
}

fn std_stream_stop(handle: i64) {
    candle_stdlib::streamx::stop(handle)
}

fn std_stream_status(handle: i64) -> String {
    candle_stdlib::streamx::status(handle)
}
