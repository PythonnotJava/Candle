# 语法冻结决议（Frozen Decisions）

本文件记录**已经拍板、不再反复讨论**的语法取舍。任何改动都必须先改这里。

## 1. 已冻结：保留但不扩张

| 项 | 决议 |
|---|---|
| `when` | **保留**。Candle 唯一的条件循环，取代传统 `while`。不引入 `while`。 |
| `switch` / `case` | **冻结：不引入**。控制流设计已定。 |
| `enum` | **冻结：不引入**。用 `final class` + `static final` 常量代替。 |
| `abstract` | **冻结：不引入**。抽象能力用 `ellipsis class` 接口表达。 |
| `typedef` | **保留**。与 `alias` 分工：`alias` 是类型推断声明，`typedef` 是类型别名（只能写在全局）。 |
| `reflect` | **保留**，但禁止继续扩张形态。只允许"给已有类型外挂方法 / 计算 getter"，不加字段、不改内存布局、不出现在 final class 上、内部不能用 `@operator`。类自身同名成员优先（遮蔽，不是覆盖）。 |
| `Function` | **保留为关键字**（不是普通类型名）。它是函数类型字面量 `R Function(A, B)` 的语法支点，Parser 在 `type_reference.rs` 里对它有专门分支。 |
| `public` / `private` | **保留**。`public` 是默认值的显式写法，`private` 有真实语义（S00xx 访问检查 + 构造器可见性）。 |
| `assert` | **保留为关键字**。它是**类型断言运算符**（`x assert T`），不是"断言函数"——不能降级成库函数，否则改的是语法本身。 |
| `ellipsis` | **保留单一关键字，两种语法用法**：`ellipsis class`（接口）、`ellipsis` 修饰的无体函数声明（外部函数）。**不拆成不同关键字**。第三种用法（函数体内 `ellipsis;` 语句）**已删除**（决议 B）——"待实现"改由 prelude 库函数 `unimplemented()` 表达，运行即抛 `UnimplementedError`，与 Rust `todo!()` 同义。AST 节点 59 `EllipsisStatement` 废弃但保留编号，不复用。 |
| `->` | **不作为语法**。Lexer 仍输出 `ReservedArrow`（编号 101）以保持稳定 Token ABI，Parser 明确拒绝。生效箭头是 `=>`。 |

## 2. 新增：已实现的运算符

| 运算符 | 语义 | 备注 |
|---|---|---|
| `**` | 幂运算，**右结合** | `2 ** 3 ** 2 == 512`；比一元负号更紧，`-2 ** 2 == -4`；可被 `@operator __pow__` 重载 |
| `~/` | 整除，**向下取整** | `7 ~/ 2 == 3`，`-7 ~/ 2 == -4`；可被 `@operator __floordiv__` 重载 |

两者都贯通 Lexer → Parser（二分优先级表）→ Semantic → CIR → Interpreter → LLVM/Runtime。
整数溢出 / 除零走 Candle 异常（`candle_rt_int_pow` / `candle_rt_int_floordiv`），不 trap。
Token 编号：`StarStar` = 106、`TildeSlash` = 107（**追加在末尾**，已有编号未重排）。

## 3. 文档修正

- `template/` 下 8 个模板与 `template/README.md` 已重写：删掉了 `while` / `new` /
  `interface` / `implements` / `extends` / `extension` / `finally` / `switch` /
  `@async` / `@parallel` / `@inline` / `@pure` / `@test` / `/* */` 这些不存在的写法。
  8/8 模板现在 `candlec check` 通过且能 `run --backend interpreter` 正常执行。
- `keywords.txt` 里 `**` 的悬空说明已改为明确的幂运算与整除条目。
- `grammar_template/symbol/operator_methods.candle` 补上了 `__pow__` / `__floordiv__`。

## 4. 仍待处理（不属于本次决议）

- `scripts/audit-builtins.py` 仍只 grep 5 个 `lib.rs`，而主 crate 早已拆成
  `src/parts/*.rs`，导致 34 条覆盖全部假阴性（exit 1）。审计器本身失效。
