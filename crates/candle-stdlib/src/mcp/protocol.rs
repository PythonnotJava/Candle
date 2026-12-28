use super::*;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

pub(super) const PROTOCOL: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";

pub(super) trait Sink {
    fn cancelled(&mut self) -> bool;
    fn event(&mut self, message: &Value);
}

pub(super) fn error(id: &Value, code: i32, msg: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}})
}

pub(super) fn parse(bytes: &[u8]) -> Result<Value, Value> {
    let v: Value =
        serde_json::from_slice(bytes).map_err(|_| error(&Value::Null, -32700, "Parse error"))?;
    if v["jsonrpc"] != "2.0"
        || !v["method"].is_string()
        || v.get("result").is_some()
        || v.get("error").is_some()
        || v.get("id")
            .is_some_and(|id| !id.is_string() && !id.is_i64() && !id.is_u64())
    {
        return Err(error(&Value::Null, -32600, "Invalid Request"));
    }
    Ok(v)
}

fn validate(v: &Value, s: &Value, path: &str) -> Result<(), String> {
    if let Some(options) = s["anyOf"].as_array() {
        if options.iter().any(|opt| validate(v, opt, path).is_ok()) {
            return Ok(());
        }
        return Err(format!("Invalid type at {path}"));
    }
    let kind = s["type"].as_str().ok_or("Unknown tool schema")?;
    let ok = match kind {
        "integer" => v.is_i64(),
        "number" => v.is_number(),
        "string" => v
            .as_str()
            .is_some_and(|v| s.get("minLength").is_none() || !v.is_empty()),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "array" => {
            let items = v
                .as_array()
                .ok_or_else(|| format!("Expected array at {path}"))?;
            for (i, x) in items.iter().enumerate() {
                validate(x, &s["items"], &format!("{path}[{i}]"))?;
            }
            true
        }
        "object" => {
            let obj = v
                .as_object()
                .ok_or_else(|| format!("Expected object at {path}"))?;
            if let Some(keys) = s["required"].as_array() {
                for name in keys.iter().filter_map(Value::as_str) {
                    if !obj.contains_key(name) {
                        return Err(format!("Missing {path}.{name}"));
                    }
                }
            }
            for (name, x) in obj {
                let field = s["properties"]
                    .get(name)
                    .ok_or_else(|| format!("Unknown {path}.{name}"))?;
                validate(x, field, &format!("{path}.{name}"))?;
            }
            true
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("Expected {kind} at {path}"))
    }
}

