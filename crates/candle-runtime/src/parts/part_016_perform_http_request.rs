fn perform_http_request(
    method: &str,
    url: *mut CandleObject,
    body: Option<Vec<u8>>,
    content_type: Option<String>,
) -> Result<(i64, Vec<(Vec<u8>, Vec<u8>)>, Vec<u8>), String> {
    let url = managed_string_bytes(url)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(|| "HTTP URL must be UTF-8".to_owned())?;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("HTTP URL must use http:// or https://".into());
    }
    let mut command = std::process::Command::new("curl");
    command.args([
        "--silent",
        "--show-error",
        "--include",
        "--max-redirs",
        "0",
        "--request",
        method,
    ]);
    if let Some(content_type) = content_type {
        command
            .arg("--header")
            .arg(format!("Content-Type: {content_type}"));
    }
    if let Some(body) = body {
        command
            .arg("--data-binary")
            .arg(String::from_utf8_lossy(&body).as_ref());
    }
    let output = command
        .arg(&url)
        .output()
        .map_err(|error| format!("failed to start HTTP transport: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "HTTP transport failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    parse_http_response(&output.stdout)
}

/// Same as `perform_http_request` but with caller supplied headers
/// (`\n`-separated `Name: Value` lines from the Candle side).
///
/// This is what makes `Authorization: Bearer ...` possible: the old signature
/// only carried a Content-Type.
fn perform_http_request_with_headers(
    method: &str,
    url: &str,
    body: Option<Vec<u8>>,
    headers: &str,
) -> Result<(i64, Vec<(Vec<u8>, Vec<u8>)>, Vec<u8>), String> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("HTTP URL must use http:// or https://".into());
    }
    let mut command = std::process::Command::new("curl");
    command.args([
        "--silent",
        "--show-error",
        "--include",
        "--max-redirs",
        "0",
        "--request",
        method,
    ]);
    for line in headers.lines().map(str::trim).filter(|line| !line.is_empty()) {
        command.arg("--header").arg(line);
    }
    if let Some(body) = body {
        if !body.is_empty() {
            command
                .arg("--data-binary")
                .arg(String::from_utf8_lossy(&body).as_ref());
        }
    }
    let output = command
        .arg(url)
        .output()
        .map_err(|error| format!("failed to start HTTP transport: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "HTTP transport failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    parse_http_response(&output.stdout)
}

fn http_response_object(
    status_code: i64,
    headers: Vec<(Vec<u8>, Vec<u8>)>,
    body: Vec<u8>,
) -> *mut CandleObject {
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::HttpResponse {
            status_code,
            headers: headers.into_boxed_slice(),
            body,
        },
        TYPE_HTTP_RESPONSE,
    )
}

/// GET with headers. Returns an `HttpResponse` object (`status`/`headers`/`body`).
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_get(
    url: *mut CandleObject,
    headers: *mut CandleObject,
) -> *mut CandleObject {
    let url = managed_string_bytes(url)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    let headers = managed_string_bytes(headers)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    match perform_http_request_with_headers("GET", &url, None, &headers) {
        Ok((status, head, body)) => http_response_object(status, head, body),
        Err(error) => http_failure(error),
    }
}

/// Downloads a URL to a file (bytes bypass any String). Returns size or -1.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_download(
    url: *mut CandleObject,
    path: *mut CandleObject,
    headers: *mut CandleObject,
    timeout_ms: i64,
) -> i64 {
    let url = managed_string_bytes(url)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    let path = managed_string_bytes(path)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    let headers = managed_string_bytes(headers)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    match candle_stdlib::httpx::download(&url, &path, &headers, timeout_ms) {
        Ok(size) => size,
        Err(_) => -1,
    }
}

/// GET with headers + an explicit timeout in milliseconds (`<= 0` = 60 s).
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_get_timeout(
    url: *mut CandleObject,
    headers: *mut CandleObject,
    timeout_ms: i64,
) -> *mut CandleObject {
    let url = managed_string_bytes(url)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    let headers = managed_string_bytes(headers)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    match candle_stdlib::httpx::get_timeout(&url, &headers, timeout_ms) {
        Ok(response) => {
            let head = response
                .headers
                .iter()
                .map(|(key, value)| (key.clone().into_bytes(), value.clone().into_bytes()))
                .collect();
            http_response_object(
                response.status,
                head,
                response.body.into_bytes(),
            )
        }
        Err(error) => http_failure(error),
    }
}