- `bootstrap/` 目录不在当前 checkout 中，`scripts/audit-syntax.py` 因此 exit 1。
- `parallel` 的 reduction 只支持单一 `int += expr`；`atomic` 共享类型、跨线程 GC
  safepoint、任务失败的 Candle 异常传播 均未实现。

## 5. 标准库 prelude（本轮新增）

- 编译器自动加载 `lib/core/tostring.candle` 与 `lib/core/string_ext.candle`
  （见 `crates/candle-modules/src/lib.rs` 的 `PRELUDE_FILES`），任何 `.candle`
  文件都能直接用 `1.toString()`、`"a b".split(' ')` 等。
- 这两个文件**只含 `reflect` 扩展**（匿名声明），不会污染用户模块作用域。
  `lib/core/convert.candle` / `lib/core/list_ext.candle` 提供的是顶层函数，
  会被 name-mangling，因此**不进 prelude**，必须显式 `import`。
- 同一类型允许多个 `reflect T { ... }` 块。查找逻辑已改为扫描**全部**匹配的
  extension（`ExtensionLayout` / interpreter `extension_matches`），
  之前只取第一个，导致 prelude 的 `String#toString` 与 stdlib 的 `String#split`
  互相遮蔽（第二个块的成员被静默忽略）。
- `int` / `double` / `bool` / `char` / `String` 的 `toString()` 用 `reflect`
  纯 Candle 实现，不改编译器。`double.toString()` 保留 `.0` 后缀（`2.0` -> `"2.0"`）。

## 6. 审计脚本修复

- `scripts/audit-builtins.py` 已改为 glob 整个 crate 的 `src/**/*.rs`
  （原来只看 5 个 `lib.rs`，主 crate 早已拆成 `src/parts/*.rs`，
  造成 34 条覆盖全部假阴性）。现在 35/35 全绿。
- `scripts/audit-syntax.py` 与 `candle-parser` 的
  `production_parser_handles_project_candle_sources` 已对缺失的 `bootstrap/`
  目录降级（存在才检查），不再因它 exit 1。

## 7. `reflect List<T>` 现已可用

修好了 `reflect List<T>` 的运行时查找：

- 单态化把 `reflect List<int>` 的目标改写成具体类名 `List__int`，
  而 CIR（`extension_method`/`extension_getter`）和解释器
  （`extension_matches`）的查找只匹配未特化的 `List`。
- 现在两边都按「截掉第一个 `__` 的基名」比较；CIR 的 `List__` 分支
  （成员、方法、getter 三处）在未知成员时回落到 extension 查找；
  解释器的 `Value::List` 成员访问在 `length`/`isEmpty` 未命中时也不再直接报错。

`examples/reflect_generic.candle` 验证：`reflect List<int>` 的方法（`sumOf`/`maxOf`）
和 getter（`firstOrZero`/`lastIndex`）、`reflect List<String>` 的方法（`joinWith`）
在两种后端输出一致。已知限制：`reflect` 里的 getter **不写 `get`**，
写 `int get x => ...` 会报 P0137。

## 8. `static` 字段可变赋值（本轮新增）

之前 `Counter.total = 5` 报 `S0025 undefined variable C`，类内 `total = total + 1`
报运行时 `undefined variable`。现在三种写法都支持，两种后端输出一致：

| 写法 | semantic | CIR | 解释器 |
|---|---|---|---|
| `Class.field = v` / `+=` | `check_assignment` 的 Member 分支先匹配 `class.fields` 且 `is_static` | `lower_assignment` 写 `StaticStore`（复合赋值展开成 `StaticLoad` + `Binary`） | `evaluate_assignment` 写 `static_fields["Class::field"]` |
| static 方法内裸名 `field = v` | 同上，按 `current_class` 查 static 字段 | 同上 | 同上 |
| `Class.staticMethod(args);`（语句） | — | `lower_discarded` 里新增 static 方法分支（**static 方法没有隐式 `this`，所以实参数 == 形参数**） | 已有 |

配套：CIR 的 `expression_type` 现在允许「类名当值」返回 `Object(class.id)`
（`Class.staticField` / `Class.staticMethod()` 的接收者需要它）。
`static final` 字段仍然不可赋（S0026）。