impl Server {
    fn call(&self, entry: &Value, params: &Value, sink: &mut dyn Sink) -> Result<Value, String> {
        let mut args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Some(obj) = args.as_object_mut() {
            for (k, v) in entry["defaults"].as_object().unwrap() {
                obj.entry(k).or_insert_with(|| v.clone());
            }
        }
        let tool = &entry["tool"];
        validate(&args, &tool["inputSchema"], "arguments")?;
        let data = self.execute(
            entry["stateful"] == true,
            json!({"index":entry["index"],"args":args}),
            entry["timeout"].as_u64().unwrap_or(self.timeout),
            &params["_meta"]["progressToken"],
            sink,
        )?;
        let mut result = json!({"content":[],"isError":false});
        if let Some(schema) = tool.get("outputSchema") {
            validate(&data, schema, "output")?;
            let text = data
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| data.to_string());
            result["content"] = json!([{"type":"text","text":text}]);
            result["structuredContent"] = data;
        }
        Ok(result)
    }

    pub(super) fn request(&self, v: &Value, sink: &mut dyn Sink) -> (u16, Value) {
        let id = &v["id"];
        let params = &v["params"];
        let meta = &params["_meta"];
        let method = v["method"].as_str().unwrap_or_default();
        if !matches!(method, "server/discover" | "tools/list" | "tools/call") {
            return (404, error(id, -32601, "Method not found"));
        }
        let Some(version) = meta[PROTOCOL].as_str() else {
            return (
                400,
                error(id, -32602, "Missing protocolVersion in params._meta"),
            );
        };
        if version != VERSION {
            let mut response = error(id, -32022, "Unsupported protocol version");
            response["error"]["data"] = json!({"supported":[VERSION],"requested":version});
            return (400, response);
        }
        if !meta[CAPABILITIES].is_object()
            || meta
                .get("progressToken")
                .is_some_and(|x| !x.is_string() && !x.is_number())
        {
            return (
                400,
                error(
                    id,
                    -32602,
                    "Invalid clientCapabilities or progressToken in params._meta",
                ),
            );
        }
        let tools = &self.manifest["tools"];
        let mut result = match method {
            "server/discover" => {
                json!({"supportedVersions":[VERSION],"capabilities":{"tools":{}},"ttlMs":60000,"cacheScope":"private"})
            }
            "tools/list" => {
                if params.get("cursor").is_some() {
                    return (400, error(id, -32602, "Unknown tool cursor"));
                }
                let items: Vec<_> = tools
                    .as_object()
                    .unwrap()
                    .values()
                    .map(|v| &v["tool"])
                    .collect();
                json!({"tools":items,"ttlMs":60000,"cacheScope":"private"})
            }
            _ => {
                let Some(entry) = params["name"].as_str().and_then(|name| tools.get(name)) else {
                    return (400, error(id, -32602, "Unknown tool"));
                };
                if params.get("arguments").is_some_and(|v| !v.is_object()) {
                    return (400, error(id, -32602, "arguments must be an object"));
                }
                self.call(entry, params, sink).unwrap_or_else(
                    |message| json!({"content":[{"type":"text","text":message}],"isError":true}),
                )
            }
        };
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":{"name":self.manifest["name"],"version":env!("CARGO_PKG_VERSION")}});
        (200, json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

struct Stdout(Arc<AtomicBool>);
impl Sink for Stdout {
    fn cancelled(&mut self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    fn event(&mut self, message: &Value) {
        if !self.cancelled() {
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{message}");
            let _ = out.flush();
        }
    }
}

pub(super) fn stdio(server: Server) -> Result<(), String> {
    // Keep consuming cancellation notifications while a tool is running.
    let pending = Arc::new(Mutex::new(HashMap::<Value, Arc<AtomicBool>>::new()));
    let (tx, rx) = mpsc::sync_channel::<(Value, Stdout)>(64);
    let inflight = pending.clone();
    let dispatch = thread::spawn(move || {
        for (v, mut sink) in rx {
            let (_, response) = server.request(&v, &mut sink);
            inflight.lock().unwrap().remove(&v["id"]);
            sink.event(&response);
        }
    });
    let mut input = io::stdin().lock();
    let mut output = Stdout(Arc::new(AtomicBool::new(false)));
    while let Some(buf) = line(&mut input, MAX_BODY).map_err(|e| e.to_string())? {
        let v = match parse(&buf) {
            Ok(v) => v,
            Err(e) => {
                output.event(&e);
                continue;
            }
        };
        if v.get("id").is_none() {
            if v["method"] == "notifications/cancelled" {
                if let Some(cancel) = pending.lock().unwrap().get(&v["params"]["requestId"]) {
                    cancel.store(true, Ordering::Release);
                }
            }
            continue;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let mut map = pending.lock().unwrap();
        if map.contains_key(&v["id"]) {
            output.event(&error(&v["id"], -32600, "Duplicate in-flight request id"));
            continue;
        }
        map.insert(v["id"].clone(), cancel.clone());
        if let Err(e) = tx.try_send((v, Stdout(cancel))) {
            let (v, _) = match e {
                mpsc::TrySendError::Full(value) | mpsc::TrySendError::Disconnected(value) => value,
            };
            map.remove(&v["id"]);
            output.event(&error(&v["id"], -32603, "Server busy"));
        }
    }
    drop(tx);
    dispatch
        .join()
        .map_err(|_| "MCP dispatcher stopped".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_individual_rpc_requests_and_notifications_are_accepted() {
        for raw in [
            r#"[]"#,
            r#"null"#,
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":null,"method":"tools/list"}"#,
        ] {
            assert_eq!(parse(raw.as_bytes()).unwrap_err()["error"]["code"], -32600);
        }
        assert_eq!(parse(b"{").unwrap_err()["error"]["code"], -32700);
        assert!(parse(br#"{"jsonrpc":"2.0","method":"notifications/cancelled"}"#).is_ok());
    }

    #[test]
    fn strict_shape_checks_include_nested_paths_and_nulls() {
        let schema = json!({"type":"object","required":["x"],"properties":{
            "x":{"type":"array","items":{"anyOf":[{"type":"integer"},{"type":"null"}]}}
        }});
        assert!(validate(&json!({"x":[1,null,2]}), &schema, "args").is_ok());
        assert!(
            validate(&json!({"x":[1,true]}), &schema, "args")
                .unwrap_err()
                .contains("args.x[1]")
        );
        assert!(validate(&json!({}), &schema, "args").is_err());
        assert!(validate(&json!({"x":[],"extra":null}), &schema, "args").is_err());
    }
}
