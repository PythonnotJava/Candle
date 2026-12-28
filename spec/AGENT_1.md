# Agent 软件（Candle + Grandeur）—— 第一版

> 位置：`examples/agent/`。用 Candle 标准库 + Grandeur 写的一个能跑的工具调用
> Agent：LLM 客户端 → 工具循环 → transcript → CLI 与 GUI 两个前端。

## 文件

| 文件 | 作用 |
|---|---|
| `llm.candle` | `LlmMessage`（role/content/toolCallId/toolCallsJson）、`LlmReply`（正文/思考/工具调用/用量/诊断）、`LlmToolSpec` |
| `llm_client.candle` | SSE 流式客户端：`LlmClient`（拼请求体、headers、`startTurn` / `stream`）+ `LlmTurn`（可泵回合：`pump()` / `done()` / `cancel()`）+ `LlmToolCallAcc` |
| `tools.candle` | `AgentTool` 基类 + 5 个内置工具 + `AgentTools` 注册表 |
| `agent.candle` | `Agent`（`begin` / `poll` / `run` / `cancelTurn`）、`AgentStep`、`AgentOptions` |
| `agent_cli.candle` | 命令行前端（`argv()` 收问题） |
| `agent_gui.candle` | Grandeur 前端（ThinkingBlock / StreamView / 工具卡片 / 用量 / 停止按钮 / TextField） |

## 协议细节

* 请求：POST `<baseUrl>/chat/completions`，`stream: true`，`Authorization: Bearer <key>`。
* SSE：逐行 `data: {...}`，`payload == "[DONE]"` 结束。
* 增量：`choices[0].delta.content`（正文）、`delta.reasoning_content`（思考）、
  `delta.tool_calls[]`（按 `index` 累积 `function.name` / `function.arguments`）。
* 结束原因：`choices[0].finish_reason`（`stop` / `tool_calls` / `length`）。
* 用量：服务端给 `usage` 就用；**很多兼容端点流式不给** → 用 `Tokens.estimate` 粗估
  （界面里标 `completion=N` 是估的）。

## 工具

| 名字 | 参数 | 说明 |
|---|---|---|
| `read_file` | `{path}` | 读 UTF-8 文本 |
| `write_file` | `{path, content}` | 写文件（返回 diff 与改动行数） |
| `list_dir` | `{path, pattern?}` | 递归列举 / glob |
| `search_text` | `{path, query}` | 按内容搜索（`path:line: text`） |
| `run_command` | `{command, args[], cwd?, timeoutMs?}` | 子进程，带超时，返回 exit/stdout/stderr |

约定：**错误一律返回文本**（`error: ...`）而不是抛异常 —— 模型看到会自己改参数重试，
抛异常会把整个 turn 打断。

## 循环

```text
begin(userText)                 // 消息进历史、起流式回合
  └─ poll(onDelta) 每帧一次      // 取队列里已有的行；不阻塞
       ├─ 还有工具调用 → 执行 → 记 tool 消息 → 起下一轮
       └─ 无工具调用   → 最终答案 → 结束
```

* `run()` 是同步薄包装（CLI 用）；GUI 走 `begin()` + 每帧 `poll()`，**窗口不冻结**。
* **`parallelTools` 真并行**：同一轮里全是只读工具（read_file / list_dir /
  search_text）时走 `parallel for`。`parallel for` 的任务体是 capture-free 的
  （不能引用外层局部），所以输入/结果通过 `AgentParallel` 的**静态字段**进出：
  `prepare()` 填输入 + 清结果槽，任务体 `AgentParallel.results[i] =
  AgentParallel.nth(i)`。实测 4 个 200ms 工具：并行 201ms、串行 802ms。
* 解释器的 `parallel for` 仍是顺序执行（单线程解释器），只有原生后端真并行。
* transcript：`AgentOptions.transcriptPath` 非空时每条消息走 `Transcript.append`
  （JSONL，可续跑）。

## 真实验证

```powershell
$env:DEEPSEEK_API_KEY="<key>"
$env:CANDLE_AGENT_BASE="https://.../v1"
.\\target\\debug\\candlec.exe run examples\\agent\\agent_cli.candle -- "用工具列出工作区顶层目录"
```