## 9. 标准库方法版 + prelude

`PRELUDE_FILES` = `tostring` + `string_ext` + `list_methods`。
`reflect List<int>` / `reflect List<String>` 的方法现在是真正的方法调用
（`values.sumOf()`），旧的顶层函数名（`sumInts` 等）留在 `lib/core/list_ext.candle`
里转调，保持兼容。

**已知限制**：`reflect` 方法里不要改 `this` —— 解释器按值传递 List（扩展方法拿到拷贝），
原生后端按引用，`this.add(...)` / `this[i] = ...` 在两端行为不同。所以标准库方法一律只读
或返回新 List。

## 10. parallel for 的归约运算符（本轮新增）

之前只有单一 `int += expr` 的 worker-local 归约。现在识别 5 种形态（单语句循环体）：

| 循环体 | 运算 | worker 单位元 | 主线程合并 |
|---|---|---|---|
| `total += expr;` | Add | 0 | `initial + subtotal` |
| `total -= expr;` | Subtract | 0 | `initial - subtotal` |
| `total *= expr;` | Multiply | 1 | `initial * subtotal` |
| `if (expr > best) { best = expr; }` | Max | i64::MIN | `max(initial, subtotal)` |
| `if (expr < best) { best = expr; }` | Min | i64::MAX | `min(initial, subtotal)` |

（`if` 那两个也接受镜像写法 `best < expr` / `best > expr`。）

实现要点：
- `Instruction::ParallelForRun` 新增 `reduction: Option<ParallelReductionOp>`；
  `+=` 仍走原符号 `candle_rt_parallel_for_reduce_add`（ABI 不变），其余走新的
  通用入口 `candle_rt_parallel_for_reduce(task, start, end, out, op)`，`op` 取 0/1/2/3。
- 五种运算都满足结合律，所以 worker 局部折叠 + 主线程合并的结果与串行一致。
- 顺带：`parallel for` 的 `i <= end`（闭区间）现在也支持，原生后端按 `end + 1` 处理
  （之前只认 `i < end`）。

**仍缺**：多变量归约（同一循环里同时归约两个变量）、`atomic` 共享对象、
跨线程 GC safepoint / stop-the-world、任务失败时的 Candle 异常传播与组取消；
非归约循环体仍必须 capture-free（读外层局部变量会报 unknown local）。

## 11. 并行运行时补齐（本轮新增，Agent 场景）

上一轮列的四项「深水区」现在全部落地。

### 11.1 多变量归约（loop fission）

同一个 `parallel for` 里可以归约多个变量：循环体的每条可归约语句各生成一个
worker 任务（`__parallel_for_task_N`），各自做 worker-local 折叠、各自在主线程合并。
`ParallelForPlan` 从「单 function」改成 `runs: Vec<ParallelForRun>`，
`lower_parallel_for` 循环发射 N 条 `ParallelForRun`。

支持 `+=` / `-=` / `*=` / `if (x > best) best = x;`（max）/ `if (x < best) best = x;`（min），
且各语句必须指向**不同**变量（同变量两次归约退回「普通 capture-free 任务」）。

### 11.2 `atomic` 共享计数

`Class.staticAtomic.add(1)` 这类**静态字段持有的 AtomicInt** 现在在解释器里也能用了
（之前报 `undefined variable Class`，原生后端早已支持）：
`evaluate` 的成员调用分支先解析「`Class.staticField`」再分派 AtomicInt 方法，
并把 AtomicInt 的方法表抽成 `atomic_int_method`（`load`/`store`/`add`/`subtract`/
`fetchAdd`/`compareAndSwap`）。

限制仍在：**局部变量持有的 AtomicInt 在原生后端的并行任务里仍被拒绝**
（`native parallel task cannot capture outer local`），因为任务函数是 capture-free 的。
要用共享计数器就放 `static` 字段（示例见 `examples/parallel_agent_tools.candle`）。

### 11.3 任务内 `throw`：异常传播 + 组取消

