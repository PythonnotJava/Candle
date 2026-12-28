fn decode_interpreter_text(bytes: Vec<u8>, encoding: i64) -> Result<String, RuntimeError> {
    let result = match encoding {
        1 => String::from_utf8(bytes).map_err(|_| ()),
        2 | 3 => {
            if bytes.len() % 2 != 0 {
                Err(())
            } else {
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
        }
        4 => Ok(bytes.into_iter().map(char::from).collect()),
        5 if bytes.iter().all(|byte| *byte <= 0x7f) => {
            Ok(bytes.into_iter().map(char::from).collect())
        }
        _ => Err(()),
    };
    result.map_err(|_| RuntimeError::typed("InvalidEncodingError", "invalid encoded text"))
}

fn encode_interpreter_text(text: &str, encoding: i64) -> Result<Vec<u8>, RuntimeError> {
    let result: Result<Vec<u8>, ()> = match encoding {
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
                if (ch as u32) <= 0x7f {
                    Ok(ch as u8)
                } else {
                    Err(())
                }
            })
            .collect(),
        _ => Err(()),
    };
    result.map_err(|_| {
        RuntimeError::typed(
            "InvalidEncodingError",
            "text cannot be represented by encoding",
        )
    })
}

fn interpreter_http_request(
    method: &str,
    url: &str,
    body: Option<&str>,
    content_type: Option<&str>,
) -> Result<(i64, Vec<(String, String)>, String), RuntimeError> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(RuntimeError::typed(
            "HttpFormatException",
            "HTTP URL must use http:// or https://",
        ));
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
        command.arg("--data-binary").arg(body);
    }
    let output = command.arg(url).output().map_err(|error| {
        RuntimeError::typed(
            "HttpException",
            format!("failed to start HTTP transport: {error}"),
        )
    })?;
    if !output.status.success() {
        return Err(RuntimeError::typed(
            "HttpException",
            format!(
                "HTTP transport failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    let response = output.stdout;
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| RuntimeError::typed("HttpFormatException", "invalid HTTP response"))?;
    let head = String::from_utf8(response[..split].to_vec()).map_err(|_| {
        RuntimeError::typed("HttpFormatException", "response headers are not UTF-8")
    })?;
    let mut lines = head.split("\r\n");
    let status_code = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| RuntimeError::typed("HttpFormatException", "invalid HTTP status line"))?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let body = String::from_utf8(response[(split + 4)..].to_vec())
        .map_err(|_| RuntimeError::typed("HttpFormatException", "response body is not UTF-8"))?;
    Ok((status_code, headers, body))
}

fn interpreter_http_get_response(
    url: &str,
) -> Result<(i64, Vec<(String, String)>, String), RuntimeError> {
    interpreter_http_request("GET", url, None, None)
}

fn interpreter_http_get(url: &str) -> Result<String, RuntimeError> {
    interpreter_http_get_response(url).map(|(_, _, body)| body)
}

fn open_file_value(
    path: &str,
    mode: i64,
    content_type: i64,
    encoding: i64,
) -> Result<Value, RuntimeError> {
    if !matches!(content_type, 1 | 2)
        || (content_type == 1 && !matches!(encoding, 1 | 2 | 3 | 4 | 5))
    {
        return Err(RuntimeError::typed(
            "InvalidEncodingError",
            "unsupported text encoding",
        ));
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
        _ => return Err(RuntimeError::new("invalid FileMode")),
    }
    let handle = options.open(path).map_err(|e| io_runtime_error(path, e))?;
    Ok(Value::File(Rc::new(RefCell::new(FileState {
        path: path.into(),
        mode,
        content_type,
        encoding,
        handle: Some(handle),
    }))))
}
fn file_method(
    state: &Rc<RefCell<FileState>>,
    name: &str,
    arguments: &[Value],
) -> Result<Value, RuntimeError> {
    let mut state = state.borrow_mut();
    if name == "close" {
        state.handle.take();
        return Ok(Value::Void);
    }
    if matches!(name, "copy" | "rename") {
        let destination = match arguments.first() {
            Some(Value::String(value)) => value.clone(),
            _ => return Err(RuntimeError::new("destination must be String")),
        };
        let path = state.path.clone();
        if name == "rename" {
            state.handle.take();
        }
        drop(state);
        return if name == "copy" {
            std::fs::copy(&path, &destination).map(|_| Value::Void)
        } else {
            std::fs::rename(&path, &destination).map(|_| Value::Void)
        }
        .map_err(|error| io_runtime_error(&path, error));
    }
    if name == "delete" {
        let path = state.path.clone();
        state.handle.take();
        drop(state);
        return std::fs::remove_file(&path)
            .map(|_| Value::Void)
            .map_err(|e| io_runtime_error(&path, e));
    }
    let mode = state.mode;
    let content_type = state.content_type;
    let encoding = state.encoding;
    if !matches!(content_type, 1 | 2)
        || (content_type == 1 && !matches!(state.encoding, 1 | 2 | 3 | 4 | 5))
    {
        return Err(RuntimeError::typed(
            "InvalidEncodingError",
            "unsupported text encoding",
        ));
    }
    let path = state.path.clone();
    let handle = state
        .handle
        .as_mut()
        .ok_or_else(|| RuntimeError::typed("StateError", "file is closed"))?;
    match name {
        "read" | "readText" => {
            if content_type != 1 {
                return Err(RuntimeError::typed(
                    "IOException",
                    "text operation requires FileContentType.text",
                ));
            }
            if !matches!(mode, 1 | 5 | 6 | 7) {
                return Err(RuntimeError::typed("IOException", "file is not readable"));
            }
            let mut bytes = Vec::new();
            handle
                .read_to_end(&mut bytes)
                .map_err(|e| io_runtime_error(&path, e))?;
            Ok(Value::String(decode_interpreter_text(bytes, encoding)?))
        }
        "readLine" => {
            if content_type != 1 {
                return Err(RuntimeError::typed(
                    "IOException",
                    "text operation requires FileContentType.text",
                ));
            }
            if !matches!(mode, 1 | 5 | 6 | 7) {
                return Err(RuntimeError::typed("IOException", "file is not readable"));
            }
            let start = handle
                .stream_position()
                .map_err(|e| io_runtime_error(&path, e))?;
            let mut bytes = Vec::new();
            handle
                .read_to_end(&mut bytes)
                .map_err(|e| io_runtime_error(&path, e))?;
            if bytes.is_empty() {
                return Ok(Value::Null);
            }
            let text = decode_interpreter_text(bytes, encoding)?;
            let (line, consumed) = match text.find('\n') {
                Some(index) => (&text[..index], &text[..=index]),
                None => (text.as_str(), text.as_str()),
            };
            let consumed = encode_interpreter_text(consumed, encoding)?.len() as u64;
            handle
                .seek(SeekFrom::Start(start + consumed))
                .map_err(|e| io_runtime_error(&path, e))?;
            Ok(Value::String(
                line.strip_suffix('\r').unwrap_or(line).into(),
            ))
        }
        "readLines" => {
            if content_type != 1 {
                return Err(RuntimeError::typed(
                    "IOException",
                    "text operation requires FileContentType.text",
                ));
            }
            if !matches!(mode, 1 | 5 | 6 | 7) {
                return Err(RuntimeError::typed("IOException", "file is not readable"));
            }
            let mut bytes = Vec::new();
            handle
                .read_to_end(&mut bytes)
                .map_err(|e| io_runtime_error(&path, e))?;
            let text = decode_interpreter_text(bytes, encoding)?;
            Ok(Value::list(
                text.lines()
                    .map(|line| Value::String(line.trim_end_matches('\r').into()))
                    .collect(),
            ))
        }
        "readBytes" => {
            if content_type != 2 {
                return Err(RuntimeError::typed(
                    "IOException",
                    "byte operation requires FileContentType.binary",
                ));
            }
            if !matches!(mode, 1 | 5 | 6 | 7) {
                return Err(RuntimeError::typed("IOException", "file is not readable"));
            }
            let count = match arguments.first() {
                Some(Value::Int(v)) if *v >= -1 => *v,
                _ => return Err(RuntimeError::new("byte count must be non-negative or -1")),
            };
            let mut bytes = Vec::new();
            if count == -1 {
                handle.read_to_end(&mut bytes)
            } else {
                handle.take(count as u64).read_to_end(&mut bytes)
            }
            .map_err(|e| io_runtime_error(&path, e))?;
            Ok(Value::list(
                bytes
                    .into_iter()
                    .map(|value| Value::Int(value as i64))
                    .collect(),
            ))
        }
        "writeBytes" => {
            if content_type != 2 {
                return Err(RuntimeError::typed(
                    "IOException",
                    "byte operation requires FileContentType.binary",
                ));
            }
            if !matches!(mode, 2 | 3 | 4 | 5 | 6 | 7) {
                return Err(RuntimeError::typed("IOException", "file is not writable"));
            }
            let values = match arguments.first() {
                Some(Value::List(values)) => values.borrow().clone(),
                _ => return Err(RuntimeError::new("writeBytes requires List<int>")),
            };
            let mut bytes = Vec::with_capacity(values.len());
            for value in &values {
                match value {
                    Value::Int(value) if (0..=255).contains(value) => bytes.push(*value as u8),
                    _ => {
                        return Err(RuntimeError::typed(
                            "RangeError",
                            "byte value must be in range 0..255",
                        ));
                    }
                }
            }
            handle
                .write_all(&bytes)
                .map_err(|e| io_runtime_error(&path, e))?;
            Ok(Value::Void)
        }
        "write" | "writeLine" | "writeText" | "appendText" => {
            if content_type != 1 {
                return Err(RuntimeError::typed(
                    "IOException",
                    "text operation requires FileContentType.text",
                ));
            }
            if !matches!(mode, 2 | 3 | 4 | 5 | 6 | 7) && !matches!(name, "writeText" | "appendText")
            {
                return Err(RuntimeError::typed("IOException", "file is not writable"));
            }
            let text = arguments
                .first()
                .ok_or_else(|| RuntimeError::new("write requires String"))?
                .to_string();
            let text = if name == "writeLine" {
                format!("{text}\n")
            } else {
                text
            };
            let bytes = encode_interpreter_text(&text, encoding)?;
            handle
                .write_all(&bytes)
                .map_err(|e| io_runtime_error(&path, e))?;
            Ok(Value::Void)
        }
        "flush" => {
            handle.flush().map_err(|e| io_runtime_error(&path, e))?;
            Ok(Value::Void)
        }
        "tell" => Ok(Value::Int(
            handle
                .stream_position()
                .map_err(|e| io_runtime_error(&path, e))? as i64,
        )),
        "seek" => {
            let offset = match arguments.first() {
                Some(Value::Int(v)) => *v,
                _ => return Err(RuntimeError::new("seek requires int")),
            };
            let origin = match arguments.get(1) {
                Some(Value::IoOption { class, id }) if class == "SeekOrigin" => *id,
                None => 1,
                _ => return Err(RuntimeError::new("seek requires SeekOrigin")),
            };
            let target = match origin {
                1 => {
                    if offset < 0 {
                        return Err(RuntimeError::new("negative start seek"));
                    }
                    SeekFrom::Start(offset as u64)
                }
                2 => SeekFrom::Current(offset),
                3 => SeekFrom::End(offset),
                _ => return Err(RuntimeError::new("invalid SeekOrigin")),
            };
            Ok(Value::Int(
                handle
                    .seek(target)
                    .map_err(|e| io_runtime_error(&path, e))? as i64,
            ))
        }
        "truncate" => {
            if !matches!(mode, 2 | 3 | 4 | 5 | 6 | 7) {
                return Err(RuntimeError::typed("IOException", "file is not writable"));
            }
            let length = match arguments.first() {
                Some(Value::Int(v)) if *v >= 0 => *v as u64,
                _ => return Err(RuntimeError::new("truncate length must be non-negative")),
            };
            handle
                .set_len(length)
                .map_err(|e| io_runtime_error(&path, e))?;
            Ok(Value::Void)
        }
        _ => Err(RuntimeError::new(format!("unknown File method `{name}`"))),
    }
}

fn io_runtime_error(path: &str, error: std::io::Error) -> RuntimeError {
    let class = match error.kind() {
        std::io::ErrorKind::NotFound => "FileNotFoundError",
        std::io::ErrorKind::PermissionDenied => "PermissionError",
        std::io::ErrorKind::AlreadyExists => "FileExistsError",
        _ => "IOException",
    };
    RuntimeError::typed(class, format!("{path}: {error}"))
}

fn bitwise(left: Value, operator: BinaryOperator, right: Value) -> Result<Value, RuntimeError> {
    let (Value::Int(left), Value::Int(right)) = (left, right) else {
        return Err(RuntimeError::new("bitwise and shift operands must be int"));
    };
    let shift = (right as u32) & 63;
    Ok(Value::Int(match operator {
        BinaryOperator::BitwiseAnd => left & right,
        BinaryOperator::BitwiseOr => left | right,
        BinaryOperator::BitwiseXor => left ^ right,
        BinaryOperator::ShiftLeft => left.wrapping_shl(shift),
        BinaryOperator::ShiftRight => left.wrapping_shr(shift),
        BinaryOperator::UnsignedShiftRight => ((left as u64) >> shift) as i64,
        _ => return Err(RuntimeError::new("invalid bitwise operation")),
    }))
}

/// Values that format into a String when glued onto one with `+`.
fn scalar_text(value: &Value) -> bool {
    matches!(value, Value::Int(_) | Value::Double(_) | Value::Bool(_))
}

fn value_text(value: &Value) -> String {
    match value {
        Value::Int(number) => number.to_string(),
        Value::Double(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        other => other.to_string(),
    }
}

fn arithmetic(left: Value, operator: BinaryOperator, right: Value) -> Result<Value, RuntimeError> {
    use BinaryOperator::*;
    match (left, right) {
        (Value::String(left), Value::String(right)) if operator == Add => {
            Ok(Value::String(left + &right))
        }
        // `String + char` and `char + String` concatenate, matching what the
        // semantic analyzer accepts and what the native backend emits.
        (Value::String(left), Value::Char(right)) if operator == Add => {
            Ok(Value::String(format!("{left}{right}")))
        }
        (Value::Char(left), Value::String(right)) if operator == Add => {
            Ok(Value::String(format!("{left}{right}")))
        }
        // `String + int/double/bool` (and the reverse): same concatenation rule
        // the semantic checker and native backend apply.
        (Value::String(left), value) if operator == Add && scalar_text(&value) => {
            Ok(Value::String(format!("{left}{}", value_text(&value))))
        }
        (value, Value::String(right)) if operator == Add && scalar_text(&value) => {
            Ok(Value::String(format!("{}{right}", value_text(&value))))
        }
        // `char` is numeric for arithmetic: its scalar value participates and
        // the result is an int, as in the native backend.
        (Value::Char(left), Value::Int(right)) => {
            arithmetic(Value::Int(left as i64), operator, Value::Int(right))
        }
        (Value::Int(left), Value::Char(right)) => {
            arithmetic(Value::Int(left), operator, Value::Int(right as i64))
        }
        (Value::Char(left), Value::Char(right)) => {
            arithmetic(Value::Int(left as i64), operator, Value::Int(right as i64))
        }
        (Value::Int(left), Value::Int(right)) => {
            let value = match operator {
                Add => left.checked_add(right),
                Subtract => left.checked_sub(right),
                Multiply => left.checked_mul(right),
                Divide if right != 0 => left.checked_div(right),
                Remainder if right != 0 => left.checked_rem(right),
                FloorDivide if right != 0 => left.checked_div(right).map(|quotient| {
                    // Round toward negative infinity; truncated division is off
                    // by one exactly when the signs differ and a remainder exists.
                    if (left % right != 0) && ((left < 0) != (right < 0)) {
                        quotient - 1
                    } else {
                        quotient
                    }
                }),
                Power if right >= 0 && right <= u32::MAX as i64 => {
                    left.checked_pow(right as u32)
                }
                Power => {
                    return Err(RuntimeError::typed(
                        "StateError",
                        "integer exponent must be in 0..=4294967295",
                    ));
                }
                FloorDivide => {
                    return Err(RuntimeError::typed(
                        "IntegerDivisionByZeroError",
                        "integer floor division by zero",
                    ));
                }
                Divide => {
                    return Err(RuntimeError::typed(
                        "IntegerDivisionByZeroError",
                        "integer division by zero",
                    ));
                }
                Remainder => {
                    return Err(RuntimeError::typed(
                        "IntegerDivisionByZeroError",
                        "integer remainder by zero",
                    ));
                }
                _ => None,
            };
            value.map(Value::Int).ok_or_else(|| match operator {
                Divide | Remainder | FloorDivide | Power =>
                    RuntimeError::typed("StateError", "integer overflow"),
                _ => RuntimeError::new("integer overflow"),
            })
        }
        (Value::Double(left), Value::Double(right)) => {
            Ok(Value::Double(float_arithmetic(left, operator, right)))
        }
        (Value::Int(left), Value::Double(right)) => Ok(Value::Double(float_arithmetic(
            left as f64,
            operator,
            right,
        ))),
        (Value::Double(left), Value::Int(right)) => Ok(Value::Double(float_arithmetic(
            left,
            operator,
            right as f64,
        ))),
        _ => Err(RuntimeError::new("invalid arithmetic operands")),
    }
}

fn float_arithmetic(left: f64, operator: BinaryOperator, right: f64) -> f64 {
    match operator {
        BinaryOperator::Add => left + right,
        BinaryOperator::Subtract => left - right,
        BinaryOperator::Multiply => left * right,
        BinaryOperator::Divide => left / right,
        BinaryOperator::Remainder => left % right,
        BinaryOperator::Power => left.powf(right),
        BinaryOperator::FloorDivide => (left / right).floor(),
        _ => unreachable!(),
    }
}

fn compare(left: Value, operator: BinaryOperator, right: Value) -> Result<Value, RuntimeError> {
    let ordering = match (left, right) {
        (Value::Int(left), Value::Int(right)) => left.partial_cmp(&right),
        (Value::Double(left), Value::Double(right)) => left.partial_cmp(&right),
        (Value::Int(left), Value::Double(right)) => (left as f64).partial_cmp(&right),
        (Value::Double(left), Value::Int(right)) => left.partial_cmp(&(right as f64)),
        (Value::Char(left), Value::Char(right)) => left.partial_cmp(&right),
        _ => return Err(RuntimeError::new("invalid comparison operands")),
    };
    let result = match operator {
        BinaryOperator::Less => ordering.is_some_and(|value| value.is_lt()),
        BinaryOperator::LessEqual => ordering.is_some_and(|value| value.is_le()),
        BinaryOperator::Greater => ordering.is_some_and(|value| value.is_gt()),
        BinaryOperator::GreaterEqual => ordering.is_some_and(|value| value.is_ge()),
        _ => unreachable!(),
    };
    Ok(Value::Bool(result))
}

fn identity_hash(id: usize) -> i64 {
    let mut value = id as u64 + 0x9E3779B97F4A7C15;
    value ^= value >> 30;
    value = value.wrapping_mul(0xBF58476D1CE4E5B9);
    value ^= value >> 27;
    value = value.wrapping_mul(0x94D049BB133111EB);
    (value ^ (value >> 31)) as i64
}

fn values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Int(left), Value::Double(right)) => *left as f64 == *right,
        (Value::Double(left), Value::Int(right)) => *left == *right as f64,
        // Containers are reference values: `==` compares identity, exactly like
        // the native backend (pointer compare). The derived `PartialEq` on
        // `Rc<RefCell<Vec<..>>>` would compare *contents*, which made the
        // interpreter answer `[1,2] == [1,2]` → true while native says false.
        (Value::List(left), Value::List(right)) => Rc::ptr_eq(left, right),
        (Value::Set(left), Value::Set(right)) => Rc::ptr_eq(left, right),
        (Value::Map(left), Value::Map(right)) => Rc::ptr_eq(left, right),
        (Value::Iterator(left), Value::Iterator(right)) => Rc::ptr_eq(left, right),
        _ => left == right,
    }
}

