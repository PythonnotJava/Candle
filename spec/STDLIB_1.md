# 标准库（Agent 向）—— 现状与设计

> 目标读者：写 Candle 程序的人。状态：**P0~P2 全做完，P3 除 Markdown 解析
> 外做完**（Markdown 解析在第三方库 `pkgs/markdown`，不在标准库）。

## 分层

```text
lib/core/*_ext.candle        Candle 门面（类 + 静态方法），prelude 自动加载
        │  调用
crates/candle-stdlib         纯 Rust 实现（无状态、可单测）
        │  由
crates/candle-runtime         extern "C" 桥（part_021 / part_022）
crates/candle-interpreter     直接调 candle-stdlib（part_019）
```

**一处定义**：`crates/candle-stdlib/src/primitives.rs` 的 `PRIMITIVES` 表是
唯一清单。semantic（名字可见性）、CIR（lowering → `Instruction::StdCall`）、
LLVM codegen（`declare` + 调用）、解释器（按名字分派）四处都读这张表 ——
**新增一个原语只改一行**。

## P0（缺了不算 Agent）

| 能力 | Rust 模块 | Candle 门面 | 关键 API |
|---|---|---|---|
| JSON 值树 | `json.rs`（serde_json → 扁平节点表 + 句柄） | `Json` / `JsonDoc` / `JsonValue` | `Json.parse(text)`、`doc.get("choices[0].delta.content")`、`asString/asInt/asBool/isNull`、`keys()`、`stringify()` |
| 流式 HTTP（SSE） | `streamx.rs`（后台线程跑 `curl -N`，队列 + poll） | `HttpStream` | `HttpStream.start(url, body, headers)`、`poll()`、`done()`、`stop()`、`status()` |
| 子进程 | `processx.rs` | `Process` / `ExecResult` / `CancelToken` | `Process.exec(program, args, cwd)`、`execTimeout`、`spawn`/`kill`、`CancelToken.create()` |
| 文件读写 / 递归列举 | `fsx.rs` | `Fs` | `readText`/`writeText`/`appendText`/`exists`/`size`/`modified`/`walk`/`glob`/`grep`/`join`/`normalize`/`parent`/`basename`/`extname` |

## P1（稳定性 / 工具质量）

| 能力 | 实现 | API |
|---|---|---|
| 取消 + 超时 | `processx.rs`（CancelToken）+ `execCommandTimeout` | `CancelToken`、`Process.execTimeout(..., ms)`（超时 → `-2`） |
| HTTP 自定义 header | `httpx.rs`（`curl -i`，解析状态行/头/体） | `Http.get(url, headers)` / `Http.post` / `Http.postJson` / `getRetry` / `postRetry`。**`Authorization: Bearer ...` 终于能传了**（老 `httpPost` 只有 Content-Type） |
| 日志 | `agent::log` | `Log.level(Log.Warn)`、`Log.toFile(path)`、`Log.info/warn/error/debug` |
| URL / 编码 | `encode.rs` | `Encode.base64/fromBase64/base64Url/hex/fromHex/url/urlPath/unurl/query`、`gzipHex`/`gunzipHex` |
| 正则 | `regexp.rs`（编译缓存 64 条） | `Regex.compile(p)`、`matches`/`find`/`findAll`/`replaceAll`/`replaceFirst`/`split`/`count` |
| 路径 | `fsx.rs` | `Fs.join/normalize/parent/basename/extname`（`/` 分隔，跨平台一致） |
| 字符串补齐 | `lib/core/string_ext.candle`（reflect String） | `charAt` / `toUpperCase` / `toLowerCase` / `trimLeft` / `trimRight` / `lines` / `splitBy` + 顶层 `joinLines` |

## P2（能用到好用）

| 能力 | 实现 | API |
|---|---|---|
| 绝对时间 / 日期 | `datetime.rs`（Howard Hinnant civil-from-days，UTC + 偏移） | `Time.fromMillis`、`DateTime.format("yyyy-MM-dd HH:mm:ss")`、`iso()`、`weekday()`、`Time.parse(iso)`、`Time.durationText` |
| 并发：通道 | `agent::chan`（VecDeque + 轮询） | `MsgQueue.open()` → `send` / `recv(timeoutMs)` / `pending` / `release()` |
| 取消 | `processx::CancelToken` | 见 P1 |
| 配置 + 数据目录 | `kv.rs` + `agent_ext.candle` | `Config.open(path)`、`config.text/number/flag`、`config.envOr`、`config.save(json)`；`AppDir.config()` / `AppDir.of(app)` |
| 会话持久化 | `kv.rs`（JSONL） | `Transcript.open(path)`、`append(role, content)`、`lines()`、`count()`、`countRole(role)` |
| 凭据 | `secret.rs` | `Secrets.get(name)`（`CANDLE_SECRET_<NAME>` → `<NAME>` → `secrets.json`）、`Secrets.set` / `remove` |
| 哈希 / 随机 | `hash.rs` | `Encode.sha256Hex` / `sha1Hex` / `hmacSha256Hex` / `uuid` / `randomInt` / `randomUnit` / `seed` |