以前 worker 里 `throw` 会被直接吞掉（异常槽是进程全局的，join 后没人管）。现在：

- runtime 新增 `ParallelFailure`：worker 检测到 `candle_rt_exception_has()` 就把
  pending exception「取走」（`candle_rt_exception_take`），第一个非空的胜出，
  并置 `cancelled`；其余 worker 看到 `cancelled` 立刻停止领取新迭代（**组取消**）。
- merge 之后（`join` 完成）在发起线程上 `propagate()`：把记录下来的异常对象重新
  放进**该线程**的 pending slot，于是 `try { parallel for ... } catch (e)` 能捕获，
  没有 `try` 就是普通的未捕获异常（进程 exit 1）。
- CIR 侧在 `ParallelForRun` 之后 `propagate_pending_exception_now()`，把异常路由到
  外层 `try`，或作为 `ExceptionReturn` 逃出当前帧。

### 11.4 跨线程 GC safepoint / 线程局部异常槽

`pending_exception` 从「进程全局 Mutex」改成**线程局部槽**（`thread_local!`）。
否则并发 worker 的 throw 会互相覆盖，也会覆盖主线程的异常。该槽地址在首次使用时
以 `heap.roots.push(...)` 注册成 GC root，所以：

- 并行区的 safepoint 屏障（`SafepointBarrier` / `GC_SAFEPOINT_REQUESTED`）在 worker
  之间达成一致后，由最后一个到达的 worker 执行 `collect()`；
- `collect()` 会 mark 每个线程已注册的异常槽，**正在传播的异常对象不会被扫掉**；
- `Heap::collect()` 里原先特判 `pending_exception()` 的代码已删除（现在是普通 root）。

`safepoint_barrier_poll` 的 consensus 不变量未被破坏：被 `cancelled` 提前 break 的
worker 仍会在 join 等待循环里调用 `poll`。

**验证**：`examples/parallel_agent_tools.candle`（解释器与原生后端输出逐字节一致）：
多变量归约 4950/100、static AtomicInt 计数 100、任务内 throw 被 catch、reduce+max 混用 1275/50。

## 12. OS 基础库 + 混合参数（本轮新增）

### 12.1 OS 基础库（runtime 内置，无新语法）

| 函数 | 签名 | 说明 |
|---|---|---|
| `now()` | `int` | 毫秒级 Unix 时间戳 |
| `sleep(ms)` | `void` | 休眠 |
| `getenv(name)` | `String` | 未定义返回空串 |
| `mkdir(path)` | `bool` | `mkdir -p` 语义 |
| `removePath(path)` | `bool` | 文件或目录（递归）都能删 |
| `listDir(path)` | `List<String>` | 按字典序排序，确定性 |
| `argv()` | `List<String>` | `argv[0]` 是程序路径 |
| `exit(code)` | `void` | 立刻退出；解释器会先把已缓冲的 `print` 输出刷出去 |

实现路径：semantic 函数表 → CIR 签名（`listDir`/`argv` 走新指令 `ListDir`/`Argv`，
其余走普通 `Call` + 特殊符号名）→ LLVM `declare` → runtime `candle_rt_*` → 解释器同名分支。
示例：`examples/os_basics.candle`（双后端输出逐字节一致）。

### 12.2 位置参数 + 命名参数可以混用

之前 `int f(int a, {int b = 0})` 报 `P0001`。Parser 现在允许 `{` 在参数列表的
**任意位置**开始命名参数组（函数声明与构造器声明两处都改了）。
`candle-bind` 也补上了「类名 → 构造器参数表」的签名，所以
`class C { C(this.a, {int b = 0}); }` + `C(1, b: 5)` 能正常绑定。

### 12.3 两个真实缺陷（本轮修复）

- **文件打开失败后原生后端空指针崩溃**：`candle_rt_file_open` 返回 null 并留下
  pending exception，但 CIR 只用 `check_pending_exception_now()`（只处理「有 try」的情况），
  没有 `try` 时异常被忽略，随后 `field_set` 去写 null 句柄 → segfault。
  改用 `propagate_pending_exception_now()`，并在 15 个 `candle_rt_file_*` 函数入口
  加了 null 句柄守卫。现在两后端都是「异常 → exit 1」。