/// POST with headers + an explicit timeout in milliseconds (`<= 0` = 60 s).
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_post_timeout(
    url: *mut CandleObject,
    body: *mut CandleObject,
    headers: *mut CandleObject,
    timeout_ms: i64,
) -> *mut CandleObject {
    let url = managed_string_bytes(url)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    let body = managed_string_bytes(body)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    let headers = managed_string_bytes(headers)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    match candle_stdlib::httpx::post_timeout(&url, &body, &headers, timeout_ms) {
        Ok(response) => {
            let head = response
                .headers
                .iter()
                .map(|(key, value)| (key.clone().into_bytes(), value.clone().into_bytes()))
                .collect();
            http_response_object(response.status, head, response.body.into_bytes())
        }
        Err(error) => http_failure(error),
    }
}

/// POST with headers. `content_type` < 0 means "do not add one" (the caller
/// put it in `headers`); otherwise it is added automatically.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_post(
    url: *mut CandleObject,
    body: *mut CandleObject,
    headers: *mut CandleObject,
) -> *mut CandleObject {
    let url = managed_string_bytes(url)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    let body = managed_string_bytes(body).unwrap_or_default();
    let headers = managed_string_bytes(headers)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    match perform_http_request_with_headers("POST", &url, Some(body), &headers) {
        Ok((status, head, body)) => http_response_object(status, head, body),
        Err(error) => http_failure(error),
    }
}

/// Response status code; 0 when `response` is not an Http response.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_response_status(response: *mut CandleObject) -> i64 {
    match &unsafe { &*response }.payload {
        ObjectPayload::HttpResponse { status_code, .. } => *status_code,
        _ => 0,
    }
}

/// Response body as a String.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_response_body(response: *mut CandleObject) -> *mut CandleObject {
    let body = match &unsafe { &*response }.payload {
        ObjectPayload::HttpResponse { body, .. } => body.clone(),
        _ => Vec::new(),
    };
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::String(body.into()),
        TYPE_STRING,
    )
}

/// Response header by name (case-insensitive); empty when absent.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_response_header(
    response: *mut CandleObject,
    name: *mut CandleObject,
) -> *mut CandleObject {
    let name = managed_string_bytes(name)
        .map(|bytes| String::from_utf8_lossy(&bytes).to_lowercase())
        .unwrap_or_default();
    let value = match &unsafe { &*response }.payload {
        ObjectPayload::HttpResponse { headers, .. } => headers
            .iter()
            .find(|(key, _)| String::from_utf8_lossy(key) == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::String(value.into()),
        TYPE_STRING,
    )
}

fn parse_http_response(response: &[u8]) -> Result<(i64, Vec<(Vec<u8>, Vec<u8>)>, Vec<u8>), String> {
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| "HTTP response has no header terminator".to_owned())?;
    let head = &response[..split];
    let mut lines = head
        .split(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line));
    let status = lines
        .next()
        .ok_or_else(|| "HTTP response has no status line".to_owned())?;
    let status_code = std::str::from_utf8(status)
        .ok()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<i64>().ok())
        .ok_or_else(|| "HTTP response status line is invalid".to_owned())?;
    let mut headers = Vec::new();
    for line in lines {
        let Some(colon) = line.iter().position(|byte| *byte == b':') else {
            continue;
        };
        let name = line[..colon].iter().map(u8::to_ascii_lowercase).collect();
        let value = line[colon + 1..]
            .iter()
            .copied()
            .skip_while(|byte| byte.is_ascii_whitespace())
            .collect();
        headers.push((name, value));
    }
    Ok((status_code, headers, response[(split + 4)..].to_vec()))
}