* CLI 单轮问答：`say OK and nothing else` → `OK`。
* CLI 工具轮：`list_dir` → 模型看到结果 → 继续调 `read_file` / `run_command` → 最终答案。
* GUI（720×480，Vulkan，真窗口）：问题 + 思考块 + 流式正文 + 工具卡片
  `list_dir {"path":"src"}` 全部渲染；`tokens: completion=152`。
* GUI 无人值守起步：`CANDLE_AGENT_QUESTION` 给预设问题，第 2 帧自动发送。

## 本轮为写 Agent 修掉的编译器问题

1. **普通类的 `.close()` 永远走不到**：解释器把任何对象的 `close` 当成生成器/文件的
   关闭钩子，直接 `return Ok(Value::Void)`。现在只有真 `Value::Generator` /
   `Value::File` 走快路径，其他落到普通方法派发
   （`crates/candle-interpreter/src/parts/part_014_evaluate.rs`）。
2. **`String + int/double/bool`（及反向）拼接**报 `S0020`：
   * semantic：`is_string_concat_operand` 放行（`part_007_check_expression.rs`）；
   * CIR：`string_operand()` 把标量转 `candle_rt_*_to_string` 再 concat
     （`part_006_initialize_class_fields.rs`）；
   * 解释器：`part_016_decode_interpreter_text.rs` 同样的规则。
3. **可空函数值调用** `void Function(int, String)? f` 调 `f(...)` 报
   `S0031 undefined function f`：semantic 先拆 `Type::Nullable` 再匹配 `Type::Function`
   （`part_008_check_assignment.rs`）。
4. **父类没有显式构造函数时**，子类构造报 `S0079 super constructor ... 0 argument(s)`：
   现在 `parent_ctors.is_empty()` 时回退到「隐式零参构造」
   （`part_005_collect_classes.rs`）。
5. **`catch (Exception e)` 里 `e.toString()`** 报 `class layout missing` /
   `method signature missing`：
   * CIR：补 `Exception` / `Error` / `RangeError` … 家族的 `ClassLayout`（带 `message` 字段）；
   * 签名：`Exception__toString(ptr) -> String`；
   * codegen：`declare` + 调用映射 + 虚表需要的 `define ptr @Exception__toString`;
   * runtime：`candle_rt_exception_to_string`（`part_016_perform_http_request.rs`）。
6. **`candlec run` 的 `--` 参数透传**：`--` 之后全部进 `argv()`
   （`crates/candle-cli/src/main.rs`）。
7. **类字段默认值此前完全不生效**（`int kind = 5;`）—— 已在上一提交修好，本轮靠它
   才让 `LlmMessage` / `AgentStep` 这类 DTO 正常。

## 本轮（真并行）又修掉的 3 个编译器 bug

1. **形参/局部变量被静态字段遮蔽**：CIR 的 `Expression::Name` 解析顺序是
   `常量 → 静态字段 → super → 局部`，所以
   `static void prepare(List<String> names) { C.names = names; }` 的右值 `names`
   取到的是空的静态字段，赋值变自赋值。现在**局部变量优先**于静态字段
   （`part_0052_lower_expression_group_2.rs`；`expression_type` 本来就对）。
2. **`Class.staticList.add(x)` 解释器不支持**：静态方法里对静态 List 字段调
   `.add` / `.contains` / `.clear` / `.length`，解释器只处理过 `AtomicInt` 的静态
   字段方法，其余会走通用 Member 路径 → `undefined variable Class`。现在补上了
   静态 List 字段的方法派发（`part_014_evaluate.rs`）。
3. **`Class.staticList[i] = v` 解释器不支持**：索引赋值的接收者是静态字段
   （`Expression::Member`）时只认 `Expression::Name`，报
   `indexed assignment requires a List or Map variable`。现在静态字段的 List
   也能按索引赋值（`part_015_evaluate_unary.rs`）。

## 已知限制

* 工具调用回填的 `tool_call_id` 用 `call_<index>`（没回传模型给的 id）。
* 没有多轮上下文压缩（长对话会一直涨 token）。
* 思考块用 `ThinkingBlock`，但它是整段 `push`（不是增量 push）。
* GUI 里工具卡片只显示一行摘要（结果截断在 CLI 里看）。