- **解释器 `exit()` 丢掉已打印的输出**：解释器把 `print` 缓冲在 `output` 里，
  CLI 跑完才写；`exit()` 直接 `process::exit` 就把缓冲丢了（原生后端是流式输出）。
  现在 `exit()` 先 flush。

### 12.4 泛型类型的静态成员访问

`Array<float>._allocate(...)` 这种「特化类型 + 点号」的写法之前 Parser 直接报
`P0051`（`TypeApply` 只接受 `Type(...)`）。现在 `try_finish_type_apply`
也接受 `.`，于是 `A<int>.make()` 这种泛型类静态方法调用可用。
顺带修了 `candle-generics` 里「未知泛型」的错误路径。

**注意**：`Array` 本身仍不是语义层已知的类（`lib/panum/array_bootstrap.candle`
只是规范源，编译器不加载），所以 `Array<double>._allocate(...)` 在语义层
仍会报 `undefined variable Array__double`。要真正启用 panum，还需要：

1. 语义层把 `Array<T>` 注册为 prelude 泛型类（字段 `shape`/`ndim`/`size`/`dtype`）；
2. 把 15 个 `@builtin` 原语接到已有的 `candle_array_*` runtime 符号上；
3. 解释器补 `ObjectPayload::Array` 分支（目前解释器完全没有 Array 支持）。

### 12.5 panum 现状（排查结论）

`lib/panum/*.candle` 此前**全部**过不了 `check`（10 个文件、共 500+ 错误）。
本轮按 Candle 真实语法做了批量修正，当前最终状态：

| 文件 | 结果 |
|---|---|
| `array.candle` / `array_bootstrap.candle` | 仅 `S0003`（库文件无 `main`，正常） |
| `fft.candle` / `linalg.candle` / `random.candle` / `stats.candle` | 仅 `S0003`（同上） |
| `fft_bootstrap.candle` / `linalg_bootstrap.candle` / `stats_bootstrap.candle` / `random_bootstrap.candle` | 卡在 `generic monomorphization failed: type \`Array\` is not generic` |

**结论：panum 的功能还不完整，卡点不在语法，在 `Array<T>` 没进编译器的类型体系。**

- 语法层面能修的都修了（见下），6 个文件现在只报「缺少 main」这一条。
- 剩下 4 个 bootstrap 文件报 `type \`Array\` is not generic`：因为
  `Array<T>` 只在 `lib/panum/array_bootstrap.candle` 里声明，而编译器
  **不自动加载 `lib/`**（只有 prelude 那 3 个文件会被加载）。
  所以语义层没有 `Array` 类、`candle-generics` 也不认它是泛型。
  - 临时把 `"Array"` 加进 `candle-generics` 的 `is_prelude_generic` 试过：
    泛型这关过了，但紧接着语义层报
    `undefined variable Array__double` / `undefined variable DType` / `undefined method _set_flat`
    —— 因为 `Array` 的类定义不在编译单元里，**没有方法表也没有字段表**。
    所以这条临时改法已回退，不加半吊子的支持。

**要真正让 panum 跑起来，还需要三件事**（都是编译器/运行时侧，不是改 `.candle` 文件）：

1. 语义层把 `Array<T>` 注册为 prelude 泛型类（字段 `shape` / `ndim` / `size` / `dtype`，
   方法 `sum` / `add` / `mul` / `sub` / `pow` / `sqrt` / `abs` / `min` / `max` /
   `_parallel_map` / `_set_flat` / `_get_flat` 等）；
2. 把 `array_bootstrap.candle` 里的 15 个 `@builtin` 原语接到已有的
   `candle_array_*` runtime 符号上（runtime 侧 15 个符号是齐的）；
3. 解释器补 `ObjectPayload::Array` 分支 —— **解释器目前完全没有 Array 支持**。

本轮批量修掉的「不存在的语法」（panum 是按一套想象中的语言写的）：