fn perform_http_get(
    url: *mut CandleObject,
) -> Result<(i64, Vec<(Vec<u8>, Vec<u8>)>, Vec<u8>), String> {
    perform_http_request("GET", url, None, None)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_http_get(url: *mut CandleObject) -> *mut CandleObject {
    match perform_http_get(url) {
        Ok((_, _, body)) => heap()
            .lock()
            .expect("heap poisoned")
            .allocate(ObjectPayload::String(body.into()), TYPE_STRING),
        Err(error) => http_failure(error),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_http_get_response(url: *mut CandleObject) -> *mut CandleObject {
    match perform_http_get(url) {
        Ok((status_code, headers, body)) => heap().lock().expect("heap poisoned").allocate(
            ObjectPayload::HttpResponse {
                status_code,
                headers: headers.into_boxed_slice(),
                body,
            },
            TYPE_HTTP_RESPONSE,
        ),
        Err(error) => http_failure(error),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_http_post_response(
    url: *mut CandleObject,
    body: *mut CandleObject,
    content_type: *mut CandleObject,
) -> *mut CandleObject {
    let body = managed_string_bytes(body).unwrap_or_default();
    let content_type =
        managed_string_bytes(content_type).and_then(|bytes| String::from_utf8(bytes).ok());
    match perform_http_request("POST", url, Some(body), content_type) {
        Ok((status_code, headers, body)) => heap().lock().expect("heap poisoned").allocate(
            ObjectPayload::HttpResponse {
                status_code,
                headers: headers.into_boxed_slice(),
                body,
            },
            TYPE_HTTP_RESPONSE,
        ),
        Err(error) => http_failure(error),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_http_post_response_future(
    url: *mut CandleObject,
    body: *mut CandleObject,
    content_type: *mut CandleObject,
    future_type_id: u32,
) -> *mut CandleObject {
    let future = candle_rt_future_new(future_type_id);
    let response = candle_rt_http_post_response(url, body, content_type);
    if candle_rt_exception_has() {
        candle_rt_future_fail(future, candle_rt_exception_take());
    } else {
        candle_rt_future_complete(future, response as usize as u64, true);
    }
    future
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_http_response_status(response: *mut CandleObject) -> i64 {
    match &unsafe { &*response }.payload {
        ObjectPayload::HttpResponse { status_code, .. } => *status_code,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_http_response_body(response: *mut CandleObject) -> *mut CandleObject {
    let body = match &unsafe { &*response }.payload {
        ObjectPayload::HttpResponse { body, .. } => body.clone(),
        _ => return ptr::null_mut(),
    };
    heap()
        .lock()
        .expect("heap poisoned")
        .allocate(ObjectPayload::String(body.into()), TYPE_STRING)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_http_response_header(
    response: *mut CandleObject,
    name: *mut CandleObject,
) -> *mut CandleObject {
    let Some(name) = managed_string_bytes(name) else {
        return ptr::null_mut();
    };
    let name = name.iter().map(u8::to_ascii_lowercase).collect::<Vec<_>>();
    let value = match &unsafe { &*response }.payload {
        ObjectPayload::HttpResponse { headers, .. } => headers
            .iter()
            .find(|(key, _)| key == &name)
            .map(|(_, value)| value.clone()),
        _ => None,
    };
    value.map_or(ptr::null_mut(), |value| {
        heap()
            .lock()
            .expect("heap poisoned")
            .allocate(ObjectPayload::String(value.into()), TYPE_STRING)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_http_get_response_future(
    url: *mut CandleObject,
    future_type_id: u32,
) -> *mut CandleObject {
    let future = candle_rt_future_new(future_type_id);
    let response = candle_rt_http_get_response(url);
    if candle_rt_exception_has() {
        candle_rt_future_fail(future, candle_rt_exception_take());
    } else {
        candle_rt_future_complete(future, response as usize as u64, true);
    }
    future
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_http_get_future(
    url: *mut CandleObject,
    future_type_id: u32,
) -> *mut CandleObject {
    let future = candle_rt_future_new(future_type_id);
    let body = candle_rt_http_get(url);
    if candle_rt_exception_has() {
        let error = candle_rt_exception_take();
        candle_rt_future_fail(future, error);
    } else {
        candle_rt_future_complete(future, body as usize as u64, true);
    }
    future
}

fn managed_path(value: *mut CandleObject) -> Option<String> {
    managed_string_bytes(value).and_then(|b| String::from_utf8(b).ok())
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_open(
    path: *mut CandleObject,
    mode: i64,
    content_type: i64,
    encoding: i64,
) -> *mut CandleObject {
    let Some(p) = managed_path(path) else {
        return ptr::null_mut();
    };
    if !matches!(content_type, 1 | 2) {
        set_typed_exception(21, "invalid FileContentType");
        return ptr::null_mut();
    }
    if content_type == 1 && !matches!(encoding, 1 | 2 | 3 | 4 | 5) {
        set_typed_exception(33, "unsupported text encoding");
        return ptr::null_mut();
    }
    let mut options = std::fs::OpenOptions::new();
    match mode {
        1 => {
            options.read(true);
        }
        2 => {
            options.write(true).create(true).truncate(true);
        }
        3 => {
            options.append(true).create(true);
        }
        4 => {
            options.write(true).create_new(true);
        }
        5 => {
            options.read(true).write(true);
        }
        6 => {
            options.read(true).write(true).create(true).truncate(true);
        }
        7 => {
            options.read(true).append(true).create(true);
        }
        _ => {
            set_typed_exception(21, "invalid FileMode");
            return ptr::null_mut();
        }
    }
    match options.open(&p) {
        Ok(file) => heap().lock().expect("heap").allocate(
            ObjectPayload::FileHandle {
                file: Some(file),
                path: p.into_boxed_str(),
                mode: mode as u8,
                content_type,
                encoding,
            },
            30,
        ),
        Err(e) => {
            set_io_exception(&e, &p);
            ptr::null_mut()
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_closed(handle: *mut CandleObject) -> bool {
    if handle.is_null() {
        return false;
    }
    matches!(
        &unsafe { &*handle }.payload,
        ObjectPayload::FileHandle { file: None, .. }
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_readable(handle: *mut CandleObject) -> bool {
    if handle.is_null() {
        return false;
    }
    matches!(
        &unsafe { &*handle }.payload,
        ObjectPayload::FileHandle {
            mode: 1 | 5 | 6 | 7,
            ..
        }
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_writable(handle: *mut CandleObject) -> bool {
    if handle.is_null() {
        return false;
    }
    matches!(
        &unsafe { &*handle }.payload,
        ObjectPayload::FileHandle {
            mode: 2 | 3 | 4 | 5 | 6 | 7,
            ..
        }
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_seekable(handle: *mut CandleObject) -> bool {
    if handle.is_null() {
        return false;
    }
    matches!(
        &unsafe { &*handle }.payload,
        ObjectPayload::FileHandle { file: Some(_), .. }
    )
}

fn decode_file_text(bytes: Vec<u8>, encoding: i64) -> Result<String, ()> {
    match encoding {
        1 => String::from_utf8(bytes).map_err(|_| ()),
        2 | 3 => {
            if bytes.len() % 2 != 0 {
                return Err(());
            }
            let units = bytes
                .chunks_exact(2)
                .map(|pair| {
                    if encoding == 2 {
                        u16::from_le_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_be_bytes([pair[0], pair[1]])
                    }
                })
                .collect::<Vec<_>>();
            String::from_utf16(&units).map_err(|_| ())
        }
        4 => Ok(bytes.into_iter().map(char::from).collect()),
        5 => {
            if bytes.iter().all(|byte| *byte <= 0x7f) {
                Ok(bytes.into_iter().map(char::from).collect())
            } else {
                Err(())
            }
        }
        _ => Err(()),
    }
}

fn encode_file_text(text: &[u8], encoding: i64) -> Result<Vec<u8>, ()> {
    let text = std::str::from_utf8(text).map_err(|_| ())?;
    match encoding {
        1 => Ok(text.as_bytes().to_vec()),
        2 => Ok(text.encode_utf16().flat_map(u16::to_le_bytes).collect()),
        3 => Ok(text.encode_utf16().flat_map(u16::to_be_bytes).collect()),
        4 => text
            .chars()
            .map(|ch| u8::try_from(ch as u32).map_err(|_| ()))
            .collect(),
        5 => text
            .chars()
            .map(|ch| {
                let value = ch as u32;
                if value <= 0x7f {
                    Ok(value as u8)
                } else {
                    Err(())
                }
            })
            .collect(),
        _ => Err(()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_read(handle: *mut CandleObject) -> *mut CandleObject {
    if handle.is_null() {
        return ptr::null_mut();
    }
    let ObjectPayload::FileHandle {
        file,
        path,
        mode,
        content_type,
        encoding,
    } = &mut unsafe { &mut *handle }.payload
    else {
        return ptr::null_mut();
    };
    if *content_type != 1 {
        set_typed_exception(29, "text operation requires FileContentType.text");
        return ptr::null_mut();
    }
    if !matches!(*mode, 1 | 5 | 6 | 7) {
        set_typed_exception(29, "file is not readable");
        return ptr::null_mut();
    }
    let Some(file) = file else {
        set_typed_exception(28, "file is closed");
        return ptr::null_mut();
    };
    let mut bytes = Vec::new();
    if let Err(e) = file.read_to_end(&mut bytes) {
        set_io_exception(&e, path);
        return ptr::null_mut();
    }
    match decode_file_text(bytes, *encoding) {
        Ok(text) => heap()
            .lock()
            .expect("heap")
            .allocate(ObjectPayload::String(text.into_bytes().into()), TYPE_STRING),
        Err(_) => {
            set_typed_exception(33, "invalid encoded text");
            ptr::null_mut()
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_read_line(handle: *mut CandleObject) -> *mut CandleObject {
    if handle.is_null() {
        return ptr::null_mut();
    }
    let ObjectPayload::FileHandle {
        file,
        path,
        mode,
        content_type,
        encoding,
    } = &mut unsafe { &mut *handle }.payload
    else {
        return ptr::null_mut();
    };
    if *content_type != 1 {
        set_typed_exception(29, "text operation requires FileContentType.text");
        return ptr::null_mut();
    }
    if !matches!(*mode, 1 | 5 | 6 | 7) {
        set_typed_exception(29, "file is not readable");
        return ptr::null_mut();
    }
    let Some(file) = file else {
        set_typed_exception(28, "file is closed");
        return ptr::null_mut();
    };
    let start = match file.stream_position() {
        Ok(value) => value,
        Err(e) => {
            set_io_exception(&e, path);
            return ptr::null_mut();
        }
    };
    let mut bytes = Vec::new();
    if let Err(e) = file.read_to_end(&mut bytes) {
        set_io_exception(&e, path);
        return ptr::null_mut();
    }
    if bytes.is_empty() {
        return ptr::null_mut();
    }
    let text = match decode_file_text(bytes, *encoding) {
        Ok(value) => value,
        Err(_) => {
            set_typed_exception(33, "invalid encoded text");
            return ptr::null_mut();
        }
    };
    let (line, consumed) = match text.find('\n') {
        Some(index) => (&text[..index], &text[..=index]),
        None => (text.as_str(), text.as_str()),
    };
    let consumed_bytes = match encode_file_text(consumed.as_bytes(), *encoding) {
        Ok(value) => value.len() as u64,
        Err(_) => 0,
    };
    if let Err(e) = file.seek(std::io::SeekFrom::Start(start + consumed_bytes)) {
        set_io_exception(&e, path);
        return ptr::null_mut();
    }
    let line = line.strip_suffix('\r').unwrap_or(line);
    heap()
        .lock()
        .expect("heap")
        .allocate(ObjectPayload::String(line.as_bytes().into()), TYPE_STRING)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_read_lines(
    handle: *mut CandleObject,
    list_type_id: u32,
) -> *mut CandleObject {
    if handle.is_null() {
        return ptr::null_mut();
    }
    let ObjectPayload::FileHandle {
        file,
        path,
        mode,
        content_type,
        encoding,
    } = &mut unsafe { &mut *handle }.payload
    else {
        return ptr::null_mut();
    };
    if *content_type != 1 {
        set_typed_exception(29, "text operation requires FileContentType.text");
        return ptr::null_mut();
    }
    if !matches!(*mode, 1 | 5 | 6 | 7) {
        set_typed_exception(29, "file is not readable");
        return ptr::null_mut();
    }
    let Some(file) = file else {
        set_typed_exception(28, "file is closed");
        return ptr::null_mut();
    };
    let mut bytes = Vec::new();
    if let Err(e) = file.read_to_end(&mut bytes) {
        set_io_exception(&e, path);
        return ptr::null_mut();
    }
    let text = match decode_file_text(bytes, *encoding) {
        Ok(text) => text,
        Err(_) => {
            set_typed_exception(33, "invalid encoded text");
            return ptr::null_mut();
        }
    };
    let lines = text.lines().map(|s| s.strip_suffix('\r').unwrap_or(s).to_owned()).collect();
    std_list(lines, list_type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_read_bytes(
    handle: *mut CandleObject,
    count: i64,
    list_type_id: u32,
) -> *mut CandleObject {
    if handle.is_null() {
        return ptr::null_mut();
    }
    let ObjectPayload::FileHandle {
        file,
        path,
        mode,
        content_type,
        ..
    } = &mut unsafe { &mut *handle }.payload
    else {
        return ptr::null_mut();
    };
    if *content_type != 2 {
        set_typed_exception(29, "byte operation requires FileContentType.binary");
        return ptr::null_mut();
    }
    if !matches!(*mode, 1 | 5 | 6 | 7) {
        set_typed_exception(29, "file is not readable");
        return ptr::null_mut();
    }
    let Some(file) = file else {
        set_typed_exception(28, "file is closed");
        return ptr::null_mut();
    };
    if count < -1 {
        set_typed_exception(21, "byte count must be non-negative or -1");
        return ptr::null_mut();
    }
    let mut bytes = Vec::new();
    let result = if count == -1 {
        file.read_to_end(&mut bytes)
    } else {
        let mut limited = file.take(count as u64);
        limited.read_to_end(&mut bytes)
    };
    if let Err(e) = result {
        set_io_exception(&e, path);
        return ptr::null_mut();
    }
    heap().lock().expect("heap").allocate(
        ObjectPayload::List {
            elements: bytes.into_iter().map(u64::from).collect(),
            elements_are_references: false,
        },
        list_type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_write_bytes(handle: *mut CandleObject, bytes: *mut CandleObject) {
    if handle.is_null() {
        return;
    }
    let values = match &unsafe { &*bytes }.payload {
        ObjectPayload::List {
            elements,
            elements_are_references: false,
        } => elements.to_vec(),
        _ => {
            set_typed_exception(21, "writeBytes requires List<int>");
            return;
        }
    };
    let ObjectPayload::FileHandle {
        file,
        path,
        mode,
        content_type,
        ..
    } = &mut unsafe { &mut *handle }.payload
    else {
        return;
    };
    if *content_type != 2 {
        set_typed_exception(29, "byte operation requires FileContentType.binary");
        return;
    }
    if !matches!(*mode, 2 | 3 | 4 | 5 | 6 | 7) {
        set_typed_exception(29, "file is not writable");
        return;
    }
    let Some(file) = file else {
        set_typed_exception(28, "file is closed");
        return;
    };
    let mut output = Vec::with_capacity(values.len());
    for value in values {
        match u8::try_from(value) {
            Ok(value) => output.push(value),
            Err(_) => {
                set_typed_exception(22, "byte value must be in range 0..255");
                return;
            }
        }
    }
    if let Err(e) = file.write_all(&output) {
        set_io_exception(&e, path);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_write(
    handle: *mut CandleObject,
    value: *mut CandleObject,
    newline: bool,
) {
    if handle.is_null() {
        return;
    }
    let Some(bytes) = managed_string_bytes(value) else {
        return;
    };
    let ObjectPayload::FileHandle {
        file,
        path,
        mode,
        content_type,
        encoding,
    } = &mut unsafe { &mut *handle }.payload
    else {
        return;
    };
    if *content_type != 1 {
        set_typed_exception(29, "text operation requires FileContentType.text");
        return;
    }
    if !matches!(*mode, 2 | 3 | 4 | 5 | 6 | 7) {
        set_typed_exception(29, "file is not writable");
        return;
    }
    let Some(file) = file else {
        set_typed_exception(28, "file is closed");
        return;
    };
    let mut text = bytes;
    if newline {
        text.extend_from_slice(b"\n");
    }
    let encoded = match encode_file_text(&text, *encoding) {
        Ok(encoded) => encoded,
        Err(_) => {
            set_typed_exception(33, "text cannot be represented by encoding");
            return;
        }
    };
    if let Err(e) = file.write_all(&encoded) {
        set_io_exception(&e, path);
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_flush(handle: *mut CandleObject) {
    if handle.is_null() {
        return;
    }
    if let ObjectPayload::FileHandle {
        file: Some(file),
        path,
        ..
    } = &mut unsafe { &mut *handle }.payload
    {
        if let Err(e) = file.flush() {
            set_io_exception(&e, path);
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_close(handle: *mut CandleObject) {
    if handle.is_null() {
        return;
    }
    if let ObjectPayload::FileHandle { file, .. } = &mut unsafe { &mut *handle }.payload {
        file.take();
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_tell(handle: *mut CandleObject) -> i64 {
    if handle.is_null() {
        return -1;
    }
    if let ObjectPayload::FileHandle {
        file: Some(file),
        path,
        ..
    } = &mut unsafe { &mut *handle }.payload
    {
        match file.stream_position() {
            Ok(v) => v as i64,
            Err(e) => {
                set_io_exception(&e, path);
                0
            }
        }
    } else {
        set_typed_exception(28, "file is closed");
        0
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_seek(handle: *mut CandleObject, offset: i64, origin: i64) -> i64 {
    if handle.is_null() {
        return -1;
    }
    if let ObjectPayload::FileHandle {
        file: Some(file),
        path,
        ..
    } = &mut unsafe { &mut *handle }.payload
    {
        let target = match origin {
            1 if offset >= 0 => std::io::SeekFrom::Start(offset as u64),
            2 => std::io::SeekFrom::Current(offset),
            3 => std::io::SeekFrom::End(offset),
            _ => {
                set_typed_exception(21, "invalid seek");
                return 0;
            }
        };
        match file.seek(target) {
            Ok(v) => v as i64,
            Err(e) => {
                set_io_exception(&e, path);
                0
            }
        }
    } else {
        set_typed_exception(28, "file is closed");
        0
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_truncate(handle: *mut CandleObject, length: i64) {
    if handle.is_null() {
        return;
    }
    if length < 0 {
        set_typed_exception(21, "truncate length must be non-negative");
        return;
    }
    if let ObjectPayload::FileHandle {
        file: Some(file),
        path,
        mode,
        ..
    } = &mut unsafe { &mut *handle }.payload
    {
        if !matches!(*mode, 2 | 3 | 4 | 5 | 6 | 7) {
            set_typed_exception(29, "file is not writable");
            return;
        }
        if let Err(e) = file.set_len(length as u64) {
            set_io_exception(&e, path);
        }
    } else {
        set_typed_exception(28, "file is closed");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_last_modified(path: *mut CandleObject) -> i64 {
    let Some(path) = managed_path(path) else {
        return 0;
    };
    match std::fs::metadata(&path).and_then(|metadata| metadata.modified()) {
        Ok(time) => match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(duration) => duration.as_millis().min(i64::MAX as u128) as i64,
            Err(_) => 0,
        },
        Err(error) => {
            set_io_exception(&error, &path);
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_copy(path: *mut CandleObject, destination: *mut CandleObject) {
    let (Some(path), Some(destination)) = (managed_path(path), managed_path(destination)) else {
        return;
    };
    if let Err(error) = std::fs::copy(&path, &destination) {
        set_io_exception(&error, &path);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_rename(path: *mut CandleObject, destination: *mut CandleObject) {
    let (Some(path), Some(destination)) = (managed_path(path), managed_path(destination)) else {
        return;
    };
    if let Err(error) = std::fs::rename(&path, &destination) {
        set_io_exception(&error, &path);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_exists(path: *mut CandleObject) -> bool {
    managed_path(path).is_some_and(|p| std::path::Path::new(&p).exists())
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_length(path: *mut CandleObject) -> i64 {
    let Some(p) = managed_path(path) else {
        return 0;
    };
    match std::fs::metadata(&p) {
        Ok(v) => v.len() as i64,
        Err(e) => {
            set_io_exception(&e, &p);
            0
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_read_text(path: *mut CandleObject) -> *mut CandleObject {
    let Some(p) = managed_path(path) else {
        return ptr::null_mut();
    };
    match std::fs::read(&p) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => heap()
                .lock()
                .expect("heap")
                .allocate(ObjectPayload::String(text.into_bytes().into()), TYPE_STRING),
            Err(_) => {
                set_typed_exception(33, "invalid UTF-8");
                ptr::null_mut()
            }
        },
        Err(e) => {
            set_io_exception(&e, &p);
            ptr::null_mut()
        }
    }
}
/// Read a whole file and split it into lines, addressed by path rather than by
/// an open handle. This is the `File(path).readLines()` form the bootstrap
/// compiler stages use; the handle-based `candle_rt_file_read_lines` keeps
/// serving the stateful `File` API. Trailing `\r` is stripped so CRLF and LF
/// inputs produce identical lines.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_read_text_lines(
    path: *mut CandleObject,
    list_type_id: u32,
) -> *mut CandleObject {
    let Some(p) = managed_path(path) else {
        return ptr::null_mut();
    };
    let bytes = match std::fs::read(&p) {
        Ok(bytes) => bytes,
        Err(e) => {
            set_io_exception(&e, &p);
            return ptr::null_mut();
        }
    };
    let Ok(text) = String::from_utf8(bytes) else {
        set_typed_exception(33, "invalid UTF-8");
        return ptr::null_mut();
    };
    let lines = text.lines().map(|s| s.strip_suffix('\r').unwrap_or(s).to_owned()).collect();
    std_list(lines, list_type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_write_text(
    path: *mut CandleObject,
    value: *mut CandleObject,
    append: bool,
) {
    let (Some(p), Some(bytes)) = (managed_path(path), managed_string_bytes(value)) else {
        return;
    };
    let result = if append {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
            .and_then(|mut f| f.write_all(&bytes))
    } else {
        std::fs::write(&p, &bytes)
    };
    if let Err(e) = result {
        set_io_exception(&e, &p);
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_file_delete(path: *mut CandleObject) {
    let Some(p) = managed_path(path) else { return };
    if let Err(e) = std::fs::remove_file(&p) {
        set_io_exception(&e, &p);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_print_int(value: i64) {
    println!("{value}");
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_print_bool(value: bool) {
    println!("{value}");
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_print_double(value: f64) {
    println!("{value}");
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_print_char(value: u32) {
    match char::from_u32(value) {
        Some(value) => println!("{value}"),
        None => eprintln!("Candle runtime error: invalid Unicode scalar value U+{value:04X}"),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_print_exception(value: *mut CandleObject) {
    if value.is_null() {
        println!("null");
        return;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => println!("{}", String::from_utf8_lossy(bytes)),
        ObjectPayload::Instance {
            fields,
            reference_mask,
        } if !fields.is_empty() && (reference_mask & 1) != 0 => unsafe {
            candle_rt_print_string(fields[0].load(Ordering::Acquire) as usize as *mut CandleObject);
        },
        _ => println!("<exception>"),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_print_string(value: *mut CandleObject) {
    if value.is_null() {
        println!("null");
        return;
    }
    let heap = heap().lock().expect("Candle heap lock poisoned");
    if !heap.object_set.contains(&(value as usize)) {
        eprintln!("Candle runtime error: invalid managed String pointer");
        return;
    }
    // SAFETY: object membership is checked while the heap is locked.
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => println!("{}", String::from_utf8_lossy(bytes)),
        ObjectPayload::Instance { .. }
        | ObjectPayload::Type { .. }
        | ObjectPayload::Boxed { .. }
        | ObjectPayload::List { .. }
        | ObjectPayload::ListIterator { .. }
        | ObjectPayload::StringIterator { .. }
        | ObjectPayload::Generator(_)
        | ObjectPayload::Stream(_)
        | ObjectPayload::Future(_)
        | ObjectPayload::Set { .. }
        | ObjectPayload::Map { .. }
        | ObjectPayload::Closure { .. }
        | ObjectPayload::Cell { .. }
        | ObjectPayload::HttpResponse { .. }
        | ObjectPayload::FileHandle { .. }
        | ObjectPayload::AtomicInt { .. }
        | ObjectPayload::NativeResource(_) | ObjectPayload::NativeBytes(_) | ObjectPayload::Array(_) => {
            eprintln!("Candle runtime error: object is not a String")
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_flush_stdout() {
    let _ = io::stdout().flush();
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_gc_shutdown() {
    // Capture the heap before clearing roots and performing the shutdown collection.
    #[cfg(feature = "devtools")]
    devtools::finish(&heap().lock().expect("Candle heap lock poisoned"));
    {
        let mut scheduler = scheduler().lock().expect("scheduler lock poisoned");
        scheduler.ready.clear();
        scheduler.timers.clear();
        scheduler.next_timer_sequence = 0;
    }
    candle_rt_exception_take();
    ACTIVE_PARALLEL_REGIONS.store(0, Ordering::SeqCst);
    GC_SAFEPOINT_REQUESTED.store(false, Ordering::SeqCst);
    let mut heap = heap().lock().expect("Candle heap lock poisoned");
    heap.roots.clear();
    heap.parallel_errors.clear();
    heap.stress = false;
    // SAFETY: all runtime-owned roots and stack roots have been cleared.
    unsafe { heap.collect() };
    heap.allocations = 0;
    heap.collections = 0;
    heap.next_collection = 1024;
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_object_type(value: *mut CandleObject) -> u32 {
    if value.is_null() {
        return 0;
    }
    let heap = heap().lock().expect("Candle heap lock poisoned");
    if !heap.object_set.contains(&(value as usize)) {
        return 0;
    }
    // SAFETY: membership is checked while the heap is locked.
    unsafe { (*value).type_id }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_object_as_void(value: *mut CandleObject) -> *mut c_void {
    value.cast()
}

const DEFAULT_CANDLE_CONFIG: &str = "candle.json";

fn parse_parallel_max_workers(config: &str) -> Result<Option<i64>, String> {
    let Some(parallel_start) = config.find("\"parallel\"") else {
        return Ok(None);
    };
    let parallel = &config[parallel_start + "\"parallel\"".len()..];
    let Some(object_start) = parallel.find('{') else {
        return Err("`parallel` must be a JSON object".into());
    };
    let object = &parallel[object_start + 1..];
    let Some(object_end) = object.find('}') else {
        return Err("unterminated `parallel` object".into());
    };
    let object = &object[..object_end];
    let Some(key_start) = object.find("\"max_workers\"") else {
        return Ok(None);
    };
    let value = &object[key_start + "\"max_workers\"".len()..];
    let Some(colon) = value.find(':') else {
        return Err("expected `:` after `parallel.max_workers`".into());
    };
    let value = value[colon + 1..].trim_start();
    let length = value
        .char_indices()
        .take_while(|(_, character)| character.is_ascii_digit() || *character == '-')
        .map(|(index, character)| index + character.len_utf8())
        .last()
        .unwrap_or(0);
    if length == 0 {
        return Err("`parallel.max_workers` must be an integer".into());
    }
    let raw = &value[..length];
    raw.parse::<i64>()
        .map(Some)
        .map_err(|_| "`parallel.max_workers` is outside the supported integer range".into())
}



/// `Exception.toString()`: 把异常对象变成 String。
///
/// 内置异常实例的 `fields[0]` 是 message（字符串）；字符串异常直接返回；
/// 其他（没有字段的对象）给占位文本。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_exception_to_string(value: *mut CandleObject) -> *mut CandleObject {
    let text = if value.is_null() {
        "null".to_string()
    } else {
        match &unsafe { &*value }.payload {
            ObjectPayload::String(bytes) => String::from_utf8_lossy(bytes).into_owned(),
            ObjectPayload::Instance {
                fields,
                reference_mask,
            } if !fields.is_empty() && (reference_mask & 1) != 0 => {
                let message = fields[0].load(Ordering::Acquire) as usize as *mut CandleObject;
                if message.is_null() {
                    "<exception>".to_string()
                } else {
                    match &unsafe { &*message }.payload {
                        ObjectPayload::String(bytes) => {
                            String::from_utf8_lossy(bytes).into_owned()
                        }
                        _ => "<exception>".to_string(),
                    }
                }
            }
            _ => "<exception>".to_string(),
        }
    };
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(ObjectPayload::String(text.into_bytes().into()), TYPE_STRING)
}