## P3（体验层，除 Markdown 外已做）

| 能力 | 实现 | API |
|---|---|---|
| Markdown 解析 | **不在标准库** → `pkgs/markdown/` | `import markdown.markdown;`（见 `pkgs/markdown/README.md`） |
| 文件搜索 | `fsx.rs` | `Fs.grep(root, needle)`（`path:line: text`）、`Fs.walk`、`Fs.glob` |
| Diff | `agent::diffx`（LCS DP，>4M 格退化为整替换） | `Diff.unified(before, after)`、`Diff.changedLines`、`Diff.same` |
| Token 估算 | `agent::tokens`（CJK 1 字 = 1、拉丁 4 字符 = 1） | `Tokens.estimate(text)`、`Tokens.truncate(text, limit)`（**粗估**，不是 BPE） |
| gzip | `encode.rs`（flate2） | `Encode.gzipHex` / `gunzipHex`（hex —— Candle 的 String 必须 UTF-8） |

## 明确的限制

- `Tokens` 不是 BPE 分词器（只用于预算护栏，不能算账单）。
- `Secrets` 不做系统 keyring（Windows Credential Manager 未接），只做
  env → `%APPDATA%\Candle\secrets.json`。
- `Http` / `HttpStream` 每次请求起一个 `curl` 进程（无连接池）；`CANDLE_CURL`
  可覆盖 curl 路径。
- `HttpStream` 在后台线程里读，**`poll` 不是阻塞的** —— 调用方要自己
  `sleep` / 重绘循环。
- `MsgQueue` 的 `recv` 用 2ms 轮询而非条件变量。
- 一次性 HTTP 只在解释器/原生的 `HttpResponse` 上给 status / body / header，
  没有 streaming chunk 回调。

### 本轮修掉的四条「名不副实」（之前声称有、实际没有）

1. **HTTP 超时**：`httpx.rs` 之前没有 `--max-time`，网络挂住会永久阻塞。
   现在默认 60 s（`CANDLE_HTTP_TIMEOUT` 可改），并有显式版
   `Http.getTimeout(url, headers, ms)` / `Http.postTimeout(url, body, headers, ms)`
   —— 超时走**抛出异常**的路径（和网络错误一致，可以 `try/catch` 接住）。
   实测连黑洞地址 `10.255.255.1` + 800ms 超时 → **814ms 切断**。
2. **子进程环境变量注入**：`processx::exec` 一直有 `env` 参数，但门面传的是空表。
   新增 `Process.execEnv(program, args, cwd, env, timeoutMs, cancelHandle)`
   / `Process.execWithEnv(...)`（`env` 是 `NAME=VALUE` 列表）。
   实测 `CANDLE_TEST_VAR=injected-ok` 能被子进程读到。
3. **`CancelToken` 接到子进程上**：之前只能自己置位自己查，不中断任何东西。
   现在 `exec_ex()` 在轮询循环里查 token，命中就 kill 子进程（返回 -2）。
   实测：先 `token.cancel()` 再 `execEnv`（`ping -n 4` ≈ 3s）→ **13ms 返回**。
4. **`MsgQueue` 的 4096 上限**：门面注释写了上限，Rust 里是 `VecDeque::push_back`
   无界。现在 `MAX_QUEUED = 4096`，满了 `send` 返回 false。
   实测 4200 次 send → 4096 成功 / 104 失败。

### 原来「仍缺的」两条，已补掉

原记录：

- ~~`CancelToken` 还没接到 `HttpStream`（流式中断请用 `stream.stop()`）。~~
  → **已接**：`HttpStream.startWithToken(url, body, headers, tokenHandle)` /
  `startGetWithToken(url, headers, tokenHandle)`。读线程循环里同时查
  `state.cancelled` 与 `processx::cancel_flag(state.token)`，命中就 kill curl。
  单测 `streamx::tests::a_signalled_cancel_token_stops_the_stream` 覆盖
  （token 已置位 → 流在 10s 内结束）。