| 原写法（错） | 改为（对） |
|---|---|
| `enum DType { Int, Float, ... }` | `final class DType { static final int Int = 0; ... }` |
| `@parallel` 注解 | 删除（无此注解） |
| `Function<R>(T)` | `R Function(T)` |
| `float` / `complex` | `double`（Candle 只有 int/double） |
| `signal` 作参数名 | `samples`（`signal` 是 parallel 的关键字） |
| `lambda` 作参数名 | `lambda_value`（`lambda` 是关键字） |
| `while` | `when` |
| `(T x) => expr` | `lambda (T x) => expr` |
| 方法级泛型 `choice<T>` | 去掉 `<T>` |
| 元组返回 `(a, b)` / 元组解包 `(A a, B b) = f()` | 只保留第一个值 |
| lambda 块体里有 `if/return` | 改成三元表达式 |
| `1e-10` 科学计数法 | 十进制小数字面量 |
| `Array<double>._allocate(...)` 的 `Type<T> .` 写法 | 已在 Parser 修好（`try_finish_type_apply` 接受 `.`） |
| `{String mode = "full"}` 与位置参数混用 | 已在 Parser 修好；但 `candle-bind` 对「非静态可解析目标」的命名实参仍拒绝，panum 里那 3 处已改写成位置参数 |
| 类方法与 `Object` 继承 `: super(...)` | 去掉 `inherit Object`（`Object` 的构造器不接受参数） |

顺带修好的语言特性：
- **混合参数**：`int f(int a, {int b = 0})` 和 `C(this.a, {int b = 0})` 现在都能过（之前 `P0001`）。
- **lambda 返回类型推断**：`expr_type` 现在认识 `?:` / 一元 `-` `!` `~` / `??` / 括号 / 类型断言，
  所以 `lambda (double x) => x < 0.0 ? -x : x` 这种能过（之前报
  "a Lambda must return a directly inferable value"）。
- **泛型类型静态成员**：`A<int>.make()` 可用。

## 13. panum（Array<T>）已打通到可运行

上一轮只把 panum 的语法改对（check 过），本轮把 `Array<T>` 真正接到编译器和
运行时上，现在 `Array<double>` 在**两个后端**都能跑。

### 13.1 做了什么

1. **`Array<T>` 进 prelude**：`crates/candle-modules/src/lib.rs` 的
   `PRELUDE_FILES` 增加了 `panum/array_bootstrap.candle`。
   - 预加载的模块现在带 `prelude: bool` 标记；prelude 模块的顶层声明
     **不做 name mangling**，并且注入每个模块的可见表 → 用户代码无需 `import`
     就能写 `Array<double>.zeros([3])`、`DType.Float`。
   - `reflect` 扩展是匿名的（统一名字 `<extension>`），注入时跳过，否则每个
     文件都会「imported name `<extension>` conflicts」。
2. **Math 原语**：Candle 原本一个数学函数都没有。新增 9 个 runtime builtin
   `mathSqrt/mathExp/mathLog/mathSin/mathCos/mathFloor/mathCeil/mathAbs/mathPow`
   （semantic 表 → CIR 签名 → LLVM declare → `candle_rt_math_*` → 解释器），
   并在 `lib/core/math_ext.candle` 用 `reflect double` 挂成 `x.sqrt()` /
   `x.pow(e)` 等（已进 prelude）。
3. **Array 元数据访问**：`size` / `ndim` / `dtype` / `shape` 新增 4 条 CIR 指令
   （`ArraySize`/`ArrayNdim`/`ArrayDtype`/`ArrayShape`）和 4 个 runtime 函数。
   之前它们是 `FieldGet`（对象字段槽），值永远是 0 —— 原生后端打印 `size` 得 0
   就是这个原因。
4. **`_parallel_map` 真正调用闭包**：之前 `ArrayParallelMap` 的 `function` 是
   `format!("lambda_{}", value_id)` 这种占位字符串，codegen 还直接生成
   `%v3 = %v0` 这种非法 LLVM 指令。现在指令携带闭包 `ValueId`，
   codegen 调 `candle_array_parallel_map_closure`，runtime 通过闭包对象调用。
5. **解释器补 `Value::Array`**：新增 `parts/part_018_array.rs`，实现
   `_allocate`/`_from_buffer`/`_get_flat`/`_set_flat`/`_raw_*`/`_parallel_map`/
   `_parallel_reduce`/`_view` 等原语 + 普通类方法（用类体解释执行），
   以及 `size`/`ndim`/`shape`/`dtype` 成员访问。
   `Value::Array` 的缓冲区用 `Rc<RefCell<Vec<f64>>>` 共享 —— runtime 是原地
   改共享 payload，解释器若按值传递 `_set_flat` 就写不回调用方。

### 13.2 顺带修的语言缺陷

- **嵌套 `List<List<double>>` 失效**：语义层用 `trim_start_matches("List__")`
  会把**所有**重复前缀都去掉，`List__List__double` → `double`。改成
  `strip_prefix`。同类 `Map__` 也一起修了（4 个文件）。
- **`Type<T>._static()`**：`Array<double>._allocate(...)` 的 Parser 报
  `P0051`；现在 `try_finish_type_apply` 也接受 `.`，且 `candle-generics`
  的「未知泛型」分支通过 `synthetic_prelude_class` 处理。
- **`this.var(ddof: ddof)` 命名实参绑定**：`candle-bind` 只看得到方法与类的
  限定签名。现在：① 类体内先用**本类**同名方法签名（`this.xxx`）；
  ② `Class.method(...)` 用 `Class::method`；③ 裸方法名按「调用形状可行」
  过滤（命名参数必须存在、位置参数数量够）；④ 泛型类与其特化副本签名相同
  时不视为歧义。
- **lambda 返回类型推断**：`expr_type` 增加 `?:` / 一元 `-` `!` `~` / `??` /
  括号 / 类型断言 / 方法调用（取接收者类型），所以
  `lambda (double x) => x.sqrt()` 能过。
- **文件打开失败的原生后端崩溃**：`FileOpen` 用 `check_pending_exception_now`
  （只处理「有 try」的情况），无 try 时异常被丢弃 → 随后写 null 句柄 segfault。
  改用 `propagate_pending_exception_now`，并给 15 个 `candle_rt_file_*` 入口
  加了 null 句柄守卫。
- **解释器 `exit()` 丢输出**：`exit()` 直接 `process::exit` 把解释器缓冲的
  `print` 输出丢掉；现在先 flush。

### 13.3 panum 各文件现状

| 文件 | 状态 |
|---|---|
| `array.candle` / `array_bootstrap.candle` / `fft.candle` / `linalg.candle` | 仅 `S0003`（库文件无 `main`） |
| `stats.candle` / `random.candle` | 仅剩 `array_bootstrap.candle` 自身的错误（见下） |
| `stats_bootstrap.candle` / `random_bootstrap.candle` / `fft_bootstrap.candle` / `linalg_bootstrap.candle` | 仍有 S0043/S0057/S0058（泛型 `Array<T>` 内 `T` 上的方法调用，见下） |

`array_bootstrap.candle` 还剩两类错（**都源自「泛型类里的 T 是未知类型」**）：

- `arr._set_flat(i, 0.0)` —— `T` 不是已知类型，无法判断 `0.0` 能否赋给 `T`
  （S0043）。真实原因是 Candle 的类型系统里泛型**类型参数**不能作为成员调用
  的接收者（`x.sqrt()` 当 `x: T` 时报 S0057）。
- `this._parallel_map(lambda (T x) => x.pow(exponent))` —— 同上。

**结论**：`Array<double>` 已完全可用（见 `examples/panum_demo.candle`）；
`Array<T>` 的**泛型**形态受限于「泛型类型参数上不能调方法」这个语言限制，
需要后续在语义层加「类型参数约束 / 按具体类型实参解析方法」才能修。

### 13.4 新增示例

`examples/panum_demo.candle`：zeros/ones/arange/eye、sum/mean/max/min/argmax、
mul/dot、`_parallel_map`、sqrt/pow、reshape/transpose、copy/get/set —— 29 行输出，
解释器与原生后端**逐字节一致**。