- ~~一次性 HTTP 没有 chunk 回调（要看增量必须用 `HttpStream`）。~~
  → **已补**：`HttpStream.pollChunk()` / `pendingChunks()` —— 读线程每次
  `read()` 到的**原始字节**也进一个独立队列（`chunks`），不按行切。没有换行
  的响应（进度条、单行 JSON 流）用这个；SSE 仍走 `poll()`（按行）。

### 附带新增的原语（做 Markdown 图片时需要的）

- `Http.download(url, path, headers, timeoutMs)` → 字节数（失败 -1）。
  用 `curl -o` 直接把响应体写文件，**字节不经过 String**，PNG/JPEG 这类
  二进制不会被 UTF-8 破坏。实测下 `placehold.co` 的 PNG：7485 字节，
  文件头 `PNG

` 正确。
- `Fs.writeBytes(path, data)` / `Fs.readBytes(path)` —— 原始字节（一字符一字节
  的 latin-1 串，`base64Decode` 出来的那种）。双向双后端一致。

### 顺带修掉的两个异常匹配 bug（写验收用例时撞出来的）

1. **native 端 `catch (Exception e)` 接不住 HTTP 异常**：`candle_rt_exception_matches`
   沿 `type_registry` 往上走，但 `TYPE_HTTP_EXCEPTION`（id 39）从来没登记过
   （`module.types` 只到 id 34 左右）。查不到父类时它兜底返回
   `expected_type == 3`（CIR 的 `Object`），所以 `Exception`（id 20）永远不匹配，
   异常直接逃逸成 "Unhandled exception"。修法：在 CIR 的 `types` 表里补
   `HttpException`（39, parent 20）与 `HttpResponse`（38, parent 3）。
2. **解释器端同理**：`is_runtime_subclass` 的 `standard_parent` 表里没有
   `HttpException` / `IOException` / `FileNotFoundError` 一族；而且
   `httpGetTimeout` / `httpPostTimeout` / `httpPostWithHeaders` 抛的是
   `RuntimeError::new(...)`（不带类型）而不是 `RuntimeError::typed("HttpException", ...)`。
   现在补上父类链 + 改成 typed，`catch (Exception e)` 两边都能接住。
   实测 `try { Http.getTimeout(...) } catch (Exception e)` → 两端都输出 `http-caught`。

验收用例：`examples/stdlib_caps.candle`（已登记进 e2e，双后端逐字节一致）。

## 编译器修复（本轮，被 stdlib 逼出来的）

1. **类字段默认值（`int kind = 5;`）此前完全不生效**：CIR 的
   `initialize_class_fields` 只处理构造参数对应的字段，从未处理字段声明上的
   initializer；解释器同样把字段占成 `Value::Null` 后没人求值。现已两边都补：
   `ClassLayout.field_defaults` + `part_006` 在父类初始化前跑一遍默认值；
   解释器构造前用 `evaluate_in_class` 跑一遍。
2. `pkgs/...` 单段 import 时 `package_module` 的切片越界 panic（`parts.len() - 1`
   在 len<2 时）→ 改 `saturating_sub` 迭代器。
3. `prelude` 加载失败此前静默（`if let Ok(...)` 吞掉）→ 现在 stderr 报文件路径与
   原因，`CANDLE_TRACE_PRELUDE=1` 列出已加载模块。
4. 字体回退：`text.rs` 的整行换字面逻辑让 `H₂O` 的下标消失（msyh 也没有 U+2082）
   → 改为逐字符挑字面（`ShapedLine.glyph_cjk` 记录每个字形的字面来源）。

## 验收

```powershell
candlec run examples/stdlib_agent.candle --backend interpreter
candlec run examples/stdlib_agent.candle          # 原生；两份输出逐字节一致
cargo test -p candle-stdlib --lib                # 29 passed（Rust 层单测）
```

`examples/stdlib_caps.candle` 覆盖：HTTP 超时 / 子进程 env 注入 / 取消令牌中断子进程 / MsgQueue 4096 上限（双后端逐字节一致）。

`examples/stdlib_agent.candle` 覆盖：JSON 嵌套路径、编码/哈希、时间、
正则、文件系统、子进程、带 header 的 HTTP、配置与 JSONL 会话、日志级别过滤、
diff、通道、token 截断。
