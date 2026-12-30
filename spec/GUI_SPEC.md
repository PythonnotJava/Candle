# Grandeur — Candle GUI 设计规范

当前可运行的 [Grandeur Gallery](../examples/grandeur/gallery/README.md) 包含全部控件和 Markdown 预览。查看各页实现及原生窗口回归步骤，请从该示例进入。

## 0. 定位

**Grandeur** 是 Candle 的自研 GUI 库：**自绘 UI + 原生系统服务**。

* 统一的视觉语言，不为每个平台各写一套控件
* Windows 普通 2D 窗口按需启用 GPU。wgpu 在 Windows 使用 D3D12，在 macOS 使用 Metal，在 Linux 使用 Vulkan。
* 声明式 API（用 Candle 现有语法写树，不新增语法）
* Windows 原生服务：WebView2（`WebView` 控件）、窗口级毛玻璃（Mica / Acrylic）、IME

### Windows 窗口的内存和渲染选择

普通 Candle 窗口首次绘制时只创建字体、覆盖率图集和可复用的 BGRA 像素缓冲区。Windows 通过 GDI 一次提交像素。两种路径共用控件树、布局、字形排版、线性空间混色和裁剪。空闲窗口等事件唤醒。CPU 绘制的动画使用定时器限速，实际帧率取决于绘制耗时和系统定时精度。

- 显式选择显卡、设置 `GRANDEUR_BACKEND`、`GRANDEUR_GPU` 或 `GRANDEUR_VALIDATION`、以及在启动前要求透明窗口时，直接初始化 wgpu。其他操作系统继续使用 wgpu。
- 需要图片纹理、3D 场景或仿射变换时，整个应用切换到共享 GPU 设备。超过 2,097,152 个物理像素或单帧矩形覆盖面积累计超过 4,000,000 个物理像素也会触发切换。阈值用于限制 CPU 内存和重复绘制成本。
- 切换时保留所有窗口、纹理编号和引用计数，直接使用当前帧的绘制命令，不重复调用 Candle 回调。图片和 3D 管线各自在首次使用时创建。为避免反复初始化，切换后会保持 GPU 模式直到退出。
- `grandeur_active_gpu()` 在轻量模式下返回 `CPU (Windows 2D)`，切换后返回实际设备名。首次切换包含驱动和管线初始化时间，可能短暂停顿。持续动画、游戏或一开始就要展示大量图片的程序可在启动前设置 `GRANDEUR_BACKEND=dx12`。

详见 [Hello 内存测试和复现方法](../benchmarks/native/windows-memory.md)。

分层：

| 层 | 语言 | 内容 |
|---|---|---|
| 事件循环与绘制 | Rust（`pkgs/grandeur/src/engine/`） | winit、Windows 2D、wgpu、SDF 绘制、字形排版 |
| FFI 边界 | Rust（`pkgs/grandeur/src/api/ffi.rs`） | `extern "C"` 的 `grandeur_*` 原语 |
| 原生服务 | Rust（`pkgs/grandeur/src/platform/`） | WebView2 之类无法自绘的系统控件 |
| 控件层 | Candle（`pkgs/grandeur/lib/{abstraction,framework,widget,streamingwidget}/*.candle`） | `class Button inherit Widget` 面向对象控件树、flex 布局、深浅主题、滚动 |

Rust 侧只暴露边界固定的 `extern "C"` 函数，Candle 侧通过 `ellipsis` 声明调用。

`pkgs/grandeur` 的目录约定：

```text
pkgs/grandeur/
├── src/engine/    # 引擎内核：GPU 设备栈、SDF 图元、字形、事件循环
├── src/api/       # extern "C" 边界（ffi.rs）——Candle 能调的原语只有这些
├── src/platform/  # 原生系统服务（webview.rs）
├── src/brand/     # logo / 图标
├── src/support/   # 只为脱离 runtime 编译而存在的桩
├── lib/        # Candle 侧：控件、布局、主题
│   ├── widget.candle        # Widget 基类（虚方法 measure/layout/paint/paintChildren）
│   ├── button*.candle       # 按钮族（Button 基类 + 4 个变体）
│   ├── column/row/flex      # 布局
│   ├── scroll.candle        # 裁剪 + 滚轮 + 滚动条
│   ├── theme.candle         # Palette + Theme（深色/浅色）
│   ├── app.candle           # App.tick + 点击 id 分发
│   └── streamingwidget/     # 流式渲染机制（一套，不是单个控件）
├── assets/        # logo 源图与 .ico/.rc
└── build.rs       # 把图标嵌进 exe
```

## 1. 视觉原则（用户定下的 10 条）

1. 简洁、扁平化，但保留适当层次
2. 统一圆角和间距规范
3. 少量阴影，不滥用渐变
4. 动画自然，不追求花哨
5. 深色和浅色主题同时设计
6. 圆角、柔和阴影、毛玻璃效果
7. 流畅的悬停、点击、过渡动画
8. 统一的图标、字体和颜色体系
9. 类似 VS Code、Zed、Linear 的现代界面风格
10. Windows、macOS、Linux 保持基本一致的视觉体验

## 2. 设计 token

**间距**（4 的倍数）：`Space = 0/4/8/12/16/20/24/32`
**圆角**：`Radius = 4/8/12/16/999`（999 = 胶囊）
**高度/层次**：`Elevation = 0..3`（每级对应一组预定义的阴影）
**字号**：`11/12/13/14/16/20/24/32`，正文 13，行高 1.45
**动效**：fast 120ms / base 180ms / slow 260ms，缓动 `ease-out cubic`

### 颜色（语义 token，不写死十六进制）

| token | 深色 | 浅色 |
|---|---|---|
| `surface` | `#16171A` | `#FCFCFC` |
| `surfaceRaised` | `#1F2126` | `#FFFFFF` |
| `surfaceMuted` | `#2A2D34` | `#F2F3F5` |
| `border` | `#2E3138` | `#E0E2E6` |
| `text` | `#E6E8EC` | `#1A1C20` |
| `textMuted` | `#8B9099` | `#6B7280` |
| `accent` | `#5B8DEF` | `#3B6FD4` |
| `danger` | `#E5534B` | `#D03A32` |

主题是**注入参数**，控件只认 token，不认颜色值。

## 3. 交互状态（所有控件必须支持）

`default` · `hover` · `pressed` · `focused` · `disabled` · `selected`

动画是这 6 个状态之间的插值，不是额外机制。焦点环必须可见（a11y）。

## 4. 布局

Flex 子集，不用约束求解器：

`Row` / `Column`（`gap`、`padding`、主/交叉轴对齐、`grow`）+ 可选 `Wrap`。
测量是单遍：`measure(constraints) -> size`，然后 `layout(rect)`。

## 5. 线程与 GC 契约

* **UI 线程独占**：只有 UI 线程能改 widget 树 / 提交绘制
* 耗时工作走 `parallel` / `async`，结果**投回** UI 线程
* 绘制阶段（`paint`）**不分配**，避免每帧 churn
* 帧末可安全到达 GC safepoint

## 6. 性能预算

| 指标 | 预算 |
|---|---|
| layout + paint | ≤ 6 ms（16.6 ms 帧预算内） |
| 首帧 | ≤ 300 ms |
| 动画 | 不掉帧（60 Hz） |

## 7. 里程碑

| M | 内容 | 状态 |
|---|---|---|
| M0 | 窗口 + 事件循环 + swap chain + 清屏 | ✅ `pkgs/grandeur` 的 `paint.rs` |
| M1 | SDF 2D 图元（圆角矩形 / 描边 / 柔边阴影） | ✅ `pkgs/grandeur/src/engine/sdf.rs` |
| M2 | 文字：shaping + 字形图集 + `Text` | ✅ `src/engine/text.rs`（含 shape 缓存，见 §15） |
| M3 | 布局（Row/Column/gap/padding）+ 命中测试 + hover/press | ✅ `lib/abstraction/flex.candle` / `widget.candle` |
| M4 | 声明式树 + 重建 + keyed diff | ✅ 每帧重建 + **键控复用**：`keep<T>`（§34）、`keepList<T>`（§35）、`keepKeyed<T>` 列级 keyed diff（§36）；表按帧淘汰（§35.5） |
| M5 | 动画 + 主题 token + 深浅切换 | ✅ `animation.candle` / `theme.candle`（见 §13） |
| M6 | 组件（Button / TextField / Scroll / 虚拟列表） | ✅ 44 个 `.candle`（`lib/` 39 + `streamingwidget/` 5）+ 流式虚拟化（§10） |
| M7 | WebView2 控件 | ✅ `lib/widget/webview.candle` + `src/platform/webview.rs` |
| M8 | 毛玻璃、a11y、多后端 | ✅ 后端可选（Windows 默认 DX12，§33）；✅ a11y（语义树 + UIA，§32）；✅ Mica/Acrylic/深色标题栏/圆角（`platform/mica.rs`，**Win11 才生效**，本机 Win10 已验证 `backdrop_supported()==false`） |
| M9 | 媒体 + 系统级服务 | ✅ 位图（PNG / JPEG / WebP / SVG）`engine/image.rs` + `lib/widget/image.candle`；✅ 系统托盘 `platform/tray.rs` + `lib/framework/tray.candle` |
| M10 | 动图 / 视频 / 音频 | ✅ 动图（GIF / 动画 WebP）`engine/anim.rs` + `lib/widget/animated.candle`；✅ 视频帧 + 音频波形 `engine/media.rs`（系统视频解码与 Candle Media）+ `lib/widget/video.candle` / `lib/widget/audiowave.candle`；✅ 关窗隐藏到托盘 |

## 8. 当前实现（M1 完成）

`pkgs/grandeur` 是 `lib`：

* `src/engine/gfx.rs` — wgpu 设备栈（instance → surface → adapter → device → swap chain）
* `src/engine/sdf.rs` — 实例化的圆角矩形管线（单 pipeline、单 draw call）
* `src/engine/paint.rs` — winit 事件循环与 demo 绘制
* `src/engine/text.rs` — 字体发现、shaping、字形图集
* `src/engine/image.rs` — 位图：PNG / JPEG / WebP / SVG 解码 → GPU 纹理 → 带圆角的贴图四边形
* `src/platform/tray.rs` — 系统托盘（`Shell_NotifyIcon` 图标 + 右键菜单 + 事件队列）

一次 `Instance` 就是一个圆角矩形，通过 `shape.w` 区分三种模式：
`0` = 填充，`1` = 描边环，`2` = 填充 + 内描边。
`shape.z` 是边缘柔化，用来画投影。
着色器用解析 SDF + `fwidth` 做抗锯齿，没有 MSAA。

## 9. Candle 侧 API（已实现，面向对象）

控件是**类**，继承 `Widget`，自己实现 `measure` / `layout` / `paint`：

```candle
class Button inherit Widget {
    String label;
    @override void measure(double available) { ... }
    @override void paint(Interaction interaction) { ... }
}

class SecondaryButton inherit Button {
    SecondaryButton(String label) : super(label) { this.primary = false; }
}
```

```candle
Widget build() {
    Button save = Button("保存");
    save.withId(1);
    Card panel = Card();
    panel.add(Column().add(Text("Grandeur")).add(save));
    return panel;
}

void frame() { App.tick(build()); }
int main() { grandeur_run(frame); return 0; }
```

约定（Candle 语言能力的边界，写控件时必须遵守）：

* `super(...)` 只能写在**构造器头部** `: super(args)`；体内没有 `super`。
* 链式方法返回基类类型会「降级」子类，所以 `withId()` / `role()` 这类
  设置器返回 `void`，一句一行写。
* 函数值（`void Function()`）放不进类字段、也不能为 null；所以点击事件走
  **id 分发**：`App.takeClick()` 返回被点控件的 id，程序按 id 做 `if`。

## 10. 流式渲染机制（Agent 客户端的地基）

Agent 客户端要显示的是**持续到达**的文本（token 一个一个来）。每来一个
token 就整篇重排是 O(n) 每帧，几万字的会话直接掉帧。所以这不是「一个控件」，
而是**一套可复用的增量机制**，任何控件（`StreamView`、日志面板、终端）都能装配它：

| 层 | 职责 | 关键约束 |
|---|---|---|
| 数据 | 分块缓冲 `ChunkBuffer` | `push(chunk)` 只追加，游标稳定；不复制已收下的块 |
| 解析 | 增量解析器协议 `IncrementalParser` | 只在**新增尾部**找块边界，已闭合的块永不重解析 |
| 布局 | 高度缓存 `HeightCache` | 块 id → 高度；只重测 "open" 块；总高增量累加，不求和 |
| 绘制 | 可见窗口虚拟化 | 前缀和 + 二分找第一个可见块，只画与裁剪矩形相交的块 |
| 失效 | dirty 通知 | 新增块 / 尾部变化 / 滚动 → 只标脏，不重建整棵树 |

**不变量**（实现必须满足，也写在测试里）：

1. 已闭合的块，其文本、高度、布局结果在后续帧里**不被重算**。
2. 一帧的代价只与「新增的 token 数 + 可见块数」有关，与总字数无关。
3. `feed(chunk)` 可以 0 个、1 个、或任意多个块；跨块的 token 在**尾部**累积，
   直到出现边界才闭合。
4. 滚动只改 `offset`，不触发测量。

**装配**：`StreamView inherit Scroll` —— 用 `Scroll` 的裁剪和滚动，加上
上面的解析/高度缓存/虚拟化。默认解析器按空行（`\n\n`）切段，也支持
自定义解析器（例如按 Markdown 的 fenced code 边界）。

## 11. 为 OOP 控件修掉的编译器缺陷

做面向对象的控件树时暴露出四个语言层 bug，都已修复（都在 `crates/` 里）：

| 现象 | 位置 | 修法 |
|---|---|---|
| 子类不能给继承字段赋值（`S0056`） | `candle-semantic/.../part_008_check_assignment.rs` | 字段查找改走 `lookup_field_in_hierarchy`，与字段**读取**一致 |
| 父类构造函数的**函数体**不执行 | `candle-cir/.../part_006_initialize_class_fields.rs` | 初始化父类字段后，再 `Call` 父类的 `__constructor_body` |
| `super.method()` 无限递归 | `candle-cir/.../part_004_lower_discarded.rs` | 丢弃语句里的 `super.x()` 要直接调父类 hidden 符号，不能走虚派发 |
| 跨模块调静态方法失败（`undefined variable`） | `candle-modules/.../lib.rs`（`Expression::Call` 的 Member 分支） | 类名也要按 `visible` 表改名（`Theme.useLight()` 里的 `Theme`） |

第四条尤其关键：`Theme.useDark()` / `Theme.useLight()` 是主题切换的入口，
跨模块调不到等于主题不能切。

## 12. 渲染层的坑（做滚动时踩到的）

裁剪不是"加个 set_scissor_rect"就完了，三处必须一起改对：

| 现象 | 原因 | 修法 |
|---|---|---|
| 一个窗口只显示**第一个**按钮，后面的字全没有 | `TextRenderer::draw` 每次都从 glyph buffer 的 **offset 0** 写，多批次互相覆盖 | 加 `glyph_cursor`，每批写到自己的区间并 `draw(start..end)`；`begin_frame()` 每帧归零 |
| Scroll 里的内容被画两遍 | `Scroll.paint` 自己递归子节点，而 `Widget.paintTree` 也递归 | 递归统一由 `paintTree` 做，子类只覆盖 `paint`/`paintChildren` 钩子 |
| clip 批次里残留上一批的 quads | `std::mem::replace(current, DrawBatch { clip: current.clip, .. })` 没有把累加器取空 | `flush` 改成 `std::mem::take` 取走 `instances`/`quads` |

一条经验：**"先画自己再画子节点"必须只有一个入口**。让子类和基类都能递归，
就会重复绘制；把它做成 `paint`（画自己）＋`paintChildren`（画子节点）两个钩子，
每个控件的职责就唯一了。

## 13. 动画（时钟 + 插值器 + 隐式补间 + 显式控件）

**三条约定**（全部在 `pkgs/grandeur/lib/abstraction/animation.candle`）：

1. **一帧一个时间戳**。引擎每帧给一次 `grandeur_now()`（毫秒，单调），
   `App.tick` 在最前面调 `Anim.beginFrame(...)`。同一帧里所有动画读同一个
   `now`，两个同时起步的动画不会错开。
2. **补间状态按控件 id 存**。控件树每帧重建，实例字段会丢 —— 补间状态放在
   静态表里，键是 `id * 16 + channel`（和 hover / pressed 一样）。
3. **补间是「目标值」驱动的**。调用方只说「我要变成 1」；`Anim.drive()`
   从**当前采样值**起步插过去，所以连续改目标不会跳变。

**缓动**：`Ease.Linear / EaseOut / EaseInOut`（默认 ease-out cubic），
时长用 `Motion.Fast 120 / Base 180 / Slow 260`。

**隐式补间**（`Button`）：`hover` / `pressed` 不再硬切。`backgroundNow()`
把三种状态色按 `hover` / `press` 的插值程度混出来，所以子类**只覆盖
`backgroundFor` 就同时拿到静态配色和平滑过渡**，不用各自再写动画。

**显式动画控件**：

| 控件 | 说明 |
|---|---|
| `AnimatedContainer` | `targetWidth/targetHeight/targetColor` 变化时补间 |
| `Fade` | 整棵子树淡入淡出（压一层 `Paint.alpha`） |
| `Spinner` | 时间驱动的无限循环（不是补间 —— 没有终点；自己请求下一帧） |

**驱动**：有补间在跑时 `App.tick` 自动 `App.animate()`（= 请求下一帧），
跑完就停在最后一帧。动画不会让 CPU 一直忙。

**颜色的定点算法**：Candle 没有 `double -> int` 的隐式转换（S0043），也没有
`toInt()`，所以 `ColorMix` 全程走整数：`t` 量化成 0..256 的权重，
`(a*256 + (b-a)*w + 128) / 256`。

**一个必须记住的坑**：`Fade` 第一次被看到时应该**直接是目标值**（一个本来就
该显示的东西不该开场淡入）。`Anim.drive(id, ch, goal, start)` 的 `start`
就是为此而存在。

## 14. 又一个必须记的编译器缺陷：虚调用破坏基本块

做动画时踩到的，属于「`!visible || !contains()` 一行就死」那类：

| 现象 | 根因 | 修法 |
|---|---|---|
| 有子类的类里写 `a || b`：`clang` 直接段错误（`frontend command failed due to signal`），或者结果反过来 | `VirtualCall` 的 codegen 会**内联生成新基本块**（`virtual_case_*` / `virtual_join_*`），但后续 `phi` 的前驱标签仍然写 `%bb1` —— 真实前驱已是 `virtual_join`，LLVM verifier 判非法 IR | 虚调用改成**无分支**：单候选直接调用；多候选用 `icmp` + `select` 链选函数指针，再走一次间接 `call` |

这条很阴：它只在「虚调用 + 分支/短路」同时在同一个函数里出现时才炸，而
控件层的命中测试恰恰是 `if (!visible || !contains(...)) return null;`。

这条 bug 的具体表现值得记一下：`hitInteractive` 里写的是
`if (!this.visible || !this.contains(px, py)) return null;`，它**永远**返回
null（条件被算成 true），于是所有按钮都点不动 —— 而单独测 `contains()` 和
`interactive()` 又都正常。所以「按钮点不动」的最后排查方向是「短路求值」，
而不是命中测试本身。

## 15. 动画为什么不丝滑（帧率 12 → 75）

用户第一反应是「动画好卡，一点不丝滑」。量出来的数字把问题定在三处，跟直觉都不一样：

| 现象 | 量到的数字 | 根因 | 修法 |
|---|---|---|---|
| 帧间隔 40~60 ms，但一帧只算 7 ms | `gap=45ms callback=5.5ms build=5.5ms paint=1.0ms` | Windows 默认定时器精度 **15.6 ms**，`ControlFlow::WaitUntil(now+16ms)` 被量化成 31/47/62 ms | 进事件循环时 `timeBeginPeriod(1)`（`winmm`）；并且**改用 vsync 做节流**：`paint` 返回"这一帧真的呈现了"，呈现了就立刻要下一帧，由 `PresentMode::Fifo` 卡住；被遮挡（没呈现）才退避到定时器 |
| 帧率越跑越低 | `callback` 从 4 ms 涨到 36 ms，`live_objs` 从 18 涨到 2026 | **GC 从不触发**。runtime 的触发阈值是 10 万个对象；GUI 稳态只有几百个活控件，永远够不着 → 堆只涨不收 | 加 `grandeur_gc_tick()`：帧末（Candle 回调已经返回、上一帧的树确实没人引用）检查水位线，超了才收；水位线自适应（收完按 2×活对象重设） |
| 每帧 ~5 ms 的 CPU | `build=5.5ms` 里绝大部分是字形 shaping | `shape()` 没有缓存，只缓存了 rasterize 的结果（atlas）；同一批 20 个字符串每帧重跑 swash | `TextSystem.shape_cache`：key = `(text, size, weight)`，上限 2048（流式的尾巴每帧都是新字符串，必须封顶） |

**怎么知道它在动**：`GRANDEUR_FPS=1` 每秒打一行 `grandeur: fps 74.6`；`GRANDEUR_TRACE_FRAME=1` 打每帧的 `gap / callback / build / paint / live / allocs / gc / freed`。两个都是环境变量，默认无输出（**trace 本身的开销比一帧还大**，别在正式运行里开）。

**两个容易误判的点**：

* `grandeur_now()` 是**每帧冻结一次**的动画时钟（同一帧里所有补间看到的时刻必须相同），所以它 **不能**用来给帧内的代码计时 —— 两次读取同一个值。为此另加 `grandeur_clock_ms()`（真单调毫秒）。
* 帧率稳定在 ~75 而不是 60：Fifo present 的节流跟着显示器，这台机器上呈现节奏就是 ~13 ms 一帧。只要 `gap` 稳定、没有长尾，就是对的。

**框架级结论**：帧驱动循环必须自己管 GC。语言 runtime 的默认阈值是按"长期运行的程序"定的，而一个每帧分配整棵控件树的 UI 是"高频小对象"负载 —— 两者对不上时，症状是"越来越卡"，而不是"内存不够"。

## 16. 帧率从 30 回到 75：瓶颈在 runtime 库的构建档位

Gallery 这个控件展示页只有 30fps，但一帧的计算量看着不大。逐层量下来（`grandeur_clock_ms()` 打点）：

| 层 | 耗时 |
|---|---|
| `build()` 建树 | 11 ms |
| `measure` | 3.3 ms |
| `layout` | 5.5 ms |
| `paintTree` | 10 ms |

而 Candle 里**一次方法调用 1µs、一次字段读 0.16µs**——这是原生代码该有的量级差三个数量级。看生成的 IR：每次字段读是
`call i64 @candle_rt_object_get_i64(ptr, i64)`（内部 `Mutex::lock` + `HashSet::contains`），每次方法调用还要
`candle_rt_gc_add_root` / `candle_rt_gc_remove_root`（又是两把锁 + 两次线性扫描）。这些函数来自 **`candle_runtime`，而它是 debug 档编译的**。

所以修法不是优化 Candle 侧代码，而是：

* **`candle-runtime` 与 `grandeur` 一律按 `--release` 构建**（它们是预编译基础设施，性能不该随程序的 debug 档位一起变差）。
  实测同一份程序：debug runtime **30fps** → release runtime **75fps**，生成的 Candle 代码完全一样。
* 顺带把热路径的逻辑搬回 Rust（O(1) 的 HashMap 查表，而不是 Candle 侧 `List` 线性扫描）：`Anim` 的补间表
  （`grandeur_anim_*`）、颜色混合（`grandeur_color_mix` / `alpha` / `pack`）。`ColorMix.mix` 从 100µs 降到 0.12µs。

**教训**：`candlec build` 的 debug 档只该影响"被调试的那份代码"。运行库慢 2.5 倍这件事，
从程序作者的视角完全看不出来——他只会觉得「这语言怎么这么慢」。

## 17. 输入框的插入点（点哪插哪）

`TextField` / `TextArea` 的**插入点**不是「永远在末尾」，而是**点哪儿就插哪儿**。

| 层 | 做法 |
|---|---|
| 状态 | 插入点跨帧存在 `Interaction.carets`（`id -> 字符下标`），和 hover / 焦点同一个理由：控件树每帧重建，实例字段活不过一帧 |
| 命中 | `onClick()` 把 `App.interaction.clickX/clickY` 换算成字符下标（`caretFromX` / `caretFromPoint`） |
| 边界 | 用「离哪个**字符边界**近」判，不是「落在哪个字符里」—— 点在字的后半就落到它后面 |
| 编辑 | `onText` 在插入点处**切两半再拼**，插完把点挪到新字后面；`Backspace` 删前面、`Delete` 删后面 |
| 键盘 | `ArrowLeft/Right/Up/Down`、`Home/End` 挪点（`TextArea` 的上下按列对齐） |
| 绘制 | 插入点是 1.5px 竖条，闪烁用 `grandeur_clock_ms()`（`Anim.now` 每帧冻结一次，不会动） |

**踩到的坑（这一条最值钱）**：`grandeur_measure` 原来在 `LIVE_TEXT` 为空时退回
`字符数 * size * 0.55` 的**估算**（每个字一样宽）。`TextSystem` 的地址从来没被发布过
—— `set_live_text()` 定义了却没人调。于是「按宽度反推插入点」全错：

* `measureText("G") == measureText("i") == measureText("W") == 7.15`
* 真值是 8.9 / 3.1 / 12.1
* 结果是**点文本最末尾，光标落在倒数第二个字符上**（估算值比真实值小，始终差临门一脚）

修法：`paint.rs` 里每帧开头（以及启动时）`set_live_text(&mut backend.text)`，把
`TextSystem` 的地址交给 FFI。顺手在 `grandeur_measure` 里补上写缓存 —— 定位插入点
会对同一个前缀反复问宽度，不缓存就是每帧重新 shaping 一遍。

**教训**：一个「有兜底路径」的函数出错时不会报错，它只是**悄悄变差**。这里的兜底
（粗略估算）让「测量宽度」看起来一直是好的，只是所有宽度都一样 —— 只有像「点末尾
落到倒数第二」这种几何断言才抓得到。

## 18. 选区与剪贴板（点、拖、Shift 扩选、复制粘贴）

「插入点」之后是「选区」—— 一套桌面输入框该有的编辑行为：

| 行为 | 怎么做的 |
|---|---|
| 点一下 | `onClick` 把点击坐标换成簇边界下标 → `placeCaret` |
| 按住拖 | `App.feed` 判出「按下后指针动了」→ `widget.onDrag()`；锚点取**按下那一刻**的坐标反查，终点跟 `pointerX/Y` |
| Shift + 方向键 / Home / End | `extendSelection(锚点, 新终点)`；锚点由 `selectionAnchor()` 给出（见下） |
| Ctrl+A / C / X / V | 全选 / 复制 / 剪切 / 粘贴，剪贴板走 `grandeur_clipboard_*`（Win32 `CF_UNICODETEXT`） |
| 双击 | 单行框全选、多行框选**那一行** |
| Backspace / Delete / 打字 | 有选区时先替换掉选区再处理 |

状态还是那三条老规矩：**跨帧**（`Interaction.selections`，键是控件 id）、
**每帧重建**（控件实例字段活不过一帧）、**几何用 shaping 的簇边界**
（`grandeur_caret_index` / `caret_x`，不是「前缀量宽」）。

### 这一轮修掉的三个真 bug

三个都不是「逻辑写错」，而是**事件时序**上的错位 —— 单测里模拟得好好的，
一进真窗口就全废：

| 现象 | 根因 | 修法 |
|---|---|---|
| 第一次拖动选不出字（拖完选区是空的） | 拖动后再松手**不算点击**（`dragged` 为真时不发 `onClick`，否则刚选上的区会被 `onClick` 清掉），而焦点只在 `onClick` 里给 → 从来没拿到焦点，选区就不画（`focus=0`，选区不画） | **按下就给焦点**（`App.feed` 里 `pressedId` 那一支），和桌面 UI 一致 |
| 拖到输入框外就不再扩选 | 拖动目标的判定用当前 hover 的控件（`hit`）；指针一离开控件 `hit` 就是 null | 用 `pressedId` 找 `root.findById`，拖出边界也继续跟 |
| Shift+Right 不扩选，反而把选区缩成 1 个字 | `extendSelection(at, next)` 的锚点是「当前插入点」，而插入点已经跟着上一键挪了 —— 每次都在重启一段选区 | 新增 `selectionAnchor()`：插入点在选区末尾锚点取开头，反之取末尾；所有 Shift 分支都用它 |
| 双击没有反应（`dbl=1` 只在 down 那一帧） | `mouse_double_click` 每帧末无脑清空；而 `onClick` 在**松开**那一帧才跑，永远读到 0 | `paint.rs` 里改成「按住期间不清，松开那帧读完再清」 |

**教训（值得单独记）**：「双击」这种判据是「按下时判出来、松开时被消费」的，
两个时刻**不在同一帧**（真人手速下几乎永远不在）。所以「每帧末清空所有
一次性标志」这条通用做法，对它们是错的 —— 这类标志的生命周期必须跟
**消费它的那个回调**对齐，而不是跟帧对齐。

实测（真实窗口 + `SendInput` 的键鼠事件，`App.interaction` 打点）：

| 操作 | 结果 |
|---|---|
| 拖 40→128 px | `sel=6-11`（锚点 = 按下处的簇边界，终点跟着指针） |
| Shift+Left ×4 | `10-11` → `9-11` → `8-11` → `7-11`（锚点稳在 11） |
| Shift+Right ×2 | `8-11` → `9-11` |
| Shift+Home / Shift+End | `0-11` / `11-11` |
| Ctrl+A → Ctrl+C → End → Ctrl+V | `hello world` → `hello worldhello world`（插入点在末尾） |
| Ctrl+A → Ctrl+X → Ctrl+V | 剪切后 `len=0`，粘回来 `len=11` |
| Shift+Home → 打一个字 | `len=11` → `len=1`（选区被那个字替换） |
| 双击（单行） | `sel=0-11`（全选） |
| 双击（多行第 2 行） | `sel=18-28`（那一行） |

**踩坑：`keybd_event` / `SendInput` 的修饰键会「自己松开」。** 用
`keybd_event(SHIFT, scan=0, ...)` 发 Shift+Left 时，Windows 会把 Shift 当作
「按住没解释」的状态，紧接着的 Left 拿到的 mods=0（`GRANDEUR_TRACE_KEYS=1`
能看到 `Shift pressed=false mods=2` 之后 `ArrowLeft ... mods=0`）。要模拟
组合键必须**填扫描码**（`keybd_event(vk, scan, flags, 0)`）。这条不是
Grandeur 的 bug，但会让人误判成「Shift 扩选坏了」。

**复现口径**（差一点把这两条当成「本来就是好的」）：`focus=0` 时 `sel=6-11` 已经是对的
（选区逻辑本身没问题），**只是不画**。所以判据要同时看 `focus` 和 `sel` 两个值 ——
「选区没有出现」和「选区没算出来」是两回事。

## 19. 媒体与系统托盘（M9）

### 19.1 图片

* **格式**：PNG（`png`）、JPEG（`zune-jpeg`）、WebP（`image-webp`，有损/无损都支持）、
  SVG（`resvg` + `usvg` + `tiny-skia`）。格式按**魔数**判断（`decode` 一个入口），
  不看扩展名 —— 文件后缀写错也能画。
* **管线**：`engine/image.rs` 自己一条 pipeline（文本那条的纹理是 `R8Unorm`，
  只存字形覆盖度，没法采样 RGB）。每张图一个 `bind group`，同图的相邻四边形
  合成一次 draw。
* **sRGB**：纹理格式跟着 swap chain 走（目标 sRGB → `Rgba8UnormSrgb`）。弄反了
  图片会发白 —— 这是「只解码不编码」的典型症状。
* **圆角**：走和 SDF 矩形同一套 `sd_round_box` 距离场，所以头像可以真圆
  （`radius = Radius.Pill`）、卡片封面圆角不露方角，不需要预先裁剪位图。
* **SVG 按目标尺寸光栅化**：矢量图没有「原始像素」，`grandeur_image_load_scaled(path, w, h)`
  按控件尺寸重画 —— 给 32 就画 32×32，给 512 就画 512×512，放大不糊。
  `Image` 控件发现后缀是 `.svg` 时自动走这条。
* **Candle 侧**：`lib/widget/image.candle`（`Image` 控件，含 `ImageFit.Cover/Contain/Fill`）
  与 `Avatar.withImage(path)`（有图用图，加载失败自动退回首字母）。
* **释放**：纹理存在引擎的 `ImageSystem` 里，句柄是 `int`。`release()` 主动释放，
  否则一直占显存。

### 19.2 系统托盘

托盘是**系统级**功能：图标画在 explorer 的通知区域里，不在我们的窗口里，所以
它不能自绘，只能走 `Shell_NotifyIcon`。用 `tray-icon`（Tauri 那个）包住 Win32 细节。

* **线程**：托盘必须在有消息循环的线程上创建 —— 所以所有 `grandeur_tray_*` 都在
  Candle 的帧回调里调（那已经在 UI 线程）。
* **唤醒**：托盘事件不会进我们的消息循环，由 `tray-icon` 的回调通过 winit 的
  `EventLoopProxy` 叫醒（`EventLoop::with_user_event()` + `ApplicationHandler::user_event`）。
* **Candle 侧**：`lib/framework/tray.candle` 的 `Tray` 类（`install` / `item` / `separator` /
  `tooltip` / `visible` / `remove` / `poll`）。事件是字符串：`"menu:<id>"` /
  `"click:left"` / `"double:left"`。
* **图标**：`grandeur_tray_add("", tooltip)` 传空路径就用内置的 Grandeur logo
  （缩到 32×32）。
* **验证**：`TrayIcon::rect()` 走 `Shell_NotifyIconGetRect` —— 拿不到矩形就说明
  explorer 没接受这个图标。`grandeur_tray_add` 会打一行诊断日志。

## 20. 动图、视频、音频、托盘驻留（M10）

### 20.1 动图（GIF / 动画 WebP）

* **引擎**：`engine/anim.rs` 解出**全部帧**（每帧一张纹理 + 每帧延时），
  `grandeur_anim_*` 只读。GIF 走 `gif` crate（自己处理 dispose：`Previous`
  要先把画布快照下来，`Background` 要把这一帧占的矩形清透明；不这样合成
  出来的帧会花）；动画 WebP 走 `image-webp`（它内部已经合成好，直接抄）。
* **控件**：`lib/widget/animated.candle` 的 `AnimatedImage`。帧率由**控件**算 ——
  `Anim.now` 每帧定一次时间戳，帧序号 = 时间落在哪一段延时里，所以不需要
  `Anim` 表里的补间（跟 `Spinner` 一样在 `paint` 里自己 `grandeur_request_redraw()`）。
* `MAX_FRAMES = 400`：超了截断并在日志里说一声（长动图是显存杀手）。

### 20.2 视频帧

* Windows 使用 Media Foundation 读取本地文件，按时间戳定位到关键帧并向前解码，按旋转方向和像素行跨度转换为 RGBA，再双线性缩放至目标尺寸。浏览器使用 HTML Video 和 Canvas。
* `Video.seekTo(ms)` 可用于封面、时间线和拖动预览。控件按路径、时间、尺寸复用帧，最多保留 8 帧和约 800 万逻辑像素。单帧超过预算时只留这一帧。销毁单个控件不会使共享帧失效，`Video.clearCache()` 会主动释放缓存。
* 文件缺失或系统不支持对应编码时显示占位并设置 `error`。预览不启动播放循环或音频输出。

### 20.3 音频波形

* `AudioWave(path)` 通过 SDK 的 Candle Media 解码音轨，复用 `Audio.waveform` 的逐块峰值算法。浏览器使用 Web Audio。默认 64 桶，控件支持 8 至 4096 桶。
* 也可以使用 `wave.setPeaks(result.peaks)` 显示提前计算好的包络。绘制时将高密度数据合并到可见列，以保留窄脉冲并避免超出控件边缘。
* `wave.setSource(path)` 更改音源，`wave.setProgress(fraction)` 绘制进度标记。音源文件被原地替换时调用 `AudioWave.clearCache()` 后重新设置音源。

### 20.4 关窗最小化到托盘

* `Tray.closeToTray(true)` → `grandeur_set_close_to_tray(1)`：点 X 时
  `WindowEvent::CloseRequested` 只 `set_visible(false)`，不销毁窗口。
* `Tray.show(0)` → `grandeur_show_window`：`apply_window_requests` 里
  `set_visible(true)` + `set_minimized(false)` + `focus_window()`。
* `Tray.quit()` → `grandeur_quit()`：真正退出的路径（`windows.clear()` +
  `event_loop.exit()`）。窗口隐藏时 `grandeur_close_window` **不会**退出进程。

### 20.5 踩到的坑（都是实测出来的）

1. **控件树每帧重建 ⇒ 实例字段活不过一帧**。`Image` / `Avatar` /
   `AnimatedImage` / `Video` / `AudioWave` 的加载结果必须放**静态**字段
   （`static List<...> cacheKeys`）。放实例上就是每帧解一次 ——
   轻则卡死（每帧重复解码），重则纹理一路累积到 wgpu Out of Memory。
   加个 `GRANDEUR_TRACE_MEM=1` 的上传计数器能一眼看出是哪一类在涨。
2. **Candle 里 `when` 是 while，`if` 才是条件**。把条件分支写成 `when` 会
   死循环（`frameAt` 的帧查找、`Tray.poll()` 的分发、缓存查表都踩过）。
   循环条件里也一定要**包含退出条件**（写成 `when (i < n && cursor + next <= t)`）。
3. **隐藏窗口收不到 `RedrawRequested`** —— 于是 `frame()` 不跑、`Tray.poll()`
   读不到事件、`grandeur_show_window` 也没人处理。`tick()` 里对
   `!is_visible()` 的窗口**直接调 `frame_window`**，不等系统重绘通知。
4. **托盘左键要发 `WM_LBUTTONDOWN`**（不是 UP）：`TrayIconEvent` 的
   `button_state: Down` 才有动作，Up 被我们忽略了。
5. `Theme.current.onSurface` 不存在，文字色是 `Theme.current.text`。

## 21. 基础 UI 完成度审计（现状快照）

> 2026-12 盘了一遍 `pkgs/grandeur/lib`（44 个模块）+ `src/api/ffi.rs`（100 个入口）。
> 结论：**骨架齐了，但「每个功能都有」不成立** —— 下面两表是证据，改之前先看这里。
>
> **状态更新（同日后半程已补齐）**：
> ① 焦点环已做（`App.focusStep` / `collectFocusable` / `keyActivate` / `paintFocusRing`，
>    Button/Checkbox/Switch/Select/Tabs/Slider/Radio 都 `focusable = true`）；
> ② `disabled` 已上提为 `Widget` 基类字段（`isDisabled()`），命中测试 `interactive()` 一看它就返回 false，
>    TextField / TextArea 也支持了（另加 `maxLength`）；
> ③ `Modal` / `Toast` / `ContextMenu` 已做（`lib/widget/modal.candle`、`toast.candle`、`contextmenu.candle`）；
> ④ `Wrap` / `Grid` / `ListView` / `Table` 已做（`lib/widget/wrap.candle`、`grid.candle`、`listview.candle`、`table.candle`）。
> 剩下的缺口见 §22。

### 21.1 已齐

| 类别 | 内容 |
|---|---|
| 布局 | `Column` / `Row` + `flex.candle`（gap / padding / grow / align / justify / stretch / minWidth / minHeight / absolute / overlay） |
| 基础 | `Widget`（add / measure / layout / paint / findById / hitInteractive / hitAny）、`Spacer`、`Divider`、`Card`、`Text` |
| 按钮族 | `Button` + `SecondaryButton` / `DangerButton` / `GhostButton` / `IconButton` |
| 表单 | `Checkbox`、`RadioGroup`、`Switch`、`Select`、`Slider`、`Tabs`、`TextField`(20 方法)、`TextArea`(35 方法，含选区/剪贴板/滚动) |
| 反馈 | `ProgressBar`（确定/不确定）、`Spinner`、`Badge`、`Tooltip`、`Menu` |
| 容器/动效 | `Scroll`、`AnimatedContainer`、`Fade`、`StreamView`（流式虚拟化五件套） |
| 媒体 | `Image`、`Avatar`、`AnimatedImage`、`Video`、`AudioWave`、`Model3D`、`WebView` |
| 系统 | `Tray`（含关窗驻留）、`Theme`（深浅 + token）、`Anim`/`Curve`/`Ease`、`App`、`Cursor`、`Paint`、`Interaction` |
| 窗口 | 多窗口 open/close/show/title/id/count/focused_window |

### 21.2 缺口（按严重程度）

**① 焦点系统只做了一半**
* `Interaction.focusedId` 有，但只有 `textfield` / `textarea` 设了 `focusable = true`；
  Button / Checkbox / Switch / Select / Tabs / Slider 都没设 → 点按钮不拿焦点，
  也没有焦点环样式（全仓只有这两个输入控件读 `isFocused`）。
* **没有 Tab 焦点环**：`app.candle` 的注释写着「不需要 Tab 环」，`"Tab"` 只在注释里出现。
* **键盘触发没做**：只有 `textarea` 处理 `Enter`；Space/Enter 触发按钮的逻辑没有。

**② disabled 不是基类能力，且拦不住点击**
* `Widget` 基类**没有** `disabled` 字段（Button / Checkbox / Switch / Select / Tabs /
  Slider / Radio 各自声明了一个）。
* **TextField / TextArea 完全没有 disabled**，也没有 readOnly / maxLength。
* `hitInteractive()` 只检查 `visible` 和 `contains`，**不看 disabled** → 禁用控件照样
  被命中、照样进 `App.takeClick()` 队列（只能靠各控件自己在 `onClick` 里 return 兜底）。

**③ 浮层/弹层缺**历史盘点（2026-12 之前）。现状：这些后来都做了 —— 见 §27 的对照表。**
一整个家族**
* `Dialog` / `Modal` / `Toast` / `Snackbar` / `Popover` 全仓 grep 为 0。
* ~~`Tooltip` 注释自陈「不是覆盖在别的控件上的浮层……浮层能力还没做」~~（已过时：浮层后来做了）——
  但 `overlay` / `absolute` 字段早就在 `Widget` 上、`Menu` / `SelectList` 都在用，
  是 tooltip 没跟上。
* 没有右键菜单入口（Menu 能浮层，但没有「在指针位置弹出」的封装）。

**④ 列表/数据展示类没有**
* 没有 `ListView`（除流式 `StreamView`）、`Table`、`Accordion` / `Collapse`、`Tree`。
* **没有换行布局**：flex 只有 Row/Column 一条主轴，没有 `Wrap` / `Grid`。
* 没有 `Breadcrumb`、`Chip`、`Segmented`、`DatePicker`、`NumberInput`。

**⑤ DPI 缩放没接**
* `grandeur_width` / `grandeur_height` 返回的是 surface 的**物理像素**；
  `ffi.candle` 里 `scale_factor` / `dpi` 0 处 → 125%/150% 缩放下控件偏小、字发虚。

**⑥ 窗口能力只有最小集**
* FFI 没有 `set_size` / `maximize` / `minimize` / `fullscreen` / `always_on_top` /
  `center` / 无边框 / 透明 —— 只有 open / close / show / title。
* 没有系统对话框：`IFileOpenDialog`、`MessageBox` 全仓 0（剪贴板是有的）。

**⑦ spec 自己标了的取舍**（*以下为 §21 当时的历史记录，现状见 §34–§36*）
* ~~M4 keyed diff 未做~~ → 已做（`keep` / `keepList` / `keepKeyed`，§34–§36）。
* ~~M8 毛玻璃（Mica/Acrylic）、a11y 未做~~ → 都已做（a11y：§32；Mica：§25，Win11 才生效）。

### 21.3 建议顺序

1. 焦点 + 键盘（①）—— 改动集中在 `app.candle` 的 feed 与 `Widget` 基类。
2. disabled 上提到基类 + 命中测试拦掉 + TextField/TextArea 补上（②）。
3. Dialog / Modal + Toast + 真浮层 Tooltip + 右键菜单（③）。
4. Wrap / Grid + ListView / Table（④）。
5. DPI + 窗口能力（⑤⑥）—— 偏平台层，可放后面。

## 22. 补齐记录（2026-12 后半程）

### 22.1 焦点 / 键盘 / 禁用

* `Widget` 基类新增 `disabled` / `focusable` / `tabbable` / `tabOrder`；
  `isDisabled()` 一处判断，命中测试（`interactive()`）、Tab 环、键盘激活全看它。
* `App.focusStep` 收集先序遍历的 focusable 控件（`tabOrder` 非零的排前面），
  Tab / Shift+Tab 前后移动并回绕；`App.focusByKeyboard` 决定要不要画环。
* `Widget.keyActivate(interaction)`：把一次「激活」变成「调 onClick + 进 App.clicks」，
  Space 在有焦点控件上触发（Enter 留给输入类控件自己吃）。
* `Widget.paintFocusRing()`：accent 描边 2px，只在键盘焦点时画。
* Checkbox / Switch 之前**没有 onClick** —— 现在自己翻转 `checked` / `on`
  （`selfManaged`，受控时程序每帧盖回来即可）。
* Slider / Tabs / Select / RadioGroup 补了 `onKey`：方向键改值 / 换项 / 展开收起，Home/End 到首尾。
* TextField / TextArea 加了 `maxLength`。

### 22.2 布局控件

* `Wrap`：横向排、放不下折行（按子控件测量宽度，行高 = 该行最高）。
* `Grid`：等宽网格（`columns` 显式指定，`0` = 按 `cellMinWidth` 自动估，逐格累加判断）。
* `ListView`（继承 `Scroll`）：虚拟化纵向列表 —— **只建视口里看得见的行**。
  `count` = 数据长度，`rows` 是本帧的可见行（下标 0 = 第一个可见），
  程序每帧按 `visibleCount()` 填 `setRow(i, widget)`。
* `Table`：表头 + 行，列宽按权重分，斑马纹。

### 22.3 踩到的三个坑

1. **`layout` 会覆盖 `h`**。`Column` 的 `layoutFlex` 用自己算的主轴尺寸调子控件的
   `layout(x, y, w, h)`，所以 `Widget.layout` 里的 `this.h` 会被父容器改写。
   显式设了 `height` 的控件（ListView）必须在 `layout` 里**重新把 `h` 拉回
   `height`** —— 否则虚拟列表的视口高度被算成「内容高度的一小截」，
   滚动条的轨道比视口短，看着像「一根悬空的线」。
2. **`measure` 阶段 `this.h` 还没被填**。`Scroll` 的 measure 是最后才设 height 的，
   ListView 整段覆盖了 measure，就必须在 measure 里自己把 `h` 设出来
   （显式 `height` 优先，否则贴合内容并受 `available` 限制）——
   否则 `paintScrollbar(this.h)` 拿到上一帧的旧值，滚动条又一截。
3. **`visibleCount()` 的循环条件要包含退出条件**（Candle 的 `when` 是 while）。
   写成 `when (y + rowH <= viewH && fit < count)` 这种「两个条件都在循环条件里」
   的形式；只写一个会在 `viewH` 变成旧值时卡死或算错行数。

### 22.4 滚动条滑块的最小高度

`paintScrollbar` 的 `thumbMin` 之前是硬常量 24px：1000 行内容 + 200px 视口时，
按比例的滑块只有 ~1.4px，硬抬到 24px 会让用户以为「快滚到底了」。
现在额外加了一条**视口比例封顶**（最多占视口 1/8）—— 滑块仍然短，
比例感是对的，同时不至于小到抓不住。

### 22.5 实测

* `Wrap`：9 个 chip 折成 4 / 3 / 2 三行。
* `Grid`：7 格排成 3 列（3 / 3 / 1）。
* `ListView`：1000 行只画可见的 8 行；`offset = 14000`（一半）时滚动条滑块
  落在轨道中间，轨道覆盖整个视口（199px / 200px）。
* `Table`：表头 + 4 行斑马纹，三列等宽。

## 23. DPI 缩放 + 窗口能力（§21.2 的 ⑤⑥ 补完了）

### 23.1 DPI 缩放

* **根因**：`surface.size()` 给的是**物理像素**（swap chain 大小），Candle 那一侧
  一切是**逻辑像素**（布局、字号、点击坐标）—— 125% 缩放下 720 逻辑像素对应
  900 物理像素，之前直接把物理值交出去，控件就显得偏小、字发虚。
* **修法**：`frame_window` 里 `(pw / scale, ph / scale)` 交出去；`scale` 从
  `window.scale_factor()` 每帧现读（换屏 / 改系统缩放立刻生效），存在
  `WindowEntry.scale`，再写进 `FrameState.scale`。
* 新增 `grandeur_scale()` → Candle 侧 `grandeur_scale()`（1.0 / 1.25 / 1.5 …）。
  **逻辑像素 × scale = 物理像素**，这是全仓唯一需要 scale 的地方。
* **SVG / 位图按物理像素光栅化**：`Image` 的 `cacheKey` 和
  `grandeur_image_load_scaled` 都乘了 scale —— 150% 缩放下 SVG 画的是
  1.5 倍的像素，不是把 100% 那张放大（糊）。缓存键也带上了 scale，换屏不会
  命中旧的那张。

### 23.2 窗口能力

`grandeur_window_*` 系列（通过 `WindowAction` 请求队列交给事件循环执行 ——
winit 的 `Window` 方法只能在事件循环线程上调）：

| Candle | FFI | 实测 |
|---|---|---|
| `Window.maximize(id, true)` | `grandeur_window_maximize` | `IsZoomed` 从 False → True，窗口 720×480 → 1936×1096 |
| `Window.isMaximized()` | `grandeur_window_is_maximized` | 点最大化后读回 true（标记块从红变绿） |
| `Window.minimize(id, true)` | `grandeur_window_minimize` | — |
| `Window.fullscreen(id, true)` | `grandeur_window_fullscreen` | `Fullscreen::Borderless(None)` |
| `Window.alwaysOnTop(id, true)` | `grandeur_window_always_on_top` | `WS_EX_TOPMOST` 被设上 |
| `Window.setSize(id, 960, 600)` | `grandeur_window_set_size` | 窗口变成 960×600 |
| `Window.center(id)` | `grandeur_window_center` | 从 (297,169) 移到 (480,240) |
| `Window.borderless(id, true)` | `grandeur_window_borderless` | `set_decorations(false)` |
| `Window.opacity(id, 0.85)` | `grandeur_window_opacity` | Win32 `SetLayeredWindowAttributes` |
| `Window.requestRedraw(id)` | `grandeur_window_request_redraw` | — |
| `Window.focus(id)` | `grandeur_window_focus` | `focus_window()` |

* **为什么透明度走 Win32**：winit 的 `WindowAttributes::with_transparent` 只在
  **创建时**能设，运行期改不了 —— 透明度滑块要能拖，只能
  `SetLayeredWindowAttributes`（`WS_EX_LAYERED` + `LWA_ALPHA`）。
* **状态回读**：`frame_window` 每帧 `ffi::note_window_state(is_maximized,
  is_minimized)` → `grandeur_window_is_maximized/minimized` 读它。这是
  「上一帧」的状态，不阻塞、不发请求。
* `Windows` 的 `windows` crate 补了 `Win32_UI_WindowsAndMessaging` /
  `Win32_Graphics_Gdi` 两个 feature（透明度和窗口样式要用）。

### 23.3 踩到的坑

1. **`grandeur_width` 的 `#[unsafe(no_mangle)]` 被删过一次** —— 结果就是
   链接时 `LNK2019: 无法解析的外部符号 grandeur_width`。检查方式：
   `grandeur_` 开头的函数都要有这个属性，否则导出的是 mangled name。
2. **`candlec build` 用的是 `target/release/grandeur.lib`**（不是 debug 的）：
   `Toolchain::build_grandeur` 跑的是 `cargo build --release -p grandeur`。
   改完 Rust 要么 `cargo build --release -p grandeur`，要么让 candlec 自己 build。
3. **`window.is_minimized()` 返回 `Option<bool>`，`is_maximized()` 返回 `bool`**
   —— 两个类型不一样。
4. `SetLayeredWindowAttributes` 的第二个参数在 `windows 0.62` 里是
   `COLORREF` newtype，不是 `u32`。

### 23.4 「还没做的」—— 已补（2026-12）

这一节原来列的三项现在都做了：

* **系统对话框** —— `platform/dialog.rs`（`IFileOpenDialog` /
  `IFileSaveDialog` + `MessageBoxW`）+ Candle 侧 `lib/framework/dialog.candle` 的
  `Dialog`。见 §24。
* **Mica / Acrylic** —— `platform/mica.rs`（`DwmSetWindowAttribute`）。
  注意：**Win11 22000+ 才有**，本机 Win10 只能开到「深色标题栏」。
  透明背景链路见 §25。
* **a11y** —— `engine/a11y.rs` + `lib/abstraction/a11y.candle` 的语义树，以及
  `platform/uia.rs` 的 UIA 提供者（§26）。

## 24. 系统对话框 / 背板材质 / a11y（§23.4 的「还没做的」补完了 —— 详见 §25–§27）

### 24.1 系统对话框（`platform/dialog.rs`）

* **文件选择**：`IFileOpenDialog` / `IFileSaveDialog`（COM）。`grandeur_file_open` /
  `grandeur_file_save` 返回**选中的路径**（空串 = 取消）。
  `filter` 是 `\0` 分隔的「组名\0模式」对，形如
  `"图片\0*.png;*.jpg\0全部文件\0*.*"`（`COMDLG_FILTERSPEC` 数组 + `SetFileTypes`）。
* **消息框**：`MessageBoxW`。`grandeur_message_box(text, title, kind)`，`kind`:
  0 信息、1 警告、2 错误、3 询问；返回按钮 1 OK / 2 取消 / 6 是 / 7 否。
* 两者都是**阻塞**的（模态）。`CoInitializeEx(APARTMENTTHREADED)` 每次调用都做，
  **不** `CoUninitialize` —— COM 的引用计数由进程管（webview2 可能正在用同一个
  apartment）。
* Candle 侧：`lib/framework/dialog.candle`（`Dialog.open/save/message/info/warn/error`）。
* **实测**：点「打开文件」→ 类名 `#32770`、标题「选个文件」的系统对话框弹出；
  点「消息框」→ `#32770`、标题「提示」弹出；关闭后都干净消失。

### 24.2 背板材质 + 深色标题栏 + 圆角（`platform/mica.rs`）

* `grandeur_window_backdrop(id, kind)`：0 关、1 Mica、2 Acrylic、3 Mica Alt
  → `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)`。
* `grandeur_window_dark_titlebar(id, on)`：`DWMWA_USE_IMMERSIVE_DARK_MODE`。
* `grandeur_window_corner(id, pref)`：`DWMWA_WINDOW_CORNER_PREFERENCE`。
* 都走 `WindowAction` 请求队列（和 `Window.maximize` 等同一套）。
* Candle 侧：`lib/framework/material.candle`（`Material.backdrop/darkTitlebar/corner`）。
* **诚实提醒**：调用成功 ≠ 看得见。Mica 要窗口**客户区透明** + clear color 带
  alpha 才会真的透出背板材质；我们的 swap chain 不透明，所以现在只是「系统
  开关接好了」。要真的看到材质，得让 clear color 带 alpha + `DwmExtendFrameIntoClientArea`
  （`extend_frame_into_client` 已接了，但没打开）。
* **实测**：
  * 深色标题栏**生效**（`DwmGetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)` 读回 1）。
  * Mica **不是本机功能**：这台是 **Windows 10 build 19045**，而
    `DWMWA_SYSTEMBACKDROP_TYPE` 是 **Win11 (build 22000+)** 的属性 ——
    调 `DwmSetWindowAttribute` 返回 E_INVALIDARG，这是正常的。
  * 所以加了 `backdrop_supported()`（RtlGetVersion 拿真实 build 号）：
    Win10 上调 Mica 会打一行
    `grandeur: Mica/Acrylic is Windows 11 only (build 22000+); this machine is older`
    —— 明确告诉调用方「这不是 bug」。

### 24.3 a11y 语义树（`engine/a11y.rs` + `lib/abstraction/a11y.candle`）

这不是完整 UIA 提供者（那要 6 个 COM 接口），是它的**底座**：

* `Widget` 基类加 `label`（可读名称）+ `role`（`A11yRole` 数值）。
* 各控件有 `a11yName()`（`label` 没设时用它 —— Button 返回 `label`，TextField
  返回 `placeholder` …），构造器里设好 `role`（Button/Checkbox/Switch/TextField/
  TextArea/Slider/Tab）。
* `App.tick` 在 `paintTree` 之前 `grandeur_a11y_reset()` + 逐个
  `grandeur_a11y_add(id, role, label, x, y, w, h, focused, disabled)` ——
  只注册 `id != 0` 的控件（没 id 的是纯装饰/容器，屏幕阅读器不该念）。
* 外部可枚举：`grandeur_a11y_count()` / `grandeur_a11y_number(index, field)` /
  `grandeur_a11y_label(index)`。Candle 侧 `A11y.count()/id()/role()/label()/isDisabled()/isFocused()`。
* **实测**：`A11y.count()` 返回 5（3 按钮 + 复选框 + 状态行？），`A11y.label(0)`
  读回「打开文件对话框」（就是设的 `label`）—— 语义树在工作。
* 注意：**`double` 没有 `toInt()`**（Candle 的特性），所以 `A11y.id()` / `role()`
  返回 `double` 而不是 `int`（和 `A11yRole` 常量比较用）。

### 24.4 踩到的坑

1. `windows 0.62` 里 `CoCreateInstance` 要的是 `CLSCTX::CLSCTX_INPROC_SERVER`
   （不是 `ClsCtx`）；`COMDLG_FILTERSPEC` 在 `Win32::UI::Shell::Common` 下
   （要 `Win32_UI_Shell_Common` feature）；`MARGINS` 在 `UI::Controls`
   （要 `Win32_UI_Controls`）。
2. 调 `.cast()` 要 `use windows::core::Interface`。
3. `IShellItem::GetDisplayName` 返回的 `PWSTR` 的 `to_string()` 是
   `Result<String, FromUtf16Error>`（不是 `to_string_lossy()`）。
4. `windows` crate 的 `Win32_UI_Shell` / `Win32_Graphics_Dwm` 是**可加的 feature**
   —— 加进 `Cargo.toml` 的 `features = [...]` 就能用，不用加新 crate。
5. `RtlGetVersion` 的声明（`#[link(name="ntdll")]`）不能放在函数体内 ——
   要单独的 `mod` 和 `OnceLock` 缓存。

## 25. 透明背景 / Mica 可视链路（§24.2 的「真正透出来」）

### 25.1 链路（已在代码里接通，四步）

要让 Mica / Acrylic **真的看得见**，四件事缺一不可：

1. **swap chain 的 alpha 模式** = `PreMultiplied`（不是 `Auto`）。
   Windows 上 `Auto` 是 `ALPHA_MODE_IGNORE` —— clear 的 alpha=0 会被直接
   忽略，窗口永远不透明。这一项在 **创建 surface 时**决定（`WindowSurface::create`
   读 `transparent_window_requested()`），所以程序必须在 `grandeur_run`
   **之前**说「我要透明」。
2. **clear 的 alpha = 0**：`grandeur_background_transparent(1)` 让每帧的
   clear 颜色 alpha 设 0。**持久**语义（不是「本帧消费掉」）—— 因为可能在
   `grandeur_run` 之前就调。
3. **窗口 `with_transparent(true)`**：`window_attributes(..., transparent)`。
4. **`DwmExtendFrameIntoClientArea(-1)`**：`grandeur_window_extend_frame`
   → `WindowAction::ExtendFrame` → `mica::extend_frame_into_client(hwnd, -1)`。
   让 DWM 把客户区当「可透明」区域。
5. （Win11）`DWMWA_SYSTEMBACKDROP_TYPE` = Mica → `Material.backdrop`。
6. `WS_EX_LAYERED`：`Material.enableMica` 里用 `opacity(0.99)` 顺手设。

Candle 侧一个开关：`Material.enableMica(id, Backdrop.Mica)` 把 2–6 打包；
但**第 1 项必须在 `main()` 里、`grandeur_run` 之前**：
```candle
int main() {
    Material.transparentBackground(true);   // ← 必须在 run 之前
    grandeur_run(frame);
    return 0;
}
```

### 25.2 实测（本机 Windows 10 19045）

* clear alpha 变 0：`bg [0.008, 0.0086, 0.0103, 0.0]`（trace 确认）。
* surface 的 alpha_mode 变 `PreMultiplied`（日志不再有「after the surface
  was created」警告 —— 说明窗口创建时就是透明的）。
* `extend_frame` 调了。
* **结果**：背景从深色 (22,23,26) 变成 **白色 (255,255,255)**。

### 25.3 为什么是白色 —— Win10 的硬限制

**Windows 10 上没有 Mica**（`DWMWA_SYSTEMBACKDROP_TYPE` 是 Win11 22000+ 的
属性，`backdrop_supported()` 判定为 false），**DWM 在 Win10 上也没有「透出
后面窗口」的合成**。于是 clear 的 alpha=0 只能被画成白色。

所以：
* 在 **Win11** 上，这套链路（PreMultiplied + alpha 0 + extend frame +
  `DWMWA_SYSTEMBACKDROP_TYPE`）应该能真的看到背板材质 —— 但**这台机器
  验证不了**。
* 在 **Win10** 上，透明窗口就是白底，不是 bug。
* 代码里加了明确的日志：`grandeur: transparent clear on Windows 10 renders
  as white (no Mica backdrop in Win10). Mica/Acrylic needs Windows 11 22000+.`

### 25.4 踩到的坑（都是真的踩了）

1. **不能重建 surface**：把已 attach 的 surface 换成新的会得到
   `In Surface::configure: Invalid surface`（wgpu 30 的校验当场 panic）。
   透明必须在**创建时**决定。
2. **`grandeur_background_transparent` 的「每帧消费」语义会吃掉
   `grandeur_run` 之前设的标志** —— 改成持久。
3. **`App.tick` 每帧 `grandeur_background(surface)`（alpha=1）会盖掉
   透明的 alpha** —— 所以透明是在 `paint.rs` 取完 background 之后、
   `take_background_transparent()` 为真时把 `background[3] = 0`。
4. `resumed` 里读 `transparent_window_requested()` 时，标志必须在
   `grandeur_run` 之前设好 —— 所以文档里强调「在 main 里调」。

## 26. UIA 接入（§24.3 的「完整 UIA 提供者」老账）

### 26.1 做了什么

`platform/uia.rs`：把 a11y 语义树翻译成 Windows UI Automation（UIA）的 COM
接口，通过 `WM_GETOBJECT` 交给系统。

* **子类过程**：winit 自己处理窗口过程、不转发 `WM_GETOBJECT` —— 所以用
  `SetWindowSubclass`（comctl32）在它**之前**挂一个子类过程，认得的消息自己
  答，不认得的交给 `DefSubclassProc`。
* **两个接口**：`IRawElementProviderSimple`（属性）+ `IRawElementProviderFragment`
  （树导航）+ `IRawElementProviderFragmentRoot`（`ElementProviderFromPoint` / `GetFocus`）。
  用 `#[windows::core::implement(...)]` 生成 COM 的 QI/AddRef/Release。
* **属性**：Name / ControlType（按 `role` 映射）/ IsEnabled / IsKeyboardFocusable /
  HasKeyboardFocus / IsControlElement / AutomationId / ClassName / FrameworkId /
  ProcessId。
* **语义树**：`paint.rs` 每帧 `uia::publish(&a11y::snapshot())`，并且**在最前面
  插一个「容器」节点**（index 0，代表窗口本身）—— 控件从 index 1 开始。
* 两处窗口创建（`resumed` 里 1 个、`grandeur_open_window` 里 1 个）都
  `uia::install(hwnd)`。

### 26.2 实测结果（诚实版）

**通了的部分**：

| 项 | 结果 |
|---|---|
| `WM_GETOBJECT` 收到 | ✅ trace：`hwnd=... lparam=-25 nodes=5` |
| `UiaReturnRawElementProvider` | ✅ 返回 `0x10000`（合法 LRESULT） |
| UIA 客户端拿到我们的 provider | ✅ `root: [] type=ControlType.Window class=Grandeur` |
| `GetPropertyValue` 被调用 | ✅ trace：Name(30005) / ControlType(30003) / IsEnabled(30016) / … |
| `Navigate` 被调用 | ✅ trace：`from=0 dir=0`（Parent）、`dir=1`（NextSibling） |

**没通的部分**：

* UIA 客户端**从不调用 `Navigate(FirstChild)`**（`dir=3` 一次都没出现）。
  它只问 Parent 和 NextSibling —— 说明它把 provider 当成「窗口的一个
  元素」，而不是「窗口的根」。
* 于是 `GetFirstChild` / `RawViewWalker` 都拿不到子元素 ——
  `children count: 1`，那 1 个还是容器自己（name 空、type Window/Pane、
  rect=Empty）。
* 也就是说：**屏幕阅读器现在能读到「这是个 Grandeur 窗口」，但读不到里面的
  按钮**。

**为什么会这样**（推测）：`UiaReturnRawElementProvider` 的 lparam 是 `-25`
（`UIA_ENDPOINT_OBJECTID`）—— 那是「进程的 UIA 端点」，不是「窗口的根
元素」。真正的根元素要用 `-4`（`UIA_ROOT_OBJECTID`），而 trace 里 `-4`
**从来没被问过**（winit 的窗口过程没让我们看到它，或者 UIA 根本没走那条路）。
要真正让 UIA 的 tree builder 认我们的 provider，得让「窗口的 provider ==
我们的容器」，这一步还没走通。

### 26.3 状态

* 代码里的 UIA 实现是**完整、可编译、有单测**的（14/14）。
* **但「屏幕阅读器能读到控件」这个目标没达到** —— 只到「能读到窗口」。
* 继续做需要对着 UIA 内部（`UIAutomationCore` 的 tree builder 怎么决定
  「谁的 children 问谁」）调试，不是补几个接口就行。
* `engine/a11y.rs` 的语义树 + `lib/abstraction/a11y.candle` 的 `A11y` 枚举**仍然是
  可用的**（程序自己读、测试断言 —— 和 UIA 无关）。

### 26.4 踩到的坑

1. **exe 比 lib 旧**：`candlec build` 只在 LLVM 变了才重新链接 —— Rust 库更新
   后必须**删掉旧 exe**（`Remove-Item grandeur_a11y.exe`）再 build，否则跑
   的是旧代码（这一轮为此浪费了很久：trace 怎么都不打）。
2. `VARIANT` 的 union 字段是 `ManuallyDrop<VARIANT_0_0>`，写之前要
   `(*v.Anonymous.Anonymous).vt = ...`；`bstrVal` 也是 `ManuallyDrop<BSTR>`。
3. `#[implement]` 生成的 `From<NodeProvider>` 只对它**列出的**接口有效 ——
   所以 `FragmentRoot()` 里要 `let provider: IRawElementProviderFragment = ...
   .into();` 再 `.cast::<IRawElementProviderFragmentRoot>()`（要
   `use windows::core::Interface`），或者把 `IRawElementProviderFragmentRoot`
   也列进 `#[implement]`。
4. `windows` crate 的 `windows-core` 没有 `implement` feature（`implement`
   宏总是导出）—— 加 `windows-core = "0.62"` 就行，别写 feature。
5. `WM_GETOBJECT` 的 lparam 是 `-25`（endpoint）不是 `-4`（root object id）——
   两个都要答（`-4` 也要接受，虽然实测没被问过）。

## 27. §21.2 缺口清单的当下状态（2026-12 收尾）

§21.2 那份「常用控件缺口」清单已逐条核对：**几乎全部已落地**。对照表：

| §21.2 列出的缺口 | 现在 | 在哪 |
|---|---|---|
| 浮层（Modal / Toast / Popover / Menu / ContextMenu） | ✅ | `modal.candle` `toast.candle` `popover.candle` `menu.candle` `contextmenu.candle` |
| Tooltip | ✅ | `tooltip.candle` |
| 表格（Table） | ✅ | `table.candle` |
| Wrap / Grid | ✅ | `wrap.candle` `grid.candle` |
| Checkbox / RadioGroup / Switch | ✅ | 三个都有 |
| Select / Tabs / Slider / Progress / Spinner | ✅ | 五个都有 |
| TextField / TextArea 的键盘/选区/IME | ✅ | 见 §18 |
| 焦点系统（Tab 环） | ✅ | `widget.candle` 的 `tabbable` / `tabOrder` |
| disabled 作为基类能力 | ✅ | `Widget.disabled` + 命中也拦 |
| DPI / 缩放 | ✅ | winit 的 scale factor |
| **Breadcrumb / Chip / Segmented** | ✅ 本轮补 | 见下 |
| **DatePicker / NumberInput** | ✅ 本轮补 | 见下 |
| **Accordion / Collapse / Tree** | ✅ 本轮补 | 见下 |
| **Snackbar** | ✅ 本轮补 | 见下 |
| 键盘触发按钮空格/回车 | ✅ | `Button` 的键盘激活 |
| 右键菜单 | ✅ | `contextmenu.candle` |

### 27.1 本轮补的 9 个控件

都在 `pkgs/grandeur/lib/`，一个文件一个控件，`candlec check` 全过：

* **`chip.candle`** —— 可移除的标签（`ChipTone` + `setRemovable`）。
* **`segmented.candle`** —— 分段控件（紧凑互斥按钮条，选中项实心）。
* **`breadcrumb.candle`** —— 面包屑（`crumb()` 逐项加，末项为当前页）。
* **`tree.candle`** —— 树形控件（`TreeItem` 扁平存储 + `depth` 缩进 +
  `expanded` + `selected`，箭头 ▸/▾）。
* **`collapse.candle`** —— 单个折叠面板（`setOpen` + `body`）。
* **`accordion.candle`** —— 手风琴（多个面板，同一时刻只展开一个，
  `addPanel(title, content)` + `openIndex`）。
* **`numberinput.candle`** —— 数字输入（TextField + − / + 步进，`value` /
  `min` / `max` / `stepBy`，`format` / `parse` 手写）。
* **`datepicker.candle`** —— 日期输入（`YYYY-MM-DD` + 月历一行 1..days，
  `daysInMonth` 含闰年）。
* **`popover.candle`** —— 锚定位置的浮层（`Placement` 四方位 + `elevation`）。
* **`snackbar.candle`** —— 底部提示条（**可带操作按钮**，和 Toast 的区别：
  Toast 纯提示、Snackbar 能回调；用 `grandeur_clock_ms()` 计时、淡入淡出）。

示例：`examples/grandeur/grandeur_new_widgets.candle`（全部 9 个装在一个
窗口里）。

### 27.2 回归

* 16 个示例 `candlec check` 全过（新增 `grandeur_new_widgets`）。
* `cargo test -p grandeur --features standalone`：**14 个测试全过**。

### 27.3 写这些控件时踩的语言坑（实测，文档里没有）

1. **`when` 是 Candle 的循环关键字（while 语义），不是条件分支** —— 语法
   `when (条件) { 循环体 }`：条件为 true 时重复执行，等价于其他语言的
   `while`。词法里只有 `TokenKind::When`、没有 `TokenKind::While`；解析器
   `parse_when` 产出 `Statement::When`；CIR `lower_when` 生成回跳条件块，
   `break`/`continue` 的出口与继续目标都指向它。条件分支用
   `if (...) { } else if (...) { } else { }`（`else if` 实测可用）。
   **别把 `when` 当 `if` 写**：条件恒真时会死循环。
2. **`int` / `double` 不能强制转换**（`(int)x` 不是语法），也没有
   `toInt()` / `toDouble()`；`double.toString()` 是可以的。想取整就手写
   循环（`Math` 不在 prelude 里，`Math.floor` 会报 undefined）。
3. **`text[i]` 返回 `char` 不是 `String`**；比较用 `text.substring(i, i+1)`
   或 `text.iterator()` + `ord(c)` 拿码点。
4. **`List<TextField>` 不能赋给 `List<Widget>`** —— 泛型是名义的。
5. **`onClick()` 的签名是 `void` 无参数**（基类 `Widget` 的那个）—— 控件
   里自己写 `int onClick()` 会报 S0073 signature incompatible。
   点击分发有两条路：老的 `App.takeClick()` 的 id 队列（继续可用），和
   新的回调（见 §28，推荐）。
6. **`add` 是 `Widget` 的方法** —— 想加多个元素要用别的名字
   （Accordion 用 `addPanel`，否则 S0073）。
7. **`FontSize` 没有 `Lg`** —— 只有 `Caption/Small/Body/Label/Title/
   Heading/Display/Hero`。
8. **焦点环是基类 `Widget` 统一画的** —— 控件别自己再画一遍。
9. **`pad2` 这类自己的方法要 `this.pad2(...)`** —— 直接 `pad2(...)` 会报
   undefined function。

---

## 28. 回调式 API（用 Candle 的一等函数值重构）

前提是语言侧补齐了：一等函数值 / 闭包捕获 / 可空函数类型 `void Function()?` /
`f"..."` 字符串插值（解释器与原生后端都通了，见 `examples/function_values.candle`）。

### 28.1 用法

```candle
Button save = Button("保存");
save.onClicked(lambda() { State.clicks = State.clicks + 1; });
```

- **不用 id**：`withId(...)` 变成可选的（老代码照旧跑）。
- 回调是普通字段 `Widget.clickCallback`（`void Function()?`），可以为 null。
- `Widget.onClicked(...)` / `Widget.onActivated(...)` 是链式 setter（返回 `Widget`）。
- 子类的 `@override void onClick()` 仍然有效，并且它们的自管理逻辑跑完会
  `super.onClick()` —— 也就是说，**自管理 + 回调可以同时生效**。

### 28.2 为什么「没 id 点不到」以及怎么修

整棵树的交互（命中的 hover / pressed、focus、`App.takeClick` 队列）都是**按 id 记的**。
新写法不设 id，于是：

- `Widget.interactive()` 原来要求 `id != 0` → 加了 `hasIdentity()`：
  **有 id 或挂了回调**，都算有身份。
- `App.feed` 里全靠 `hoveredId != 0` 判断「点到东西了」 → `App.tick` 之前加了一步
  `App.assignIds(tree, 17)`：按**结构路径**（`父 path * 31 + 子序号 + 1`）给
  「挂了回调但没 id」的控件补一个确定性的 id。用 path 不用计数器：树每帧重建，
  计数器会随机变，path 在同构树上稳定，hover/pressed/focus 才跟得住。

### 28.3 实测（真窗口，Vulkan，刘畅）

`examples/grandeur/grandeur_callbacks.candle`：
- 点「点我 +1」 → 控制台 `[click] clicks=1`，画面计数文字随之更新（3192 px 变化）
- 点「切换主题」 → 整窗深→浅（均码 35 → 252），再点一次切回（252 → 35）
- 点「+2」 → `clicks=5`（闭包捕获了局部变量 `step`）

### 28.4 顺带修掉的语言/后端问题（都是本轮之前就有的）

- **`VirtualCall` 的候选表漏了「派生类没有覆写」的情形**：候选只登记
  「自己定义了这个方法的类」。运行期类型是派生类但它用的是继承来的实现时，
  select 链落不到对应项 —— `parallel_gc_stress` 就是这么 -1073741819 崩的。
  已改成沿父链找最近的实现（method / `call` 两处）。
- **`VirtualCall` 单候选时的直调**：那种「只有一个候选就直调第一个」的优化是错的
  （运行期类型可能不是那一个），改成无条件 type id + select 链 + 间接调用。
- **解释器**（`--backend interpreter`）：
  - `ellipsis` 外部函数（grandeur FFI）以前没有实现 → 现在按返回类型给零值
    （int 0 / double 0.0 / bool false / String "" / 其余 null），
    `grandeur_width()` 这类在解释器里可以调到。
  - `Value::Type.className.member`（静态字段通过类名/实例访问）以前报
    `member access requires an object` → 补上沿父链找静态字段。
  - 于是 **grandeur 示例现在可以在 `--backend interpreter` 下跑通一遍**
    （只是没有真窗口，`grandeur_run` 直接返回）。

### 28.5 没做 / 已知限制

- `Math` 类不存在（`Math.floor` 会报 undefined）。
- 没做 record 字面量（用 `class + (this.x, this.y)` 构造器 + 命名实参代替）。
- `List<TextField>` 不能赋给 `List<Widget>`（名义泛型，Dart 也不是）。

### 28.6 逐控件点击实测（2026-12）

`examples/grandeur/grandeur_controls.candle`：把每个有自管理逻辑的控件摆一列，
挂 `onClicked`，在真窗口里逐个点，状态打到 stdout。

| 控件 | 点击后 | 结论 |
|---|---|---|
| Checkbox | `[cb] checked=true` | ✅ |
| Switch | `[sw] on=true` | ✅ |
| RadioGroup | `[rg] selected=0 → 1 → 2` | ✅ |
| Slider | `[sl] value=0.147` | ✅ |
| Segmented | `[sg] selected=2`（修复后） | ✅（**修了 bug**） |
| Select | `[sel] selected=0 expanded=false`（修复后） | ✅（**修了 2 个 bug**） |
| Tabs | `[tb] selected=1` | ✅ |
| Button | `[btn] clicked` | ✅ |

#### 这一轮修掉的 4 个控件 bug

1. **Segmented 根本没有实现 `onClick`** —— 点下去什么都不发生（悬停高亮还是
   靠 `id + 1 + i` 拼的）。补了 `segmentAt(px)`（按 x 找段号）、`onClick`
   （选中 + `super.onClick()`）、`onKey`（方向键换段）。
2. **Select 的下拉列表点击被兄弟控件抢走** —— 列表画在自己的矩形之外，
   命中测试按子控件逆序走，伸出来的部分先被后面的兄弟控件拿到
   （实测被 Tabs 吃掉）。加了 `Widget.popupContains(px, py)` 钩子：
   子类覆盖表示「我的浮层盖住了这一点」，父容器在逆序遍历前先问一遍。
   Select 覆盖它报上了列表矩形。
3. **Select 选中选项后不触发回调** —— `onClick` 里命中选项那条分支
   `return` 之前没有 `super.onClick()`。已补。
4. **Menu / Modal / TextField / TextArea 的提前 `return` 分支同样漏回调**
   （选中条目 / 按下按钮 / 双击选词）。均已补上 `super.onClick()`。

#### 两个「看起来像 bug」其实不是

- **Slider 点左端 `value=0.0`**：`(20-12-8)/(696-16) ≈ 0.004`，显示成 0.0 是对的。
- **`build()` 每帧新建 `Select()`**：实例换了，`expanded` 没了 —— 这是写法
  问题，真实程序里控件要么静态持有、要么由状态驱动。

### 28.7 第二轮逐控件点击实测 —— 又抓到 6 个「点不动」的控件（2026-12）

上一轮（§28.6）只测了 8 个自管理控件。这轮把 65 个 `pkgs/grandeur/lib/*.candle`
按「有没有交互钩子」全表扫了一遍，发现一类**系统性**问题：

> **`paint` 里按 `this.id + 1 + i` 算悬停高亮、但整个文件里没有 `onClick`。**

命中测试只返回真实控件，那个合成 id 永远不是 `hoveredId` —— 那些
`isHovered(this.id + 1 + i)` 全是死代码。中招的 6 个：

| 控件 | 原来 | 现在 |
|---|---|---|
| Accordion | 无 `onClick`，`openIndex` 只能程序调 `setOpenIndex` | `headerAt(px,py)` 按几何算标题行；点标题展开/再点收起（手风琴语义）；上下键挪、Enter 展开 |
| Tree | 无 `onClick`，`expanded`/`selected` 只能程序改 | `rowAt(py)` + `arrowAt(item,px,py)`；点箭头只展开/收起、点文字选中；上下挪行、左右展开收起、Enter |
| Breadcrumb | 文件头写着「每一项可点」，实现里没有 | `indexAt(px)` 按几何算项号；`clicked` 记最近点的是第几项 |
| Chip | 有 `focusable` 但点 × 什么都不发生 | `onRemove(cb)` + `hitRemove(px)`；Delete/Backspace 也移除 |
| NumberInput | ± 只是画出来的；**内部 TextField 根本没 add 进 children**（注释写着「输入框是个子节点」） | `buttonAt(px)` 命中 ±、夹在 [min,max]；输入框真的成子节点；上下/左右键步进 |
| DatePicker | 点不展开、点数字不选；**日历 31 个数字全叠在 7 个位置**（`cellY` 恒定、`col` 只取 0..6） | `calendarRows()` + `dayAt(px,py)` 多行网格；点框开关、点数字设日期并收起；方向键挪、Esc 收起 |

#### 顺带加的一个机制：`Widget.handlesClick`

这 6 个里 accordion / breadcrumb / numberinput 原来 `id == 0`
（`focusable = false` 又没回调）—— `assignIds` 不给编号、命中测试直接跳过，
**加了 `onClick` 也点不到**。`Widget` 增加 `bool handlesClick`（默认 false）并纳入
`hasIdentity()`：

```
hasIdentity() => id != 0 || clickCallback != null || activateCallback != null
                 || focusable || handlesClick
```

`Scroll` 早就该用这条（它的滑块拖拽写在 `onClick`/`onDrag` 里、程序不挂回调），
之前靠 `handlesClick` 之前的 `focusable` 碰巧没暴露；现在语义明确了。

#### 顺带修的语言 bug：`bool` 的 `==` / `!=` 编不过

`part_002_emit_instruction.rs` 的 match 只给 `Bool` 配了 `and`/`or`，
`Equal`/`NotEqual` 落到兜底 `(_, Equal) => "icmp eq i64"` —— 拿一个已经
`trunc` 成 `i1` 的值去和另一个 `i1` 值做 `icmp eq i64`，LLVM verifier 报
`'%vX' defined with type 'i1' but expected 'i64'`。补了：

```
(CirType::Bool, Equal)    => "icmp eq i1",
(CirType::Bool, NotEqual) => "icmp ne i1",
```

**必须放在兜底 `(_, Equal)` 之前**，否则不可达（编译器给出 unreachable pattern 警告）。
触发场景很普通：`date.open != lastOpen`（对象 bool 字段 vs static bool 字段）。

#### 又踩到的 Candle 类型规则（Grr）

- **`Space.*` / `FontSize.*` / `Radius.*` 是 int**（`theme.candle` 里 `static final int`）。
  和 double 混算会触发 `cannot lower conversion from Double to Int`，CIR 直接拒绝。
  **三元表达式里一边 int 一边 double 更是一定炸**（两边必须同类型）。
  修法：先把 int 存进 double 局部变量、或 `if/else` 拆开。
- **没有 `int.toDouble()`**（也不允许 `(double)x`）。要乘就逐次累加
  （`indentOf(depth)` 循环加 `indentWidth()`）。
- `List` 只有 `add` / `remove(值)`；**没有 `removeAt` / `pop` / `insertAt`**。
  想按索引删得自己重建。

#### 实测（`examples/grandeur/grandeur_interactive.candle`，760×760 真窗口）

```
[acc] openIndex=-1        ← 点第 0 个标题，收起
[acc] openIndex=1         ← 点第 1 个标题，第 1 展开、第 0 自动收起
[tree] selected=1         ← 点第 1 行文字
[tree] rootExpanded=false ← 点第 0 行箭头，只收起、选中项没动
[crumb] clicked=1         ← 点第 2 项
[num] value=2 → 4         ← 点 − 再点 +
[date] open=true rows=5   ← 点日期框，日历展开（12 月 31 天 → 5 行）
[date] day=5 open=false   ← 点日历上的 5 号，日期设为 5、自动收起
[chip] removed            ← 点 chip 的 ×（回调路径）
```

Chip 的 × 在原生窗口那一次因**系统拒绝了前台激活**（`SetForegroundWindow`
被拒、`AttachThreadInput` 也不行）没点到；已在解释器里验证 `cbNull=false`
且 `hitRemove(52.0)==true`，走的和 `Widget.onClicked` 同一条回调路径。

回归：`examples/grandeur/*.candle` 21 个全 `check` 通过；
`scripts/test-e2e.ps1` → `All Candle native differential tests passed.`。

### 28.8 行/列点击入口：ListView 与 Table（同轮补上）

§28.7 之后把剩下的「点了有语义但库里没入口」的控件补完：

| 控件 | 原来 | 现在 |
|---|---|---|
| **ListView** | 只有 `onWheel` —— 滚得动、点不动。`rows` 里的行控件是程序每帧现造的（`Text` 之类），没有 id 也没有回调，命中测试看不到；「点第 N 行」在库里没有入口 | `indexAt(py)`（用 `py - (y+padding) + offset` 除以 `stride` 反推**数据下标**）、`onRowClick(callback)`、`pickedRow`；`handlesClick = true` |
| **Table** | 只有一个 `paint`（自己画整张表、不建子控件），既没有 `onClick` 也没有行列命中 | `rowAt(py)`（跳过表头 + 行高）、`columnAt(px)`（按 `columnWidth` 权重逐列累加）、`onCellClick(row, col)`、`pickedRow`/`pickedCol`；`handlesClick = true` |

两者都用和 `paint` **同一套几何**反推，所以「画在哪儿」和「点在哪儿」是同一份坐标。

#### 实测（`examples/grandeur/grandeur_interactive.candle`，760×900）

```
[list] row=1          ← 点列表第 1 行（y≈690）
[table] cell=1,0      ← 点表格第 1 行第 0 列（y≈820）
[table] cell=1,1      ← 点同一行的第 1 列（x≈400）
```

注：`ListView` 的 `rows` 里每行的文字是程序自己填的 `Text`（行内容），点击由
`ListView` 自己反推数据下标 —— 所以「行内不做子控件交互、只报告第几行」是这套
设计的前提；要在行里放按钮，用 `Scroll` + 普通控件那一套。

### 28.9 浮层三件套实点：Menu / Popover / Snackbar（同轮补上）

这轮把 §28.7 名单里剩下的浮层也点了。抓到的三个真问题（都不是「缺 onClick」那种）：

| 控件 | 问题 | 修法 |
|---|---|---|
| **全部 absolute 子节点** | `measureFlex` 的 `if (!child.absolute)` 把整个 `measure` 跳过了 —— 新造的绝对定位控件 `w/h` 恒为 0，Menu/Popover **画出来是 0×0**、`contains` 全假 | `measureFlex` 里给 absolute 子节点仍然 `measure(inner)`，但不参与主轴/交叉轴汇总 |
| **Menu** | 没有 `handlesClick`；`id==0` → 命中测试跳过 → 菜单**开着也点不动**（连「点外面关」都做不到）；也没有 `setOpen/close` | `handlesClick = true`；补 `setOpen(bool)` / `close()`；`hasIdentity()` 覆盖成「只有 open 时才算有身份」（关着的菜单不该挡住别的控件） |
| **Popover** | 没有 `onClick`；开着时 `open` 只能程序改 | `handlesClick = true`；`hasIdentity()` 同 Menu（open 才有）；覆盖 `contains` 用 `absX/absY/w/h`（`Modal` 那条坑）；`onClick` 点外面关；`onKey` Esc 关 |
| **Snackbar** | `measure` 返回 1×1、`layout` 又把它按回 1×1 → `contains` 永远假；没有 `onClick`；没有 `onAction` 回调 | 补 `boxWidth()/boxHeight()/inAction()`（与 `paint` 同一套坐标）；`onAction(cb)/onTap(cb)`；`onClick` 按几何判定操作按钮/本体；`measure` 用 `boxWidth/Height`；`layout` 不再覆盖 w/h |
| **点外面关浮层** | 没有统一入口（Popover 想关也收不到事件） | `Widget` 加 `void onOutsideClick(px,py) {}` 空钩子；`App.feed` 点中后 `App.dismissOutside(root,px,py,hitId)` 递归通知所有控件（跳过被点中的那个）；Popover 覆盖它：点不在自己矩形里 → `open = false` |

#### 实测（`grandeur_interactive.candle`，760×900）

```
[menu] picked=1 open=false   ← 点菜单第 1 项（New），菜单收起
[list] row=2                 ← 点列表
[pop] open=false             ← 点气泡外面（600,220），气泡收起
[snack] tap                  ← 点提示本体
[hover] id=546 ...           ← hover 到 snackbar（id=546）
```

顺带一个坐标坑（记一下，下次不踩）：
`window_capture` 拿到的图是**客户区像素**，但 `mouse_click` 的坐标送过来会命中到
`window_capture` 图上同一像素；而窗口 `set_size` 后**头一两帧** `grandeur_width()`
仍是旧值（720×480），所以贴近窗口底部的控件（Snackbar）要等窗口尺寸刷新生效
后再点。实测 (380,855) 命中、`(445,858)` 差 1px 落空（`top=833.15`）。

### 28.10 Select 点外面收起 + Tooltip 真延迟 + DatePicker 星期对齐/翻月

补完 §28.9 之后剩下的三个「小但一直在」的欠账：

| 项 | 之前 | 现在 |
|---|---|---|
| **Select** 展开后点别处 | 只在点自己时收（`onClick` 里 `expanded = !expanded`），点别处永远关不掉 | 覆盖 `onOutsideClick`：点不在自己矩形里、也不在 `popupContains` 报的列表里 → `expanded = false`（用 §28.9 的 `App.dismissOutside` 通道） |
| **Tooltip** `delayMs` | 注释写着「简单起见，只要被悬停就显示」—— `delayMs` 是个摆设 | 用 `grandeur_clock_ms()` 真的计时：`static double hoverStart` + `static int hoverTarget`，一致悬停满 `delayMs` 才出；换目标重新起表；`delayMs <= 0` 立刻显示 |
| **DatePicker** 星期对齐 | 每月 1 号永远画在「周一」那一列（1..days 简单排成 7 列网格） | `weekdayOfFirst()`（Sakamoto t 表，0=周一）；`slotOfDay(d) = weekday + d - 1`；`calendarRows()` / `dayAt()` / `paint` 全按 slot 算 |
| **DatePicker** 月份翻页 | 无（只能改 `month` 字段程序改） | 日历顶部加一行 `‹ 2026-12 ›`（`headerHeight()/headerY()`），`navAt()` 判左右箭头、`shiftMonth(dir)` 换月（跨年进位、日期夹到当月天数） |

#### 验证

- `weekdayOfFirst` 对拍 Python `datetime`：2026-12→1（周二）、2026-01→3（周四）、2024-02→3，全部一致（解释器跑）。
- `shiftMonth`：2026-12-25 +1 → **2027-01-25**（跨年）、回 -1 → 2026-12-25；2026-01-31 −1 → **2025-12-31**（日期夹到 31 天）。
- `calendarRows` 12 月（wd=1，31 天 → 32 格）→ 5 行。

#### 顺带记一个 Candle 写法坑

`static final int` 的 s 表不能写成数组（没有 `static final int[] x = {...}` 这种静态数组字面量
可靠写法），所以 Sakamoto 的 12 项 t 表写成了一串 `if/else if`。丑但可靠。

### 28.11 Collapse 补 onClick（第 7 个「画出来点不动」）+ 一个自己造出来的回归

**Collapse** 和 §28.7 那 6 个一模一样：`paint` 里按 `interaction.isHovered(this.id)`
算标题栏悬停底色，但整个文件**没有 `onClick`**、也没设 `handlesClick` ——
`open` 只能程序调 `setOpen()`，点标题栏什么都不会发生。补上：

- `inHeader(py)`：点落在标题栏（不含内容体）才算
- `onClick`：点标题栏 → `open = !open` + `App.animate()`；点内容体不动
- `onKey`：Enter / Space 走 `keyActivate`
- 构造函数里 `handlesClick = true`（否则 id 恒 0，命中测试跳过）

实测（`grandeur_interactive.candle`，760×900）：点标题栏 → `[collapse] open=true`，
再点 → `open=false`。

#### 顺手修的一个**自己造成的回归**

上一轮为了让 absolute 子节点也能 `measure`，`measureFlex` 被改成：

```
if (child.absolute) { child.measure(inner); }
if (!child.absolute) {          // ← 这里把原来的 child.measure(inner) 删掉了
    child.applyMinSize();
    ...
}
```

—— 非 absolute 子节点**不再 measure**。症状很隐蔽：所有 `measure` 自己算尺寸的控件
（`Column` / `Table` / `Collapse`）`w`/`h` 变 0，只有那些 `measure` 被别处兜住的
（`ListView` 因为显式 `height`）还活着。表现为「加了个 Collapse 之后整页布局崩了」。

正确写法是两条分支都 measure：

```
if (child.absolute) {
    child.measure(inner);   // 量尺寸，但不参与主轴/交叉轴汇总
}
if (!child.absolute) {
    child.measure(inner);   // ← 别删
    child.applyMinSize();
    ...
}
```

**教训**：改「跳过 measure」这类公共路径时，先确认原来那行是不是只在 if 里；
`git diff` 应该能看见删除行 —— 这次是先改完没回头看。

# 29. Markdown 控件化：文本可选中 / 链接可点 / 代码块可复制 / 图片可交互

之前的 `MdView` 是「把文档画出来」的只读控件（等价一张图）——不能选文本、
链接点不了、代码块复制不了、图片只是 `🖼 alt` 占位。这一轮把它做成**真正
的控件**（`pkgs/markdown/lib/widget/md_view.candle`，422 行）。

## 29.1 文本选择：扁平行表 + 跨帧静态选区

- `MdRenderPainter.paint` 每帧把**每一行可选中文本**登记进 `layout.runs`
  （`MdTextRun`：全局行号 `index`、块下标 `box`、绝对坐标 `x/y/w/h`、
  字号/粗体、文字）。选区 = `[startRun, startOffset, endRun, endOffset]`。
- 选区存 `MdSnapshot`（`md_types.candle`）的 4 个**静态 int 字段**
  `selStartRun/selStartOffset/selEndRun/selEndOffset`。
  - 为什么静态：Grandeur 每帧重建控件树，`MdView` 是新对象，实例字段活不过
    一帧（和 `Interaction.carets` 同一个理由）。
  - 为什么不用 `List<int>` 静态字段：静态 `List` 读回来可能是副本，改
    `sel[0] = x` 不可靠（实测写了读不出来）→ 拆成 4 个 int。
  - 为什么不用 `Map<int, List<MdTextRun>>`：Candle 对**嵌套泛型类型实参**
    的 mangled 名不一致（`Map__int__List____candle_m26_MdTextRun` vs
    `Map__int__List__MdTextRun`）；单文档一个 `MdView` 用静态字段足够。
- 拖选：`onDrag` 用 **`App.interaction.pressX/pressY`** 算锚点 —— 不是上一帧
  `onClick` 设的。因为 `App.feed` 里 **`onDrag` 跑在 `onClick` 之前**：按下就拖、
  还没松手时 `onClick` 根本没调过（`TextField` 的拖选也走 `pressX`）。
- 双击选整行（`grandeur_mouse_double_click()`）；`Ctrl+A` 全选；`Esc` 清选区；
  `Ctrl+C` → `grandeur_clipboard_set(selectedText())`。
- 选区高亮 `ColorMix.withAlpha(Theme.current.accent, 0.30)`，在**文字之前**画
  （`selectionBand`）—— 而且必须和登记 `runs` 在**同一遍**：不能
  「先统一画选区、再遍历画字」（那一刻 `runs` 还是空的，画出来什么也没有）。

## 29.2 坐标约定（踩了最久的一个坑）

`layout.runs` 与 `layout.linkRects` 里存的是**绝对坐标**（绘制时
`originX + indent`、`originY + box.y` 已经算进去了；`originY` 就是 `this.y`，
滚动后是负值）。所以 `hitAt` / `runAt` / `offsetInRun` **不能再减 `this.x/this.y`**。

症状：点了链接没反应、拖选拖不出选区 —— 因为 `px - this.x` 把绝对坐标又减了
一遍（`viewY = -2796` 时差出去 2796 像素）。修掉后立刻正常。

## 29.3 三合一命中表：链接 / 图片 / 代码块复制按钮

`layout.linkRects`（`List<MdLinkRect>`）新增 `kind` 与 `node` 字段，`MdHit`
常量区分：`Link=0` / `Image=1` / `Button=2`（`url` 对 Button 是 `"copy"`）。

- **链接** → `onLinkTap(url)`（`view.onLinkTap(lambda(String url) { ... })`），
  悬停 `Cursor.pointer()`，文字区 `Cursor.text()`。
- **图片** → `onImageTap(url)`。
- **代码块「复制」按钮**（右上角 34×18）→ `grandeur_clipboard_set(整块代码)`
  （`MdRenderPainter.copyButton`，跟着语言标签一起画）。

命中区是**上一帧的快照**：`App.feed`（点击/拖动）跑在 `paintTree` **之前**，
而 `linkRects` / `runs` 是 `paint` 时才填的 → 用 `MdSnapshot.hits/runs`
（`MdSnapshot.remember()` 在 `MdView.paint` 末尾存）。

## 29.4 图片：真图 + 缓存

`placeParagraph` 发现「段落里只有一个 `Image` 子节点」就提升为
`MdKind.ImageBlock`（`MdRenderBlocks.placeImage`）：

- 远程 URL → `MdImages.localOf()` 第一次调 `Http.download` 下到
  `<temp>/candle-markdown/img_<hash>.bin`（字节走 `curl -o`，不经过 String）；
- 本地路径直接用；
- 纹理 `MdImages.textureOf()` 缓存（**必须静态**：每帧
  `grandeur_image_load` 会一直新建纹理直到 `wgpu: Out of Memory` ——
  `Image` 控件踩过同样的坑）；
- 按原图比例缩放（`grandeur_image_width/height`）；加载失败退化成
  占位框 + alt 文本；
- 点击命中区**永远登记**（不管图有没有画出来）。
- 行内混排的图片（文字中间夹 `![]()`）仍是 `🖼 alt` 占位（只在独占一段时提升）。

## 29.5 排版跨帧缓存 —— 「卡顿」的根因

**症状**：滚动/拖动时明显卡顿。

**根因**：控件树每帧重建 → `MdView` 是新对象 → `laidOut` 复位为 false →
每帧重跑 `MdRenderBlocks.layoutAll`（600 节点、几千次 `measureText`）。

**修法**：`MdSnapshot.layoutFor(doc, width)` / `rememberLayout`，文档对象 +
可用宽度没变就复用同一个 `MdLayout`。

**实测**：
- `MdSnapshot.layoutCount` 恒为 **1**（原来是每帧一次 → 60 帧/秒就是 60 次）
- 滚轮 60 格：1.25s → 120 格 0.70s
- 滚动时 fps **68–70**（vsync 上限 75），冷启动第一秒 40.7

## 29.6 为它新增的 stdlib 原语

- `Http.download(url, path, headers, timeoutMs)` → 字节数（失败 -1）。
  `curl -o` 直接写文件，**字节不经过 String**（PNG/JPEG 不会被 UTF-8 破坏）。
- `Fs.writeBytes(path, data)` / `Fs.readBytes(path)`（双后端一致）。

## 29.7 真键鼠实测（720×480 窗口，SendInput）

| 操作 | 结果 |
|---|---|
| 拖选正文一行 → Ctrl+C | 剪贴板 = `一个普通段落，用于测试 Markdown 的文` |
| 双击 → Ctrl+C | 剪贴板 = `1. 基础文本` |
| 点 OpenAI 链接 | `onLinkTap` 收到 `https://openai.com` |
| 点 `Hydrogen Transport` 图 | `onImageTap` 收到 `https://placehold.co/800x450/png?text=Hydrogen+Transport`，图是下载后的真 PNG（7485 字节，文件头 `\x89PNG\r\n\x1a\n`） |
| 点代码块右上角「复制」 | 剪贴板 = 整块 Python 代码（`import numpy as np ... print(f"Permeability: {P:.6e}")`） |
| 滚轮 120 格 | 0.70s，fps 68–70，`layoutCount` = 1 |

# 30. 泛型：调用点的类型参数推断

之前泛型只能用**全显式**写法（`identity<int>(7)` / `Box<int>(42)`），
日常摩擦很大。这一轮补了推断（`crates/candle-generics/src/lib.rs`）：

1. **泛型函数调用省略类型参数**：`identity(7)` → 从实参推 `T = int` →
   单态化 `identity<int>`。支持 `T` 直接绑定、`Box<T>` 匹配 `Box<int>` 实参、
   `List<T>` 匹配 `[1,2,3]`。实参类型来自整数字面量/浮点/布尔/字符/
   字符串/已声明的局部变量/构造调用/列表字面量（`infer_expression_type`）。
   推不出来的（如 `T pick<T>(T a, T b)` 两边不一致）报
   `cannot infer type arguments for generic \`pick\``。
2. **构造调用**：`Box<int> b = Box(42)` —— 声明的类型给类型参数
   （`Statement::Variable` 里的 `declared_generic`）。**注意**：无类型的
   `Box b = Box(42)` 仍然报错（`unknown type Box`），不做「猜成 Object」。
3. 收益验证：
   - `identity(7)` / `pick("a","b")` / `Box<int> b = Box(42)` / `Box<int> b = Box(n)`
     （`int n` 局部）/ `unwrap(b)`（`b: Box<int>`）全部跑通，双后端一致。

**未做**（不在这一轮）：类内泛型方法（`T first<T>(...)` 解析器拒绝）、
类型约束 `class Box<T : Object>`、`interface<T>`。

**已修**（上一节那条）：嵌套泛型实参的类型名 mangling 不一致，根因是
`candle-modules` 的 `rewrite_expression` 漏了 `TypeApply` 的类型实参。

**已修的编译器缺陷**（写 `MdView` 撞出来的，**已解决**）：
嵌套泛型实参的类型名 mangled 不一致 —— `Map<int, List<X>>` 在不同地方
被算成 `Map__int__List__X` 与 `Map__int__List____candle_m26_X` 两种名字。

根因：`crates/candle-modules/src/lib.rs` 的 `rewrite_expression` 把
`Expression::TypeApply` 当成「普通包装」处理 —— 只递归 callee，**类型实参
一点没重写**。于是 `Map<int, List<Leaf>>()` 里的 `Leaf` 保持原样，而类
声明那边已经改名成 `__candle_m1_Leaf`，类型检查器就报两个不同的类型：

```
error[S0043]: expected `Map__int__List____candle_m1_Leaf`, found `Map__int__List__Leaf`
```

修法：`rewrite_expression` 里 `TypeApply` 单独一支，用 `rewrite_type`
递归所有类型实参（顺带补了 `TypeAssert` 的目标类型、`Lambda` 的参数类型
+ 默认值、`MapLiteral` 的 `key_type` / `value_type` 这些「表达式里带类型」
的位置）。

回归：`candle-modules` 单测 `generic_type_arguments_in_expressions_are_renamed`
（临时目录写两个文件、`load` + `linked_unit`，断言 mangled 名出现在
声明类型和表达式两处、且没有裸 `Leaf`）。验收示例
`examples/nested_generics.candle`（`Map<int, List<Leaf>>`、`Box<List<Leaf>>`，
双后端 `2 7 1 9 1` 逐字节一致）。

# 31. 提示框（admonition）重做：GitHub 观感 + emoji 标题

之前是「灰底 + 3px 竖条 + 11px 小字 `NOTE`」，而且**标题和正文叠在一起**：

- `placeAdmonition` 把正文放在 `y + 8.0`；
- `admonition()` 把标题画在 `top + 4.0`（11px 字，占 ~16px 高）。

两行字直接压住（用户反馈「提示框和警告框那里也是挤压了字符」）。

## 31.1 版式（参照桌面上的 a.png）

| | 之前 | 现在 |
|---|---|---|
| 底色 | `surfaceRaised` 灰 | 强调色混到页面底色：`ColorMix.mix(surface, accent, 0.14)` |
| 左竖条 | 3px | 4px（`Radius.Sm` 圆角） |
| 标题 | `NOTE` 11px | `ℹ Note` / `💡 Tip` / `❗ Important` / `⚠ Warning` / `🛑 Caution`，14px 加粗，强调色 |
| 正文起点 | `y + 8`（**压标题**） | `y + MdStyle.AdmonitionHeader`（30），左内边距 `MdStyle.AdmonitionPad`（14） |
| 强调色 | 猜的十进制魔数 | GitHub 原色（`MdPalette.rgb(r,g,b)`，见下） |

强调色（`MdPalette.admonitionAccent`）：

| kind | 浅色 | 深色 |
|---|---|---|
| Note | `#0969DA` | `#58A6FF` |
| Tip | `#116329` | `#3FB950` |
| Important | `#8250DF` | `#A371F7` |
| Warning | `#BC4C00` | `#D29922` |
| Caution | `#CF222E` | `#F85149` |

Candle 没有十六进制字面量 → 加了个 `MdPalette.rgb(r, g, b)` =
`0xFF000000 + r*65536 + g*256 + b`。**别写十进制魔数**：第一版手算的几个
ARGB 值全是错的（Note 画成绿、Tip 画成红），白排了一次。

## 31.2 符号字面：让 ⚠ 💡 ℹ 真的画得出来

`segoeui.ttf` 和 `msyh.ttc` 的 cmap 里**一个 emoji 符号都没有**（实测 20 个常用
码位覆盖 0/20）→ 不处理就是空白（glyph id 0），标题只剩英文。

`pkgs/grandeur/src/engine/text.rs` 加第三个字面 `symbol`（`seguisym.ttf`，
Segoe UI Symbol，单色轮廓，覆盖 **20/20**）：

- `TextSystem.symbol: Option<Face>`，`face_for(weight, kind)` 按
  `0 主 / 1 CJK / 2 符号` 取，缺了退回主字面；
- `ShapedLine.glyph_cjk: Vec<bool>` 改成 **`glyph_face: Vec<u8>`**（3 种字面，
  bool 不够）；`glyph_quad` 的缓存键从 `size*2 + cjk` 改成 `size*3 + face`；
- `shape_per_char` 的逐字符回退顺序：主字面 → CJK → **符号**。

为什么不用 `seguiemj.ttf`（Segoe UI Emoji）：它是 COLR/CPAL 彩色字面，本管线的
图集是 `R8Unorm` 覆盖率（`Source::Outline`），取不到彩色层。`seguisym` 是单色
轮廓，正好。

## 31.3 实测

`MD_PATH=.toolshell/tmp/adm/adm.md`（5 个提示框的小文档）真窗口：

- 深色主题：蓝 Note / 绿 Tip / 紫 Important / 橙 Warning（+ Caution 滚动可见），
  emoji 都在，标题与正文**不再重叠**；
- 点「切换主题」→ 浅色主题：5 个块全部按上表浅色显示。

# 32. 代码块右上角：语言标签与「复制」按钮不再重叠

之前两者都从 `left + width - ...` 算起：

- 语言标签：`left + width - labelW - 16`，宽 `labelW + 12`；
- 复制按钮：`left + width - 34 - 6`，宽写死 **34**。

两个右边界只差几像素 → 「python」/「复制」糊成一团（用户反馈：复制按钮好几个
字符重叠）；而且按钮宽写死 34，中文在不同字回退下量得更宽，字会顶出底板。

修法：按钮宽 = `measureText("复制", 11) + 12`；语言标签贴到按钮**左边**再留
6px，放不下就干脆不画标签（宁可少个标签也不能压按钮）。


# 33. Windows 默认后端切到 DX12（实测省 40 MB）

`pkgs/grandeur/src/engine/gfx.rs` 里新增 `default_backends()`：Windows 上
**只建 DX12 实例**，其它平台仍是 `PRIMARY`。`GRANDEUR_BACKEND=vulkan|dx12|gl|all`
照旧可以覆盖。

## 为什么：Vulkan + DX12 同时建实例要拖两家 ICD 进进程

`PRIMARY` 会同时创建 Vulkan 和 DX12 两个实例 → Vulkan 侧把**所有**厂商的
ICD 都加载进来（本机 NVIDIA + AMD：`nvoglv64.dll` 40.9MB、`amdvlk64.dll`
91.9MB、`nvrtum64.dll` 44.6MB）。而实际只用一块 GPU。

实测空载 RSS（同一台机器，同样的 exe / 场景）：

| 后端 | 稳定后 RSS |
|---|---|
| `PRIMARY`（旧默认） | 152.4 MB |
| `vulkan` + `GRANDEUR_GPU=nvidia` | 123.5 MB |
| **`dx12`（新默认）** | **106.2 MB**（gallery） |

markdown 那个示例（文档 600 节点）DX12 稳定后 164.5 MB，Vulkan 167.4 MB ——
基本持平（它的大头是 `nvgpucomp64.dll` 110MB，DX12 和 Vulkan 都会加载它）。

## 一个反直觉的瞬时尖峰

DX12 的 markdown 示例启动前 6 秒 RSS 211 MB，第 8 秒掉到 164.5 MB ——
驱动分配器释放了延迟映射的代码页。所以**测 RSS 要等 8 秒以上**，否则会得出
「DX12 更费内存」的错结论（第一版就被这个坑了一次）。

## 验证

- `candlec build examples/grandeur/grandeur_gallery.candle` 重编后：
  `grandeur: ready on NVIDIA GeForce RTX 3060 Laptop GPU (Dx12)`，RSS 106.2 MB。
- 截图比对：gallery（左侧导航 + 按钮页）与 Vulkan 版逐像素一致；markdown 的
  标题/上下标 `x² H₂O CO₂ CH₄`/段落排版一致。
- `grandeur_hello` / `grandeur_scroll` / `grandeur_interactive` 那些 exe 是
  旧构建（静态链接的旧默认），重建后同样走 DX12；`candlec build` 重新编一个
  就能验证（本次验证了 gallery + markdown 两个）。


# 34. M4：键控实例复用（`keep<T>`）—— 控件状态终于能挂在实例上

## 问题

Grandeur 每帧重建整棵控件树（`build()` 返回新 Widget，程序 `App.tick(root)`）。
好处是写法接近 React 的函数式：`if (x > 0) { ... }` 里直接 new 控件就行。
代价是**实例字段活不过一帧**：

- `Scroll.offset` 每帧归零 → 所以 `grandeur_scroll.candle` 里要写
  `final class S { static Scroll scroll; }` 把实例塞进 static 字段，再由
  `if (S.scroll == null) { S.scroll = Scroll(); ... }` 手动"缓存"；
- `MdSnapshot`（markdown 排版缓存）只能挂 static；
- `Image.cacheIds`、`Animation` 的补间表同理 —— 一处一处的静态字段。

## 解法：`keep<T>(key, build)`

`pkgs/grandeur/lib/abstraction/keep.candle`：

```candle
class KeepStore {
    static Map<int, Object> items = Map<int, Object>();
    static List<int> touched = [];
    static int count() { ... }
    static void clear() { ... }
}

T keep<T>(int key, T Function() build) {
    if (KeepStore.items.containsKey(key)) {
        Object found = KeepStore.items[key];
        return found assert T;
    }
    T made = build();
    KeepStore.items[key] = made;
    KeepStore.touched.add(key);
    return made;
}
```

第一次同 key 调用走 `build()` 造实例并存表；之后同 key 直接拿回它。
用法：

```candle
Scroll scroller = keep<Scroll>(1, makeScroller);   // 实例字段跨帧保留
```

表里存 `Object`（不开 N 张表），取回来 `assert T` —— 泛型实参对不上会在运行时
抛 `TypeAssertionError` 而不是静默串类型。`build` 用**具名函数**传：lambda
体有多条语句时 Candle 推不出返回类型（已知限制），具名函数的返回类型是写死的。

## 实测（真窗口，`examples/grandeur/grandeur_keep.candle`）

对照实验（`keep` 与「每帧新建」并排）：

| 容器 | 第 3 帧设 offset=300 后 |
|---|---|
| `keep<Scroll>(1, makeScroller)` | 滚到 **row-13**（offset 保住了） |
| `makeScroller()` 每帧新建 | 还是 **row-0**（offset 归零） |

`Probe.built` 一直是 1 —— `build()` 只跑了第一次。截图比对确认：上方
keep 容器显示 row-13..row-21，下方 not kept 容器显示 row-0..row-8。
滚轮也验证过（`grandeur_keep.exe` 上滚 8 次，`[keep] offset=48…384 built=1`）。

## 顺带修的两个编译器 bug（不修就写不出这个 API）

1. **模块导入的泛型函数在 `TypeApply`（`id<Box>(a)`）里没被改名**
   `crates/candle-modules/src/lib.rs`：`Expression::TypeApply` 分支只改了
   `arguments` 里的类型，callee 还是裸 `Name`。`Expression::Name` 分支是故意
   no-op 的（裸名多半是局部），结果单态化器查 `generic_functions["id"]` 时
   找不到 —— 声明侧已经变成 `__candle_m1_id`。报错是
   `candlec: generic monomorphization failed: \`id\` is not generic`。
   修法：在 `TypeApply` 分支里把 `callee` 的 `Name` 按 `visible` 表改名。
   **这是跨模块泛型函数一直坏着的根因**（`keep<Scroll>` 只是第一个踩到的）。

2. **解释器缺 `Map` 的 `containsKey` / `get` / `keys` / `values`**
   `crates/candle-interpreter/src/parts/part_014_evaluate.rs`：
   - `Class.staticMap.containsKey(k)` 没实现（只有 `Class.staticList.*` 和
     `Class.staticAtomic.*`），解释器报 `unknown method \`containsKey\``；
   - 整值 `Value::Map` 的调用分派也没有这组方法。
   两处都补上（`containsKey/get/keys/values/length/isEmpty`），native 与解释器
   现在对 `Map` 方法行为一致。

## 验证

- `keep_probe`：`keep<Box>(1,...)` 两次拿到同一实例（`a == b` → true），
  `keep<Box>(2,...)` 是新实例，改字段后 cache 命中保留 —— 两后端输出一致
  （`11 11 true 33 99 2`）。
- `cargo test --workspace --exclude grandeur` → 179 passed / 0 failed（13 suites）。
- `examples/grandeur/*.candle` 24/24 `candlec check` 通过（含 `grandeur_keep.candle`）。
- 真窗口：`grandeur_keep.exe` 滚轮 8 次 `[keep] offset=… built=1`；
  对照实验截图证明 keep 的 offset 跨帧、不 keep 的归零。

## 还差什么（M4 的后续）——均已做

*以上是 §34 当时的记录；两条都在 §35 / §36 里做完了：*

- ~~真正的 reconcile（keyed diff）~~ → `keepKeyed<T>` 按 key 字符串匹配（§36）；
  `assert` 向下转型也在 §35.1 补上了。
- ~~`keep` 的表只增不减~~ → `KeepStore.endFrame()` 按帧淘汰，`maxIdle=3`（§35.5）。


# 35. M4 收尾：`keepList` 列表复用、`keep` 表淘汰、`assert` 向下转型

§34 留下了三条 "还差什么"，这轮全部做掉了，并且顺带修掉三个挡路的编译器 bug。

## 35.1 `assert` 支持向下转型（checked cast）

之前 `x assert T` 只允许 `Object → T`（`S0064: cannot assert ... as ...` 挡下
其余一切），运行时 `candle_rt_assert_ref` **只比精确 type id**（子类实例断言成
父类都会失败），解释器也只比精确类名。三处都改：

| 层 | 改动 |
|---|---|
| `candle-semantic/parts/part_007_check_expression.rs` | 相关类型（继承链上任意方向）都放行：`is_assignable(target, source) \|\| is_assignable(source, target)`。无关类型仍报 S0064 |
| `candle-runtime/parts/part_012_...rs::candle_rt_assert_ref` | 沿 type registry 的父链走（和 `candle_rt_exception_matches` 一致），命中放进；不命中抛 `TypeAssertionError` |
| `candle-interpreter/parts/part_014_evaluate.rs` | `TypeAssert` 沿 `class.superclass` 走，语义同上 |

这样 `Widget w = button; Button b = w assert Button;` 才能写 —— 列表级复用
（下面）靠它从 `List<Widget>` 里取出具体控件。

## 35.2 子类字段默认值在原生后端恒为 0（**这个 bug 影响所有 Widget 子类**）

`class Sub inherit Base { int b = 2; }` 在原生后端 `b` 读出来是 0，解释器是 2。
根因在 `candle-cir/lower/part_001_constructor_body_method.rs`：

- `field_defaults` 记的是**自己的**字段下标，合并父类字段（`class.fields =
  parent.fields` + `final_index = parent.field_count + index`）时**没有平移**
  → 默认值写到 slot 0（父类第一个字段），自己那个槽仍是 0；
- 合并循环跑 `classes.len()` 次，`default.0 = parent.field_count + default.0`
  会累加多次 → `int b = 2` 落到 **index 19**。

修法：改成按名字反查最终下标（幂等）。`FieldSet { index: 1 }` 才对。

这解释了为什么 `Button` / `Text` / 所有 `inherit Widget` 的控件在原生后端
`width` / `height` / `padding` 这类"有默认值"的字段读出来常常是 0 —— 靠父类
构造器体里显式赋值的那部分才正常。

## 35.3 解释器 `List` / `Map` 是**值语义**（已知限制，未改）

`Value::List(Vec<Value>)` / `Value::Map(Vec<(Value,Value)>)` 不是 `Rc`：

```candle
Map<int, Object> bucket = KeepLists.slots[slot];   // 解释器：副本
bucket[key] = value;                               // 只改了副本
```

native 后端是引用语义（`MapGet` 返回同一个堆对象），解释器这是**老问题**，
但以前很少有人写「取出来再改」。`keepList` 的实现因此**避开嵌套表**，改用
单层 `Map<int, Object>`，key = `slot * 1000000 + index`（两条路在两端都能
写通：`Class.staticMap[k] = v`）。 TODO：把 `List`/`Map` 改成 `Rc<RefCell<..>>`
是更彻底的修法，但那要动整个解释器的 `Value`（见下"未做"）。

## 35.4 `keepList<T>` / `keepAt<T>`（`pkgs/grandeur/lib/abstraction/keep.candle`）

```candle
List<Row> rows = keepList<Row>(1, count, makeRow);
```

- 首次调用：造 `count` 个实例，逐个 `build(i)`（arg 是新序号）；
- `count` 不变：直接拿回那 `count` 个实例，**不调 build**；
- `count` 变大：只在尾部补新的；
- `count` 变小：从表里删掉尾部的实例（前面的保留）；
- 槽位（第一个参数）互不干扰。

**真窗口实测**（`examples/grandeur/grandeur_keplist.candle`，10 行每行一个
`TextField`）：

| 操作 | 结果 |
|---|---|
| 启动 | `rows=10 built=10` |
| 点「+2 rows」 | `rows=12 built=12`（只新建 2 个实例） |
| 在 row-3 输入框键入 `HELLO` | 标题显示 `row3=HELLO` |
| 点「-3 rows (drop tail)」 | `rows=9 built=12`，**`row3=HELLO` 仍在** |

最后一条是关键：行数从 12 变 9，前面所有行（含第 3 行的输入框文字）原样
保留 —— `built` 没变说明没有重建。

## 35.5 `keep` 表按帧淘汰（`KeepStore.endFrame`）

表此前只增不减 —— 动态 key（`rowId`、消息 id）会让表无限涨。现在：

- `keep()` 每次命中都会把 key 记进 `touched`，并清掉 `idle[key]`；
- `App.tick` 末尾调 `KeepStore.endFrame()`：本帧**没被访问**的 key 让
  `idle[key] += 1`；连续 `KeepStore.maxIdle`（默认 3）帧没访问就从表里删；
- 每帧都访问的 key 永远留着（`touched` 里有它就跳过）。

实测：key 1（每帧访问）和 key 2（只访问一次）并存，跑 4 帧 →
`2 2 2 2 1` —— 第 4 帧 key 2 被淘汰，key 1 留存。

## 35.6 顺带：`App.tick` import `keep`

`App` 现在依赖 `keep`（帧末 `endFrame`）。`keep.candle` 无任何 import，
所以没有循环依赖。检查过 `grandeur_gallery` / `grandeur_keep` 均通过。

## 验证

- `cargo test --workspace --exclude grandeur` → 179 passed / 0 failed
- `scripts/test-e2e.ps1` → 77 PASS，EXIT=0
- `examples/grandeur/*.candle` 25/25 check（新增 `grandeur_keplist.candle`）
- 真窗口：详见 §35.4 的表格

## 未做（留给后面）—— 两条都已在后面做掉

- ~~`List` / `Map` 在解释器里是值语义~~ → **§37** 彻底修掉（改 `Rc<RefCell<..>>`）。
- ~~列级 keyed diff~~ → **§36** `keepKeyed<T>`。


# 36. 列级 keyed diff：`keepKeyed<T>`（按 key 匹配，不按位置）

`keepList<T>`（§34/§35）是「**同位置**复用」：位置 3 的永远是位置 3 的实例。
但真实列表里的条目会**移动 / 在头部插入 / 从中间删除** —— 位置一错位，
同位置复用就等于「所有实例都被换掉」。这就是 §35「未做」里最后一条。

## 36.1 API（`pkgs/grandeur/lib/abstraction/keep.candle`）

```candle
List<Widget> rows = keepKeyed<Widget>(1, keys, makeRow);
```

- 每个 `keys[i]` 去槽位 `slot` 的表里找 key 完全相同的旧实例；
- 找到 → 原样拿回来（**位置变了也照样跟着 key 走**）；
- 找不到 → `build(key)` 造新实例（参数是 key 字符串）；
- 表里这一帧**不再出现在 `keys` 里**的旧实例 → 从表里删掉（卸载）。

配套的两个诊断 / 单点入口：
- `T keepKeyAt<T>(int slot, String key, build)` —— 单个 key 的槽位；
- `final class KeepKeys { count() slotCount(slot) slotKeys(slot) clear() }`。

实现：单层 `Map<String, Object>`，表键是 `"<slot>|" + key`（字符串拼接）。
和 `keepList` 一样避开了解释器「嵌套容器是值语义」的问题（§35.3）；`slot`
作前缀保证槽位之间互不干扰。

## 36.2 双后端语义对照（`examples/keyed_reuse.candle`，已进 e2e）

```
init a=100,b=200,c=300      made=3 table=3
same a=100,b=200,c=300      made=3 table=3   identity=true
reordered c=300,a=100,b=200 made=3 table=3   identity=true
inserted new=400,c=300,a=100,b=200  made=4 table=4
removed new=400,a=100,b=200 made=4 table=3   identity=true
slot2 x=500,y=600           made=6 table=5   slot1=3 slot2=2
```

native 与 interpreter 输出**逐字节一致**（各 345 字节）。关键点：
- `reordered`：顺序从 `a,b,c` 变 `c,a,b`，**`made` 仍是 3**，且
  `c[0] == a[2]`（实例跟着 key 走，不是重建）；
- `inserted`：只新建 1 个（`made` 3→4），其他三个是旧实例；
- `removed`：表从 4 条降到 3 条（卸载生效），剩余实例仍是原来的。

## 36.3 真窗口验证（`examples/grandeur/grandeur_keyed.candle`）

4 行，每行一个 `TextField`；窗口顶部实时显示 `order=...` 与
`cells=key:文字|...`，底部三个按钮：`reverse order` / `insert first` / `drop first`。

| 操作 | 截图证据 |
|---|---|
| 启动 | `order=alpha,beta,gamma,delta built=4`，`cells=alpha:\|beta:\|gamma:\|delta:` |
| 在 beta 行键入 `BETA-TEXT` | `cells=alpha:\|beta:BETA-TEXT\|gamma:\|delta:` |
| 点 reverse order | `order=delta,gamma,beta,alpha`，**`built=4` 不变**，`beta` 行（现第 3 行）里仍是 `BETA-TEXT`，`cells=delta:\|gamma:\|beta:BETA-TEXT\|alpha:` |
| 点 insert first | `order=k1,delta,gamma,beta,alpha`，**`built=5`**（只新建 1 个），`BETA-TEXT` 仍在 beta 行 |
| 点 drop first | `order=delta,gamma,beta,alpha`，**`built=5` 不变**，`BETA-TEXT` 仍在，表从 5 降到 4 |

（截图 `.toolshell/tmp/keyed1..5.png`。）

## 36.4 验证

- `examples/keyed_reuse.candle`：双后端逐字节一致，已进 `scripts/test-e2e.ps1`
- `examples/grandeur/*.candle` **26/26** `candlec check` 通过（新增 `grandeur_keyed.candle`）
- `cargo test --workspace --exclude grandeur` → 无失败
- `scripts/test-e2e.ps1` → `All Candle native differential tests passed`，EXIT=0

## 36.5 与 `keepList` / `keep` 的分工

| API | 粒度 | 什么时候用 |
|---|---|---|
| `keep<T>(key, build)` | 单个实例 | 整个控件（一个滚动容器、一个面板） |
| `keepList<T>(slot, count, build(i))` | 同位置 | 行数会变、但**顺序不重排**（末尾增删） |
| `keepKeyed<T>(slot, keys, build(key))` | 按 key | 会**重排 / 头部插入 / 中间删除**（聊天记录、todo 列表） |

## 36.6 仍未做

- **通用 reconcile 引擎**（把新树和旧树整体 diff、只 patch 变化字段）没做。
  `keepKeyed` 是「把 keyed 列表这一层显式交给调用方」，不是自动 diff ——
  因为 Candle 没有字段反射（不能遍历一个类的字段），自动 diff 需要给
  `Widget` 加一套「哪些字段参与比较」的声明或生成代码。
- ~~`List` / `Map` 在解释器里仍是值语义~~ → **§37** 已修（`Rc<RefCell<..>>`）。


# 37. 解释器容器改成引用语义（`List` / `Map` / `Set` = `Rc<RefCell<..>>`）

§35.3 / §36.6 里挂了几轮的老问题这轮彻底修掉了。

## 37.1 问题

`crates/candle-interpreter/src/parts/part_004_value.rs` 里：

```rust
List(Vec<Value>),
Map(Vec<(Value, Value)>),
Set(Vec<Value>),
```

`Vec` 是**值**：`Map bucket = slots[slot];` 在解释器里拿到的是**副本**，
`bucket[k] = v` 只改副本。native 后端是引用语义（`MapGet` 交回同一个堆对象），
于是同一段 Candle 代码在两个后端行为相反：

```
native:   false / true  ...   （别名看到写入）
interp:   true  / false ...   （写丢了）
```

以前很少有人写「取出来再改」，所以一直没暴露；`keepList`（§35）第一次踩到，
当时是用「单层 Map + 复合 key」绕过去的。这次把它正面修掉。

## 37.2 改动

| 位置 | 改动 |
|---|---|
| `part_004_value.rs` | `List(Rc<RefCell<Vec<Value>>>)`、`Set(Rc<RefCell<Vec<Value>>>)`、`Map(Rc<RefCell<Vec<(Value, Value)>>>)`；加三个构造助手 `Value::list / set / map` |
| 全部 6 个 part（`012/014/015/016/018/019`） | 构造改 `Value::list(..)`；读写改 `.borrow() / .borrow_mut()`；`iterator` 取快照 `values.borrow().clone()`；`for..in` 取 `values.borrow().clone()` |
| `part_006_fmt.rs`（Display） | `write!("{:?}", values.borrow())` |
| `part_016_decode_interpreter_text.rs::values_equal` | **容器比较改 `Rc::ptr_eq`** —— 原来派生 `PartialEq` 会做内容比较，导致解释器说 `[1,2] == [1,2]` 是 true，而 native 是 false（指针比较） |

`contains` / `Map` 的 key 比较也跟着统一：`values_equal` 里 int/double 仍按
数值比、容器按指针比，所以 `List<List<int>>.contains` 和 native 一致。

## 37.3 验证（`examples/container_reference.candle`，已进 e2e）

11 项断言，双后端**逐字节一致**：

| # | 场景 | 期望 |
|---|---|---|
| 1 | `Map bucket = Reg.slots[7]; bucket[1] = Box(11);` | 原处 `containsKey(1)==true`、`length==1` |
| 2 | `List b = a; b.add(4);` | `a.length==4` |
| 3 | `Map n = m; n["y"]=2;` | `m.length==2`、`m.containsKey("y")` |
| 4 | `List d = c; d[0]=70;` | `c[0]==70` |
| 5 | `addOne(a)`（函数里 push） | 调用方 `a.length==5` |
| 6 | `List<List<int>>` 里存 `line` 再 `line.add(3)` | `grid[0].length==3` |
| 7 | `List<Map<int,int>>` 里存 `row` 再 `row[5]=50` | `rows[0][5]==50` |
| 8 | `[1,2] == [1,2]` / `p == p` | `false` / `true`（身份，不是内容） |
| 9 | `nested.contains(p)` / `contains([1,2])` | `true` / `false`（身份） |
| 10 | `Map` 的 String key | `containsKey("alpha")==true`、`containsKey("be"+"ta")==false` |

`examples/keyed_reuse.candle`（§36 的 keyed diff 对照）与
`examples/grandeur/grandeur_keyed.candle` 也仍然通过 —— 意味着 `keepList` /
`keepKeyed` 现在**不再需要**「单层 Map 复合 key」那种绕法（但保留着，它本身也是对的）。

## 37.4 验证

- `cargo test --workspace --exclude grandeur` → **179 passed / 0 failed**
- `scripts/test-e2e.ps1` → **79 PASS**，`All Candle native differential tests passed`，EXIT=0
  （新增 `examples/container_reference.candle`）
- `examples/grandeur/*.candle` **26/26** check
- 关键的双后端一致性：`examples/container_reference.candle` 两端输出逐字节相同
  （`true 1 4 2 true 70 5 3 50 false true true false true false 1`）


# 38. 四项小补齐（不改架构）

## 38.1 等宽字体占位

`FontFamily.Mono = 1` 已定义（日志 / 代码块 / JSON 框 / token 计数要用），**但
字号传参的 FFI 还没有 family 通道** —— `grandeur_text` / `grandeur_measure` 的
签名只有 `(text, x, y, size, bold, color)`。接等宽要加一个 `family` 参数（或把
`bold` 扩成位掩码），属于下一轮。

## 38.2 `TextField.withPassword()`（密码框）

```candle
TextField secret = TextField();
secret.withPassword().withText("secret-123");   // 画 ***；textValue() 仍是原文
```

- 存的**原文**不变（`textValue()` 返回原文），只是 `displayText()` 返回同长度
  的 `*` 串，`paint` 画它；
- 插入点 / 选区 / 水平滚动全部按 `displayText()` 量宽（`caretXAt`、`caretFromX`、
  `scrollX`、`grandeur_caret_step` 三处）—— 否则中文打进密码框后宽度变了，高亮
  条会错位。

## 38.3 `Skeleton`（骨架屏，`skeleton.candle`）

```candle
right.add(Skeleton.text(3));              // 3 条文字骨架（最后一条短一点）
right.add(Skeleton.block(180.0, 60.0));   // 单个块（头像 / 卡片 / 图表）
Skeleton.still()                           // 关掉扫光（静态占位，省一次重绘）
```

占住布局（内容到了不会跳一截）；扫光用 `grandeur_clock_ms()` 算相位（不走
`Anim` 补间表）；`animate` 时每帧 `grandeur_request_redraw()`。

## 38.4 `Splitter`（可拖拽分隔条，`splitter.candle`）

```candle
Splitter sp = Splitter();
sp.vertical = true;            // 竖条（左右分）；false = 横条（上下分）
sp.size = 240.0;               // 左/上那块当前尺寸
sp.total = 720.0;              // 总长（用于夹 min/max）
sp.minLeft = 120.0; sp.minRight = 200.0;
sp.onDragTo(onSplit);          // 拖到新尺寸时回调
```

`handlesClick = true`（6px 热区可抓）；`onClick` 记起点尺寸；`onDrag` 读
`Interaction.pointerX/Y` 算增量并夹在 `[minLeft, total-minRight]`。
**真窗口实测**：从 x=240 拖到 483 → 左栏确实变宽（`split=240 → 483`）。

## 38.5 `SortableList`（拖拽重排列表，`sortablelist.candle`）

继承 `ListView`（虚拟化 / 滚动 / 裁剪现成的）。拖拽状态放**静态** `SortDrag`
表（`Map<int,int>` 按列表 id 存）—— 控件树每帧重建，`this.dragFrom` 活不过一帧。

```candle
SortableList list = SortableList();
list.count = items.length; list.rowHeight = 30.0; list.height = 160.0;
list.onReorder(onReorder);    // void Function(int from, int to)
```

**顺带修掉的 bug**：`App.feed` 的点击判定要求「按下 → 松开仍在同一控件」，而
拖拽时指针会离开列表 → `onClick` 永远等不到 → 拖拽永远不触发。给 `Widget` 新增
`void onPress() {}` 钩子，`App.feed` 在**按下那一帧**调它；`SortableList.onPress`
记源行、`onDrag` 算目标行、`onRelease` 提交 `onReorder(from, to)`（向下挪 `to-1`）。
拖动中在目标位置画 2px 强调色插入线。

**真窗口实测**：alpha(0) 拖到 gamma 下面 → `[reorder] from=0 to=2 ->
beta,gamma,alpha,delta`。

## 38.6 回归

- `examples/grandeur/*.candle` 全部 check 通过
- 本轮只改 Candle 层（`app.candle` / `widget.candle` + 三个新控件 + `theme.candle`
  的 `FontFamily` + `paint.candle` 滚条回退），未动 Rust 引擎


# 39. 新增基础控件（按 RemindAI 的 UI 代码反查缺口）

按 RemindAI V2.0 的 `src/ui/` 反查 Grandeur 缺什么（不是抄它的主题 —— 上一轮误把
它的三套 `Palette` 搬进来了，**已删**：Grandeur 只保留自己的 dark / light 两套）。

## 39.1 Rust 侧两个新原语

| FFI | 作用 |
|---|---|
| `grandeur_image_rect(id, sx, sy, sw, sh, x, y, w, h, radius, tint)` | 画纹理的**子矩形**（像素坐标 → uv）。精灵图（桌宠 11 列 × 53 行、每格 32×32）/ 图集 / 裁剪显示。纹理只上传一次，换 `sx/sy` 换画面。`ImageQuad::new_uv` + `image::texture_size(id)` 提供尺寸 |
| `grandeur_line(x1, y1, x2, y2, width, color)` | 一条**圆头线段**（胶囊）：SDF 只有圆角矩形，线用「旋转的细长圆角矩形 + 圆角 = 半宽」实现。自由绘制 / 画笔 / 箭头杆 / 折线 / 连接线。**注意 rect 是左上角 + 尺寸**，所以要先算 `cx - len/2` 再 `with_xform(cx, cy, angle, 1.0)` |

## 39.2 Candle 侧五个新控件

| 文件 | 说明 |
|---|---|
| `imageviewer.candle` | `ImageViewer`：图片缩放 + 平移。`withSource(path)` 载图、`fit()` 等比铺满、`reset()` 1:1、`zoomAt(px, py, factor)` **绕指针缩放**、滚轮 `onWheel`、拖动 `onPress`/`onDrag` 平移、`viewCallback` |
| `drawcanvas.candle` | `DrawCanvas(List<Stroke>)` + `Stroke` + `DrawTool{Pen,Line,Rect,Arrow}`：自由绘制。点在调用方的 `List<Stroke>` 里（控件树每帧重建，画布自己存不住）；`undoStroke` / `redoStroke` 是真函数。箭头头部用泰勒展开的 sin/cos/atan2（Candle 无内建三角） |
| `colorswatches.candle` | `ColorSwatches(List<int>)`：一排可选中的色块（截图编辑器 8 色板 / accent 取色），`onPick(index)`、`withSelected(i)` |
| `kbd.candle` | `Kbd(List<String>)` / `Kbd.combo("Ctrl+Shift+K")`：快捷键提示键帽 |
| `emptystate.candle` | `EmptyState.empty(title, hint).action(label, cb).withGlyph(ch)`：空状态占位 |

## 39.3 两个新真 bug（都是这次踩出来的）

1. **`grandeur_line` 的矩形锚点**：`Instance.rect` 是**左上角 + 尺寸**（shader 里
   `center = rect.xy + rect.zw*0.5`），第一版把中心当左上角传 → 线段整体偏移半长
   （截图里方框跑到了别处）。改成 `cx - len*0.5, cy - w*0.5`。
2. **`Widget` 缺 `onPress` 钩子**（上一轮 §38 已修）：`App.feed` 的点击判定要求
   「按下 → 松开仍在同一控件」，拖拽时指针离开控件 → `onClick` 永远等不到。

## 39.4 验证 + 修掉的一个大 bug

`examples/grandeur/grandeur_canvas.candle` 真窗口验证：
- 线段：方框 4 条 + 对角线，位置正确（修锚点之后）；
- ImageViewer：sprite 整图显示出来了；
- sprite 行 **4 格都在**（红/绿/蓝/黄）；
- 色板 / Kbd / EmptyState：都正常。

### 39.4.1 「多批画图，前面那批消失」—— `ImageSystem` 缺 cursor

**症状**：sprite 那一行第一个 `SpriteCell` 画不出来，其它三格正常；探针里 4 格
全对（探针里只有一批 image），示例里多了 `ImageViewer`（也画 `grandeur_image`）
之后就少一格。

**根因**（`pkgs/grandeur/src/engine/image.rs::draw`）：没有 `text.rs` 那套
`glyph_cursor` —— 每个 batch 都
`queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(quads))`，
**从偏移 0 开始写**。`write_buffer` 是在录制阶段排队的，一帧里所有批次都写到
同一个偏移 → 后面的把前面的实例数据整段覆盖。

复现链条：`grandeur_image_rect`（sprite 行，batch A）→ `ImageViewer`（`grandeur_image`，
batch B）→ B 的 `write_buffer` 覆盖了 A 的数据。A 的 `pass.draw(range)` 用的还
是它自己那段 instance range，但那里的数据已经是 B 的 quad → 画成错位/消失。
`text.rs` 早就有 `glyph_cursor` + `begin_frame()`，`image.rs` 没跟上。

**修法**：
| 位置 | 改动 |
|---|---|
| `image.rs::ImageSystem` | 加 `quad_cursor: usize` |
| `image.rs::draw` | `let start_quad = self.quad_cursor;` 写入偏移 = `start_quad * sizeof(ImageQuad)`；buffer 不够时按 `start_quad + quads.len()` 扩容；`pass.draw` 的范围加 `start_quad`；末尾 `self.quad_cursor = needed` |
| `image.rs::begin_frame` | 新增，`quad_cursor = 0` |
| `gfx.rs::paint` | 在 `text_renderer.begin_frame()` 旁边加 `self.images.begin_frame()` |

**验证**：重编 `grandeur_canvas.exe` → 4 格全在（截图 cv13）；`cargo test -p
grandeur --features standalone` 14 passed；`cargo test --workspace --exclude grandeur`
0 failed；`scripts/test-e2e.ps1` → `All Candle native differential tests passed`。

这条 bug 的影响面比 sprite 大得多：**任何一帧里出现 2 个以上画图片的批次**
（多个 Image 控件分处不同 clip、ImageViewer + 缩略图、列表里带缩略图…）
都会丢。修完之后 ImageViewer 和 SpriteCell 才能共存。

## 39.5 任务管理器图标（补回丢掉的 `grandeur.rc`）

用户反馈「任务管理器没有图标」。`pkgs/grandeur/assets/grandeur.rc` 这个文件
**根本不存在**（build.rs 和 candle-toolchain 都引用它，但磁盘上没有），所以：

- `Toolchain::grandeur_icon_resource()` 的 `if !source.exists() { return None; }` 直接返回 None
- exe 里**没有任何图标资源**
- 资源管理器还能显示图标（自己扫图标资源 / 走 fallback）
- **任务管理器只认标准的 `RT_GROUP_ICON`（资源 id 1）** → 空白

修法：写回 `grandeur.rc`：
```
1 ICON "grandeur.ico"        // 6 档 16/32/48/64/128/256，id 固定 1
1 VERSIONINFO ...            // 给「详细信息」可读的名字/描述
```
纯字面量（不 `#include <windows.h>`，llvm-rc 的头文件搜索路径不一定配好），
llvm-rc / windres 都能编。之前这个 `.rc` 从未被 git 跟踪（`pkgs/` 在
`.gitignore` 里），这次 `git add -f` 进去了。

**验证**：
- `llvm-rc` 编译成功（109456 字节）
- `llvm-readobj --coff-resources grandeur_hello.exe` → `ICON (ID 3)` 6 条、
  `GROUP_ICON (ID 14)` **ID 1**、`VERSIONINFO (ID 16)` ID 1
- `Icon.ExtractAssociatedIcon` → 32×32、628/1024 非透明像素（Grandeur logo）


# 40. 等宽字体 + md 公式分式 + 滚动条被内容吃掉

## 40.1 等宽字体（`FontFamily.Mono` 真接进文本管线）

`theme.candle` 的 `FontFamily.Mono` 一直只是个 token，`grandeur_text` /
`grandeur_measure` 的 FFI 里**没有字族通道** —— 代码块、日志、JSON 框还是比例
字体，一列数字对不齐。

改动：
| 位置 | 做的事 |
|---|---|
| `text.rs::TextSystem` | 加 `mono` / `mono_bold` 字面；`face_for(weight, kind, family)`、`face(weight, family)` 带 family（0 = Sans、1 = Mono） |
| `text.rs::shape_family` | `shape` 的带 family 版本；独立的 `shape_cache_mono` 缓存（避免 key 维度爆） |
| `text.rs::layout_quads_family` / `measure_family` / `caret_*_family` | 同上 |
| `text.rs::glyph_quad` | 图集缓存 key 由 `size*3 + kind` 改成 `size*6 + kind*2 + family`（3 种字面 × 2 种字族） |
| `ffi.rs::Command::Text` | 加 `family: u8` |
| `ffi.rs::grandeur_text` / `grandeur_measure` | 末尾加 `family: i64` 参数 |
| `ffi.rs::MEASURED` 缓存 | key 从 `(text, size, bold)` 改成 `(text, size, bold, is_mono)` —— **不带 family 的话 mono 会直接命中 sans 的宽度**（先是这么踩的：实测 i/W 在两个字族下宽度完全相同） |
| `paint.candle` | 新增 `measureTextFamily(...)` / `paintTextFamily(...)`；原来的 `measureText` / `paintText` 转调（family = Sans） |
| `text.candle` | `Text.family` 字段 + `monospace()` 链式方法 |
| `md_render_paint.candle::codeBlock` | 代码块改用 `FontFamily.Mono`（`md_wrap` 的折行 / 表格仍是比例 —— 那两处本来就该是正文） |

字面候选（按序找第一个存在的）：`consola.ttf` → `CascadiaMono.ttf` →
`lucon.ttf` → `DejaVuSansMono.ttf` → `cour.ttf`；粗体 `consolab.ttf` →
`CascadiaMono.ttf` → `courbd.ttf`中（Windows 10 自带 Consolas 常规 + 粗体，够用）。

**实测**（`examples/grandeur/grandeur_mono.candle` 真窗口）：
```
[font] sans i=3.148437 W=12.143066     ← 比例字体，i 和 W 差近 4 倍
[font] mono i=7.14746  W=7.14746       ← 等宽，完全一样
[font] OK mono is fixed-width
```
数字表格 `1/10/100`、`alpha/beta/gamma`、`0.001/12.345/123.456` 三列对齐。

## 40.2 Markdown 的 `\frac` 分式：上下两层 + 分数线

**之前**：`\frac{a}{b}` 被 `md_latex` 压成一行 `a/b`（注释里写的“分式写成 a/b”）。
**现在**：真画成上下两层。

实现要点（踩了三个语法坎）：
1. **标记用控制字符**（`\x01` 分子 `\x02` 分母 `\x03`），放在 `md_types.candle`
   的 `MdFrac` 里（`Open` / `Mid` / `Close` + `indexOfMark`）。
   - Candle 的**字符串字面量不支持 `\uXXXX`**：`"\u0001"` 实际是 6 个字符
     （`\`、`u`、`0`、`0`、`0`、`1`）—— 实测 `len=7`（"a" + 6 + "b"）。
   - `chr(1)` 的类型是 **char**，和 `text.substring(...)` 的 String 不能比
     （`S0022: cannot compare String with char`），也不能赋给 String
     （`S0043: expected String, found char`）。
   - 可靠办法：**源码里直接写控制字符**（Python 写 `\x01` 进 .candle 文件），
     编译 OK（`check` 通过、能产出 exe）。
2. **`md_latex.lastPiece`** 改成 `MdFrac.Open + numerator + MdFrac.Mid + denominator + MdFrac.Close`。
3. **渲染层**（`md_render_paint.candle::mathLine`）：
   - 一条**数学轴**（math axis）：普通文字片段的基线、分数线、分子底、分母顶都对着它
     —— 这样 `f(x)=` 和分式在同一行上（第一版是用 `y + size*0.5` 硬凑，没对齐）；
   - 分子字号 `size * 0.82`，底部在 `axis - 2`；
   - 分数线 1px，宽 = max(分子宽, 分母宽) + 4；
   - 分母顶部在 `axis + 2`；
   - 返回行高（和 `md_render_blocks.mathRowHeight` 一致，否则盒子会把分式压扁）。

**行高**（`md_render_blocks`）：`placeMath` 以前按「行数 × 单行高」算高度 →
分式被挤在 20px 里。改成逐行累加 `mathRowHeight(line.text, 14)`：含 `\frac`
的行是 `subRow * 2 + 6`。`mathRowHeight` 放在 `md_render_blocks`（不在 paint 里）
—— `md_render_blocks` 不能 import `md_render_paint`（模块环）。

**顺带补的上下标字母**：`mapScript` 的下标表原来只有数字 + `+ - = ( )`，没有
字母 → `∑_{i=1}` 里的 `i` 映射失败 → 整串退化成 `∑_{i=1}` 原样 LaTeX。
补上 Unicode 有的那些下标字母（`i j k l m n o p r s t u v x`）。
另外 `script()` 换不全时不再输出裸 `^`/`_`，改成 `^(...)` / `_(...)`。

**实测**（`.toolshell/tmp/formula.md`，`MD_PATH` 指过去）：`f(x)=\frac{x^2+1}{\sqrt{x^2+4}}`
画成 `f(x)=` + 分式（分子 `x²+1`、分数线、分母 `√(x²+4)`）；`J = -D\frac{\partial C}{\partial x}`
同样。

## 40.3 滚动条拖不动（内容子控件吃掉了命中）

**症状**（用户反馈）：markdown 渲染界面的滚动条拖不动。

**根因**：`MdView` 设了 `handlesClick = true`（为了能点链接），而且它作为 `Scroll`
的唯一子节点**铺满整个视口**。`Widget.hitInteractive` 是「后画的（= 更深的）子控件
先试」，于是点在滚动条上的那一下永远命中 `MdView` —— `Scroll.onClick` /
`onDrag` 一次都没被调到。滚动条画出来了、看着能拖，实际点不到。

**修法**：给 `Widget` 加 `grabArea(px, py)` 钩子（默认 false），`hitInteractive`
在 `contains` 之后、遍历子节点**之前**先问一次：
```candle
if (this.grabArea(px, py) && this.interactive()) {
    return this;
}
```
`Scroll` 覆盖它：纵向 = 右侧 8px 宽那条（且 `thumbHeight() > 0`）；横向 = 底部 10px。
`Splitter` 这类自带抓手的控件也可以这么覆盖。

**实测**：真窗口里点滚动条轨道 → `scroll_offset.txt` 从 0 跳到
`4053.3`（第一下）、`7945.1`（第二下，滚到底）；截图确认画面滚到了代码块
（`"Calculate gas permeability."` 用等宽字体显示）。
修之前同样操作 offset 纹丝不动。

## 40.4 回归

- `examples/grandeur/*.candle` 全部 check 通过（28 个）
- `cargo test -p grandeur --features standalone` → **14 passed**
- `cargo test --workspace --exclude grandeur` → **179 passed / 0 failed**
- `scripts/test-e2e.ps1` → `All Candle native differential tests passed`


# 41. Markdown 公式二维排版（MdMath）+ 数学字体 + 滚动条拖动根因

用户反馈三件事：① 公式的「分式没有上下层」等 —— 其实上一轮只做了 `\frac`
的特例；② demo 丑，怀疑和公式字体有关；③ 滚动条鼠标不是抓取图标、且拖不动。

## 41.1 为什么上一轮「分式上下两层」还是丑

上一轮只把 `\frac` 那个特例画成两层（`md_render_paint.mathLine` 扫控制字符），
`\sqrt` / `\sum` / 上下标 / 矩阵 / `cases` / `aligned` 全是**一维字符串**（Unicode
上下标 + `√(...)`）—— 所以「只有分式对，别的都不对」。而且用的是正文比例字体
（segoeui），变量不是斜体、运算符不是正体，出来就是「中文排版里混进的拉丁字母」。

## 41.2 新模块 `md_math.candle`：KaTeX 式的盒子模型

照 KaTeX / TeX 的**盒子（box）**建模：每个盒子有 **`w` 宽 / `h` 基线以上 / `d`
基线以下** 三个量。一行公式 = 若干盒子横向拼接；分式、根号、上下标、大算子各自
决定子盒子抬多高、压多深。这正是「两维」的本质：一维字符串装不下上下层。

| 盒子 | 语义 | 布局要点 |
|---|---|---|
| `KText` | 一段文字 | `w = measureText`（**真实 shaping**），`h/d = 字体真实 ascent/descent` |
| `KRow` | 横向拼接 | 累加 w，h/d 取 max |
| `KFrac` | `parts=[分子, 分母]` | **数学轴** `axis = 0.25em`：分数线在 `base - axis`；分子底在轴上 `clearance = 0.12em`，分母顶在轴下同距；两者水平居中；分子分母缩到 `0.86em` |
| `KSqrt` | `parts=[body, 指数?]` | 钩宽 `0.62em`（`gap`）、指数占左宽（`axis`）；`h = body.h + 0.22em`、顶部多一条盖子（1px 横线） |
| `KSup` / `KSub` / `KSubSup` | 上下标 | 上移 `max(0.42em, base.h - 0.28em)`；下压 `max(0.24em, base.d + 0.35em)`；脚本字号 `0.72em`（二级 `0.62em`） |
| `KBigOp` | `∑ ∏ ∫ ∮ lim` | 字号 `1.55em`（`lim` 用 `1.05em`）；**上下限居中在正上/正下方**（不是右肩）；`parts = [上, 下]` 可缺 |
| `KMatrix` | 矩阵 / cases / aligned | 按列宽对齐（`cols`），行间留 `0.3em`；`[]` / `()` / `|` 围栏（`gap` 存种类） |
| `KSpace` | `\,` `\;` `\quad` | 只占 `w` |

解析：递归下降（`parseRow` → `parseAtom` / `parseCommand` → `parseRow`），
状态放静态字段（`src` / `pos`），`MaxDepth = 12` 防栈溢。支持：`\frac`、`\sqrt`、
`\sqrt[n]`、`\sum/\prod/\int/\oint/\lim`、`\begin{bmatrix|pmatrix|vmatrix|cases|aligned\end{}`、
`\text`、`\mathrm`、`\mathbf`（忽略修饰）、`\ce`（走 `MdLatex.chemistry`）、
`\left / \right / \middle`、`\quad/\qquad/\,/\;/\!`、`&` 列分隔、`\\` 行分隔、
`\tag{}`（忽略）、希腊字母 / 常见符号（`MdLatex.symbolOf`）。

**布局与绘制分层**：`md_math` 只做解析+布局（纯数据）；绘制在
`md_render_paint.mathBox`（基线对齐，`(x, base)` 是每个盒子的原点）。
这样排版可以在无图形系统时跑（探针/测试）。

## 41.3 基线对齐：新增 3 个 FFI

数学排版必须**按基线**摆，不能按「行盒顶部」——否则每个位置都得自己减 ascent。

| FFI | 作用 |
|---|---|
| `grandeur_text_baseline(text, x, baseline, size, bold, color, family)` | `y = baseline - ascent` 后入队 `Command::Text` |
| `grandeur_text_ascent(size, bold, family)` | 字体真实 ascent（segoeui 是 **1.079 em**，以前用 `size * 1.0` 粗估） |
| `grandeur_text_descent(size, bold, family)` | 同上，基线以下 |

Candle 侧：`paintTextBaselineFamily` / `textAscentFamily` / `textDescentFamily`
（`paint.candle`），`md_math` 的文本盒子 `w/h/d` 全用它们。

## 41.4 数学字体：Cambria Math（`FontFamily.Math = 2`）

`cambria.ttc` 有 **两个 face**：face 0 = Cambria（正文）、**face 1 = Cambria Math**。
`text.rs` 加 `math: Option<Face>`，加载时按 `find_font` 顺序挑：

```
STIXTwoMath-Regular.otf → latinmodern-math.otf → cambria.ttc（index 1）
```

`face(weight, family)` 里 `family == 2` 直接返回 math（Cambria Math 只有
regular 一个 weight）；`glyph_quad` 的图集缓存 key 从 `size*6 + kind*2 + family`
改成 **`size*9 + kind*3 + family`**（3 字面 × 3 字族）；`shape_cache_math`
单独一张 shaping 缓存。`ffi.rs` 里 5 处 `family` 参数映射成 0/1/2。

实测：变量 `x` 是**真斜体**、运算符正体、`∫ ∑ ∂ √ ≠` 粗细一致。

## 41.5 根号的形状

第一版是 3 段折线从左上起笔（看着像一条斜线）。改成 TeX 的标准形状：

```
    ⌐── 短横（顶）
     ╲
      ╲ ← 长斜线
  ───┘ ← 底部「脚」
```

`mathRoot`：左上短横（`topY + 0.42h`，长 0.2w）→ 下折到 `(0.42w, bottomY)` →
长斜线到 `(w, topY)`；盖子（1px 横线）从 `0.9w` 到右边界。

## 41.6 `placeMath` 用盒子树的高度

`md_render_blocks.placeMath` 不再走 `MdWrap.wrap` + 行数×行高，直接
`box.mathRow.add(MdMath.parse(text, MdStyle.Base))`，
`box.height = mathRow[0].h + mathRow[0].d + 14`（留白）。
`md_render_blocks.mathRowHeight` 和 `MdFrac` 类都删掉了（已无人引用）。
`md_latex` 的 `\frac` 回到可读的一维 `a/b`（行内公式 / `plainText` / 选区用它）。

## 41.7 滚动条拖不动 —— 根因是 `onClick` 要等松手

用户反馈「滚动条拖不动」。已定位过一半（上一轮）：`MdView` 设了
`handlesClick = true` 且铺满视口，点滚动条被它抢走 —— 已加 `grabArea` 钩子
（`Widget` 默认 false，`Scroll` 覆盖成右侧 8px 轨道）。

**但还不止**：**拖动**那一刻 `draggingThumb` 是 false。

`Scroll.onClick` 里才 `this.draggingThumb = true`，而 `onClick` 要
「按下 → 松开仍在同一控件」才触发 —— 那是**松手之后**。所以按住拖动时
`onDrag` 一看 `!draggingThumb` 就 `return`，offset 纹丝不动。
（点「轨道空白」能跳，是因为那条路径不依赖 draggingThumb。）

修法：**按下就判定** —— 新增 `Scroll.onPress()`（`Widget.onPress` 钩子是
按下那一帧就调的，见 `App.feed`）：

```
按在滑块上 → draggingThumb = true, dragGrab = py - thumbTop
按在轨道空白 → 直接 setOffset(progress * maxOffset)
```

`onDrag` 同时支持横向（`thumbWidth` / `thumbProgressX` / `setOffsetX` 三个
新助手，与 `paintScrollbarHorizontal` 的算法一致）。

**实测**（真窗口，PowerShell `SetCursorPos` + `mouse_event` 造按住拖动）：
先点轨道顶部归零 → offset=0；按在滑块上（y=96）→ `dragging=F`；
拖到 12 步 × 12px 后：

```
step 1: offset=0.0       dragging=F
step 2: offset=867.6     dragging=T
step 5: offset=2168.9    dragging=T
step 12: offset=5205.4   dragging=T
```

`onDrag` 的日志 `draggingThumb=T pointerY=240 dragGrab=12.15 ...` 也印证了。
修之前：点轨道能跳（3908），但按住拖 offset 一直不动。

## 41.8 鼠标光标：系统原生 + 盘上轨道显示抓取手形

用户要求「鼠标光标的句柄变化按照系统原生（既要自绘大部分 UI，也保留系统原生）」。

- 引擎侧：`apply_cursor` 的映射从 6 个名字扩到 **34 个**（winit `CursorIcon`，
  Windows 上每个都映射到 `LoadCursorW(OCR_*)` 的标准光标 —— 高对比度 / 深色 /
  指针大小都跟系统一致）。包括 `text / pointer / crosshair / grab / grabbing /
  move / wait / progress / help / not-allowed / context-menu / cell /
  vertical-text / alias / copy / all-scroll / zoom-in / zoom-out /
  n/e/s/w/ne/nw/se/sw-resize / ns-resize / ew-resize / nesw-resize /
  nwse-resize / col-resize / row-resize`。
- `Cursor` 类补 `grabbing / move / wait / notAllowed / resizeVertical /
  resizeHorizontal / hand`。
- `Scroll.paintChildren` 里：指针落在轨道上（纵向右侧 8px / 横向底部 10px）
  → `Cursor.grab()`；拖动中 → `Cursor.grabbing()`。
- 实测（`GetCursorInfo` 读系统光标句柄）：轨道上 **65557**、内容区（MdView）
  **65541** —— 不同，说明 `set_cursor` 真的生效了。

> 老引擎里 `CursorIcon::Hand` 不存在（winit 叫 `Pointer`），第一版加了
> `Some("hand") => CursorIcon::Hand` 编不过（`E0599`），已删。

## 41.9 回归

- `examples/grandeur/*.candle` 28 个 check 全部通过
- `cargo test -p grandeur --features standalone` → 14 passed
- `cargo test --workspace --exclude grandeur` → 0 failed
- `scripts/test-e2e.ps1` → `All Candle native differential tests passed`

## 41.10 收尾三项（已做完）

### 41.10.1 display style（`$$...$$`）的大算子

`MdMath` 加了静态开关 `display`（`parseDisplay` 置位、`parse` 清掉）。`showMath`
（`placeMath`）走 `parseDisplay`，行内仍走 `parse`。

- 大算子字号：**display 2.0em**（行内 1.55em）；`lim` 两种都是 1.05em
- 上下限字号：display **0.85**（行内 0.72）—— `scriptScale` 读 `display`
- `\sum_{i=1}^{n}` 在 `$$` 里是「n 正上方、i=1 正下方」，且 ∑ 明显更大

实测：`display w=... h=...` 比 `inline` 高出约 30%，截图里 ∑ 是 2em。

### 41.10.2 `\left ... \right` 可伸缩括号（新盒子 `KDelim`）

之前 `\left(` / `\right)` 被当成普通字符，括号只有字号大小 ——
`\left( \frac{a}{b} \right)` 里括号比内容矮一大半。

新盒子 `KDelim`（`kind = 8`，之前空着）：`parts = [body, 右定界符]`，`text` 是左定界符。

**布局**（`layout` 的 KDelim 分支）：
- `delimSize`：内容高 `h+d` ≤ `1.15em` 时就是 `size`，否则 `height * 1.05`
  （TeX 是选尺寸档 `\big \Big \bigg`；这里用连续字号，观感等价、实现简单）
- 垂直居中：`axis = -(body.h - body.d)/2 + delimSize * 0.24`
  （`(` 的视觉中心在基线以上 ~0.24em）
- 左右宽度放 `cols`（`cols[0]` / `cols[1]`）；`box.w = leftW + body.w + rightW`

**解析**：
- `\left<ch>` → `readDelim` 读定界符；`findRight`（跟踪嵌套 `\left`）找配对的 `\right`；
  找到就 `parseRow` 出 body，`pos = rightAt + 6`，再读右定界符
- **没有配对**的 `\left` → 退化成普通字符（不吞后面的内容）
- 没配对的 `\right` / `\middle` → 同样退化成普通字符
- `readDelim` 认：`(` `)` `[` `]` `|` `\{` `\}` `\|`、`\vert \lvert \rvert \Vert`、
  `\langle \rangle \lfloor \rfloor \lceil \rceil`、`.`（不可见）、以及 `symbolOf` 能查到的
- **绘制**（`mathBox` 的 KDelim 分支）：左右定界符用 `delimSize` 画、
  基线 = `base + box.axis`；body 用 `base` 画在 `x + leftW`

实测截图（`\left( \frac{x^2+1}{\sqrt{x^2+4}} \right)^{2}`）：括号高度覆盖分式
（从分子顶到分母底），上标 `^2` 在括号右上方；`\left[ \sqrt{\frac{a+b}{c}} \right]`
的 `]` 也拉高了；`\left\langle \frac{p}{q} \right\rangle` 正常。

### 41.10.3 `\mathbf` 真加粗

`MBox` 新增 `family: int`（-1 = 用默认 Math、0 = Sans）。
`markBold(box)` 递归把子树里所有 `KText` 标成 `bold = true; family = 0`。

**为什么换字族**：Cambria Math **只有一个 weight**（没有粗体文件），所以
`\mathbf{v}` 里的 `v` 用 Math 字体画不出粗体 —— 改用 **segoeui bold**（正体粗字），
这正好是 TeX 的 `\mathbf` 语义（bold roman upright）。`\boldsymbol` / `\bm`
（TeX 里是粗斜体）这里统一按粗体处理。

`KText` 的布局/绘制都读 `box.family`（`textWidthFam` / `ascentFam` / `descentFam`
+ `paintTextBaselineFamily`）。

实测 ASCII 放大：`\mathbf{F} = m\mathbf{a}` 里 `F` / `m` 明显粗；`\mathbf{v} +
\nabla\cdot(\mathbf{v}C)` 里 v 是粗体、`C` 仍是斜体（没被 `\mathbf` 包住）。

### 41.10.4 滚动条光标 = 系统默认箭头

用户要求：**滚动条的鼠标光标是默认箭头**（Windows 原生滚动条就是箭头）。

前一轮我加的是 `Cursor.grab()`（IDC_SIZEALL 四向箭头）—— 不对，已删。

**关键坑**：光标是**后写覆盖**（`grandeur_cursor` 每帧最后一次请求生效）。
`Scroll.paintChildren` 里子节点（`MdView` / `ListView`）先 `paintTree`，它们铺满
视口、已经请求了 **I 形**；指针压在滚动条上时那个请求已经发出 —— 所以
「什么都不做」会沿用 I 形。必须**显式**盖回箭头：

```candle
// Scroll.paintChildren 末尾（画完滚动条之后）
if (this.grabArea(pointerX, pointerY)) {
    Cursor.arrow();
}
```

实测（`GetCursorInfo` 读系统光标句柄）：
```
IDC_ARROW=65539   IDC_IBEAM=65541   IDC_HAND=65567
scrollbar = 65539   content = 65541   scrollbar3 = 65539
```
滚动条 = 箭头、内容 = I 形。修之前滚动条读到的就是 65541（被 MdView 的 I 形盖了）。

### 41.10.5 回归（本轮）

- `examples/grandeur/*.candle` 28 个 check 全过
- `cargo test -p grandeur --features standalone` → 14 passed
- `cargo test --workspace --exclude grandeur` → rc 0 / 0 failed
- `scripts/test-e2e.ps1` → `All Candle native differential tests passed`

## 42. 库文件放置（2026-12 重排）

### 42.1 目录约定

两个库都按「**抽象层 / 实现层 / 控件层**」三分，文件名不再扁平堆在 `lib/` 下。

**`pkgs/grandeur/lib/`**

| 目录 | 放什么 | 内容 |
|---|---|---|
| `abstraction/` | **接入引擎的统一接口、事件、布局、绘制、样式** | `ffi`（extern "C" 声明）、`widget`（Widget 基类）、`interaction`（指针/焦点/选区）、`paint`（绘制原语）、`theme`（色板 + 间距/圆角/字号）、`flex`（flex 算法）、`animation`（时钟/曲线/补间）、`cursor`、`a11y`、`keep`（跨帧实例复用） |
| `framework/` | **引擎框架与原生系统服务** | `app`（App.tick 主循环）、`window`（多窗口）、`tray`、`dialog`、`material`（Mica/Acrylic/深色标题栏） |
| `widget/` | **封装好的普通控件**（一个控件一个文件） | 62 个：`button` 族、`checkbox`/`switch`/`radio`/`slider`/`select`/`tabs`/`menu`、`column`/`row`/`grid`/`wrap`/`card`、`scroll`/`listview`/`table`、`textfield`/`textarea`/`numberinput`/`datepicker`、`modal`/`toast`/`snackbar`/`tooltip`/`popover`/`contextmenu`、`fade`/`slide`/`scale`/`rotate`/`spinner`/`skeleton`/`splitter`、`image`/`video`/`audiowave`/`model3d`/`drawcanvas`/`webview` … |
| `streamingwidget/` | **流式 UI**（数据 → 解析 → 高度缓存 → 虚拟化视图） | `chunk`、`stream_parser`、`height_cache`、`stream`、`stream_view`、`thinking_block` |

**`pkgs/markdown/lib/`**

| 目录 | 放什么 | 内容 |
|---|---|---|
| `abstraction/` | 数据模型 | `md_ast`（MdKind/MdNode/MdDocument）、`md_types`（MdBox/MdLine/MdLayout） |
| `parser/` | 解析器 | `md_parser`（入口）、`md_blocks`（块级状态机）、`md_inline`（行内扫描） |
| `math/` | 公式 | `md_latex`（LaTeX→Unicode + `\ce` 化学式）、`md_math`（盒子排版） |
| `render/` | 渲染 | `md_wrap`（折行）、`md_render_blocks`（排版）、`md_render_paint`（绘制） |
| `widget/` | UI 封装 | `md_view`（MdView 控件） |
| 根 | 门面 | `markdown.candle`（`Markdown.parse` 等） |

### 42.2 import 路径

包内互相 import 一律写全路径（不再用同目录裸名），外部调用者也一样：

```candle
import grandeur.abstraction.ffi;
import grandeur.abstraction.widget;
import grandeur.abstraction.theme;
import grandeur.framework.app;
import grandeur.widget.button;
import grandeur.streamingwidget.stream_view;

import markdown.markdown;
import markdown.abstraction.md_ast;
import markdown.widget.md_view;
```

优先解析导入文件旁边的本地模块。第三方库使用 `CANDLE_LIB` 指定的根目录，未配置时使用 SDK 的 `pkgs/`。
`resolve_import` 把 `grandeur.abstraction.ffi` 解析到 `pkgs/grandeur/lib/abstraction/ffi.candle`。

### 42.3 本次改动

- 移动 77 个 grandeur `.candle`（`abstraction` 10 / `framework` 5 / `widget` 62）与 11 个 markdown `.candle`
- 批量改写 125 个文件的 `import` 路径（113 + 12）
- 同步 `pkgs/SKILL.md`、`pkgs/markdown/SKILL.md`、`spec/GUI_SPEC.md`
- 验证：`examples/grandeur/*.candle` 28/28 `candlec check` 通过；`examples/grandeur/grandeur_markdown.candle` 实跑截图正常（720×480，标题/下标 H₂O·CO₂·CH₄/滚动条）；
  `cargo test -p grandeur --features standalone` 14 passed；`cargo test --workspace --exclude grandeur` rc 0 / 0 failed；`test-e2e.ps1` → All Candle native differential tests passed

遗留：`examples/` 下 17 个 check 失败的样例不是这次改动引起的 —— `error_*` 9 个是故意报错的负例，
`panum_basic` / `panum_bootstrap_demo` / `panum_linalg` / `panum_signal` 4 个是 panum 已知未修，
`examples/agent/{agent,llm,llm_client,tools}.candle` 4 个是库文件（无 main，预期 S0003）。

## 43. 跨屏 DPI 变更导致布局错乱（2026-12 修复）

### 43.1 症状

把窗口从 100% 的显示器拖到 125% 的显示器（反过来也一样），画面整体错乱：
内容被压在窗口的左上 80% 区域、裁剪矩形错位、鼠标点和控件对不上。

### 43.2 根因（四处，都是一回事：**逻辑 vs 物理像素混用**）

`width = 物理 / scale`（`paint.rs` 的 `frame_window`），但这条链上有四个断点：

1. **`gfx.rs` 的 `renderer.draw(..., 1.0, ...)` 把 scale 写死为 1.0**。
   `sdf.rs` 的 `Uniforms.screen` 因此成了物理尺寸，可实例坐标是 Candle 侧的逻辑
   坐标 → 125% 下所有图元缩小到 80%，集中在左上角。
2. **`text.rs` / `image.rs` 两条管线也用物理尺寸当 `screen`** —— 同上，字形和
   图片一起缩。
3. **裁剪矩形没有乘 scale**。`sdf.rs` 的 scissor 拿的是逻辑坐标，却当物理像素用，
   于是滚动视口的裁剪边界错位（内容露到视口外 / 被多裁）。
4. **鼠标坐标没除 scale**。`CursorMoved` 的 `position` 是物理像素，Candle 侧
   布局是逻辑像素 → 点击命中偏移（点 A 打到 B）。
5. 加分项：**`frame.width/height` 是用上一帧的 scale 算的**。`frame_window` 先算
   `(pw/scale, ph/scale)` 再读 `window.scale_factor()` 更新 —— 跨屏那一帧尺寸是
   旧的，整棵树按错误宽度布局一次（画面闪错）。而且没有处理
   `ScaleFactorChanged` 事件。

### 43.3 修法

- `Backend::paint` 增加 `scale: f32` 参数，转发给 `sdf/text/image` 三条管线；
  `Uniforms.screen` 统一用 **逻辑尺寸**（`width / scale`）。
- `sdf.rs` 的 scissor：`clip` 是逻辑像素 → 乘 `scale` 再 clamp 到 render target。
- `text.rs` / `image.rs` 的 `draw` 增加 `scale` 参数，`screen = width/scale`。
- `CursorMoved`：`frame.mouse_x = position.x / scale`（`PixelDelta` 滚轮同理）。
- `frame_window`：**先**读 `window.scale_factor()` 更新 `entry.scale`，**再**算
  `width/height`；新增 `WindowEvent::ScaleFactorChanged` 处理，立刻写 `entry.scale`。
- `GRANDEUR_TRACE_DPI=1` 时打 `grandeur: dpi changed -> scale 1.25` 日志。

### 43.4 验证

主屏（DISPLAY9，1920×1080，100%）↔ 笔记本屏（DISPLAY1，x=1920，1536×864，125%）：

| 步骤 | 结果 |
|---|---|
| 启动于主屏 100% | 截图正常（736×519 外框，client 720×480） |
| 移到笔记本屏 | `GetDpiForWindow` 96→120，`window_capture` 抓 900×600，**布局正常**（左导航 + 控件陈列 + 滚动条都在） |
| 在 125% 屏上点击「输入」 | 命中正确（切到输入页） |
| 移回主屏 | DPI 120→96，布局仍正常 |
| 回归 | grandeur standalone 14 passed；workspace rc 0 / 0 failed |

> 注意：`frame_window` 里 width/height 的算法本身没错（物理 / scale），错的是
> 「先用旧 scale 算、再更新 scale」的顺序，以及渲染管线那一层压根没拿到 scale。

## 43.5 空闲空转 + 控件生命周期 + 内存（2026-12-26 这一轮）

### 43.5.1 「静止也在空转」修掉（空闲 40fps → 0）

**实测**（gallery，空闲 6 秒，`GRANDEUR_TRACE_FRAME=1`）：

| | 之前 | 之后 |
|---|---|---|
| 6 秒内帧数 | 202（≈40fps） | **1**（只有首帧） |
| CPU | 2.76s | 1.08s（仅启动） |
| 每帧分配 | 507 个对象 | —（不再有帧） |
| `rr=`（本帧 request_redraw 次数） | 4 | **0** |

**根因**：`grandeur_anim_drive` 在「表里还没有这条通道」时无条件插入一条
tween。而静止的控件每帧都会调 `Anim.drive(id, Hover, goal=0, start=0)` ——
于是每帧插一条 `0 → 0` 的 tween：
- `grandeur_anim_active()` 永远为真（`now < start + duration` 恒成立）
- `App.tick` 里的 `if (Anim.anyActive()) App.animate()` 每帧请求重绘
- → 自持循环：空闲也 40fps、每帧 500+ 分配、GC 不停

**修法**：`goal == start`（差 < 1e-9）时**不建补间**，直接返回 start。
没动 `tween.to != goal` 的 re-target 逻辑（那是对的）。

**新增诊断**：`grandeur_request_redraw` 的调用计数（frame trace 里的 `rr=`）、
`GRANDEUR_TRACE_ANIM`（打印 active tween 数与表大小）、`GRANDEUR_TRACE_DPI`。

### 43.5.2 控件生命周期（onMount / onUnmount / onFocus / onBlur / dispose）

立即模式每帧重建树，「生命周期」只能按**身份**（identity）算，不按帧算：

| 钩子 | 什么时候调 |
|---|---|
| `onMount()` | 该 id 上一帧不在、这一帧在（新出现） |
| `onUnmount()` | 该 id 上一帧在、这一帧不在（消失） |
| `onFocus()` | `focusedId` 从左值变成它的那一刻 |
| `onBlur()` | `focusedId` 从它变成别的值的那一刻 |
| `dispose()` | `keep` 表淘汰实例时（释放纹理等外部资源） |

实现在 `App.dispatchLifecycle(tree)`（每帧在 `assignIds` 之后、`measure` 之前跑）：

```candle
// App.tick 里
App.assignIds(tree, 17);
App.publishHosts(tree);      // FocusHosts: id → 控件
App.dispatchLifecycle(tree); // onMount / onUnmount / onFocus / onBlur
tree.measure(width);
```

**几个坑**：

1. **`onUnmount` 拿不到实例** —— 一开始用 `FocusHosts.find(id)` 找，但那一帧
   树里已经没它了，永远返回 null。改成 `App.liveWidgets: Map<int, Widget>`
   存**上一帧的实例**，消失时用那个引用通知。
2. **`FocusHosts` 放哪** —— `Interaction` 不能 import `Widget`（`Widget` 已经
   import 了它，会成环），所以 `FocusHosts` 放 `interaction.candle`；焦点通知
   也不在 `focus()` 里发（那一刻实例可能已经换了），而是 `App.dispatchLifecycle`
   比对 `focusedId` vs `notifiedFocusId`，变了才发一次。
3. **没有 `onUpdate`** —— 立即模式每帧重建本身就是 update。
4. `KeepStore.endFrame()` 淘汰时调 `onUnmount()` + `dispose()`；首次 `keep<T>`
   建实例时调 `onMount()`。

实测（`toolshell/tmp/life*.candle`，解释器）：
```
keep 首次 → [mount] A；再 keep → 不重复 mount
连续 4 次 endFrame → [unmount] A + [dispose] A
App.tick 路径：frame1 mount root+A；frame2 无重复 mount；frame3 A 消失 → unmount A
焦点 11→10：[focus] B、[blur] B + [focus] root2
```

### 43.5.3 内存

- **`Image` 缓存加 LRU 上限**：`Image.cacheKeys/cacheIds` 之前**只增不减** ——
  SVG 的缓存键带像素尺寸（`path#wxh`），窗口一改大小就是新条目；列表里滚一堆
  不同图片能涨到上百张（就是 wgpu Out of Memory 那次）。现加 `cacheLimit = 24`，
  超了淘汰最旧的并 `grandeur_image_release` 释放纹理。
- **`Image.dispose()` / `AnimatedImage.dispose()`** 挂到生命周期上：实例被
  `keep` 淘汰时自动释放纹理（之前要程序自己调 `release()`）。
- 实测 gallery 空闲：`WS 116MB → 108MB`，`PM 158MB → 150MB`。

### 43.5.4 `.gitignore` 里 `pkgs/` 误忽略

`.gitignore` 有一行 `pkgs/`（第三方库单独发布），导致上一轮重排（cec3eeb）把
文件挪进 `abstraction/ framework/ widget/` 之后**新路径全部未跟踪** —— 提交
记录里有删除却没有新增，文件一直只在工作树下。去掉该行后补回全部 129 个文件。

### 43.5.5 回归

- `examples/grandeur/*.candle` **28/28** check 通过
- `cargo test --workspace --exclude grandeur` rc 0 / 0 failed
- `cargo build --release -p grandeur` 通过
- gallery 实跑截图正常（画面与之前一致）、点击按钮仍会触发帧（动画 5 帧）

## 44. 控件审计第二轮（2026-12-26 下午）

上一轮加完生命周期后，逐个核实控件与底层逻辑，找到 6 个真 bug 并修掉。

### 44.1 `keep` + `dispatchLifecycle` 重复挂载（生命周期双触发）

`keep<T>` 在首次 `build()` 后自己调了 `made.onMount()`，而 `App.dispatchLifecycle`
发现「这个 id 上一帧没有」又调一次 —— 实测 `total=3`（一个控件 mount 了 3 次）。

修法：**挂载/卸载只由身份驱动的 `dispatchLifecycle` 发**。
- `keep<T>` 首次不再调 `onMount`
- `KeepStore.endFrame()` 淘汰时**只**调 `dispose()`（不发 `onUnmount`，那由
  `dispatchLifecycle` 在处理「id 从树上消失」时发）
- 实测：`frame1 mount root+child / frame2 不重复 / frame3 child 消失 unmount / frame4 回来再 mount`

### 44.2 纹理共享 → 引用计数（`ImageSystem` / `anim`）

Candle 侧图片缓存是**按路径 key 共享**的（10 个头像同路径 → 10 个实例指向同一个
texture id）。某个实例被 `keep` 淘汰时 `dispose → release` 把纹理直接删掉，
另外 9 个实例就变成空图。

修法：
- Rust `ImageSystem::Entry` / `anim::Anim` 加 `refs: u32`
- `release()` 变「减引用」，减到 0 才真删 + 释放
- 新增 `retain()` / `refs()`
- Candle 侧 `Image.ensure()` / `AnimatedImage.ensure()` 命中共享条目时 `retain`，
  `dispose()` 时 `release`
- `Image` 的 LRU 淘汰改为跳过 `refs > 1`（**正在被显示的图不能删**）
- 新增 FFI：`grandeur_image_retain/refs`、`grandeur_anim_retain/refs`

### 44.3 控件销毁后悬空的交互状态/zombie id

`Interaction` 的 `focusedId` / `hoveredId` / `pressedId` / `states` / `carets`
/ `selections` 都是按 id 的（而 id 是结构路径，会复用）。控件动态消失后：
- 焦点停在已消失的输入框上 → Tab 环里找不到它，Tab 跳回第一个
- 插入点/选区残留在幽灵 id 上 → 新控件一出现就继承上一次的插入点（光标跳中间）
- `states` / `carets` / `selections` 只增不减 → 长跑内存泄漏

修法：`App.dispatchLifecycle` 在「id 消失」时调 `App.forgetInteraction(id)`：
清 `focusedId` / `notifiedFocusId` / `hoveredId` / `pressedId`，并调
`Interaction.forget(id)` 删掉该 id 的三个 Map 条目。

### 44.4 解释器：实例字段索引赋值（`this.field[i] = v`）

`Interaction.setState` 写的 `this.states[id] = state` 在解释器里报
`candlec: runtime error: indexed assignment requires a List or Map variable` ——
`evaluate_assignment` 的 Index 分支只处理了「类静态字段」和「裸变量名」，没处理
**实例字段**（`Expression::Member`）。补上：`evaluate` 出 owner 对象 → 取字段
→ Map 就地改 / List 改元素（容器是 `Rc<RefCell<..>>` 引用语义，不用写回）。
**native 一直是好的，所以这是解释器独有的不一致**。

### 44.5 解释器：`Map.remove` 缺失

`Interaction.forget` 用 `this.states.remove(id)` → 解释器报 `unknown method remove`。
Map 方法分发里只有 `containsKey/get/keys/values/length/isEmpty`，缺 `remove`。
已补（`retain(|entry| !values_equal(...))`，返回是否删掉）。

### 44.6 Gallery：受控控件点击后状态不写回（点击无效）

`grandeur_gallery` 的输入页是**受控模式**：每帧 `cb.ticked(GalleryState.autosave)`
把状态盖到控件字段。但点击时控件改的是那一帧实例的字段，实例下一帧就被重建
—— `frame()` 里根本没有把这些字段读回 `GalleryState`。实测点复选框画面**零变化**。

修法：`frame()` 在 `takeClick` 之后按 click id 读回：
```candle
if (click == 20) { GalleryState.autosave = GalleryState.cb.checked; }
if (click == 21) { GalleryState.notifications = GalleryState.sw.on; }
if (click == 22) { GalleryState.density = GalleryState.radio.selected; }
if (click == 23) { GalleryState.volume = GalleryState.slider.value; }
if (click == 27) { GalleryState.segment = GalleryState.seg.selected; }
if (click == 25) { GalleryState.selectIndex = GalleryState.sel.selected; }
if (click == 28) { GalleryState.numberValue = GalleryState.num.value; }
if (click == 29) { GalleryState.dateDay = GalleryState.date.day; }
```
并且 `inputsPage` 里这些控件改成 `keep<T>` 复用实例（不然读回时字段已随实例重建丢失），
`GalleryState` 新增对应的 static 实例字段。

**顺序坑**：读回必须在 `build()` **之前** —— `inputsPage` 每次都会把
`GalleryState` 盖回控件字段，build 之后读到的永远是旧值。

### 44.7 `Scroll` 缺 `resetFrame()`（keep 复用后配置串页）

Gallery 的侧栏/主区/横向滚动三个 `Scroll` 用 `keep` 复用后，上一帧的
`horizontal` / `width` / `height` / `padding` 等**配置字段**残留 —— 同一个槽位在
不同页面被复用成不同方向、不同尺寸的滚动区时互相串（实测侧栏整体上移、
点「输入」跳到「数据」页）。新增 `Scroll.resetFrame()`：清
`children/horizontal/showScrollbar/keyboard/speed/grow/stretch/width/height/padding/gap/minWidth/minHeight`，
**保留** `offset/offsetX`（跨帧状态）。

### 44.8 `Tooltip` 显隐不推进

`Tooltip` 用 `grandeur_clock_ms()` + `isHovered` 判「悬停满 delayMs」后显示，
但显示后**不请求下一帧** —— 鼠标移开时没有帧去重新评估，气泡永远不消失；
而计时期间也可能没有帧。「悬停计时中 / 已显示」时补 `grandeur_request_redraw()`。

### 44.9 回归

- `examples/grandeur/*.candle` 28/28 check 通过
- `cargo test --workspace --exclude grandeur` rc 0 / 0 failed
- `scripts/test-e2e.ps1` → All Candle native differential tests passed
- gallery 实跑：点「输入」→ 点复选框 → 未勾选 → 再点 → 勾选（画面确实变化）
- gallery 侧栏不再错位、点「输入」不再跳到「数据」页

### 44.10 `Select` 下拉被兄弟控件盖住（新增 `paintOverlay` 钩子）

`Select` 展开的下拉是在**自己的** `paintChildren` 里画的（不是独立子控件）。
整棵树按先序遍历画：Select 画完自己的下拉，后面的兄弟（`TextArea`）才画 ——
于是下拉被 TextArea 盖住，**选项点不到**（实测点「暗色」没反应，值不变）。

修法：加一个「整棵树之后才画」的钩子：

```candle
// Widget 基类
bool wantsOverlay() => false;
void paintOverlay(Interaction interaction) {}

// App.tick 里
tree.paintTree(App.interaction);
App.paintOverlays(tree, App.interaction);   // 遍历全树，调 wantsOverlay() 的 paintOverlay
```

`Select` 改成：`wantsOverlay() => visible && expanded && options.length > 0`，
下拉绘制搬到 `paintOverlay`，`paintChildren` 只调 `super.paintChildren`。

（`Menu` / `Popover` / `Modal` / `Tooltip` / `Toast` / `Snackbar` 都是
`overlay = true` 的**独立子控件**，由 `Widget.paintChildren` 挪到最后画，没这个问题。）

实测：Select 展开 → 点「暗色」→ 值变成「跟随系统」（下拉这次没被遮住，点到了）。

### 44.11 `Row` 的 measure 传了整行宽给子控件（Collapse 溢出 672 vs 520）

折叠页的 `Collapse` 宽度是 672（可用 520），页面标题被切掉、点击也点偏。

根因：`measureFlex` 给每个子控件都传 `inner`（整行宽度）。横排（Row）里
「撑满宽度」的控件（Collapse / Card / Column…）会把自己量成整行宽，Row 的
`mainSize` 就变成「标签宽 + gap + 整行宽」→ 溢出容器。

修法：横排按**剩余宽度**量：
```candle
double give = inner;
if (horizontal) {
    give = inner - mainSize;
    if (!first) { give = give - node.gap; }
    if (give < 0.0) { give = 0.0; }
}
child.measure(give);
```
（Column 的主轴是高度、宽度本该整行，不受影响。）

实测：Collapse 宽从 672 变为 471（520 - 110 标签 - 12 gap），标题不再被截断。

### 44.12 折叠页受控控件点击无效 + Tree.selectedIndex

与输入页同样的问题：`Collapse` / `Accordion` / `Tree` 在 gallery 里是受控的
（每帧 `setOpen(GalleryState.collapseOpen)` 盖回），点击只改那一帧实例的字段
→ 下一帧被盖回去。

修法：三个控件改用 `keep<T>` 保实例 + `frame()` 里按 click id 读回；`Tree`
新增 `selectedIndex()`（它的选中状态在 `items[i].selected` 里，没有直接字段）。

实测：点 Collapse 标题 → 内容收起；点 Accordion 第二项 → 展开「高级面板的内容」；
点 Tree 第 3 行 → 选中移到 src。

## 45. 浮层穿模 / 点击外面收起 / 位置（2026-12-26 傍晚）

用户报的三个问题，根因都在 `App.feed` 的鼠标分派与浮层的绘制顺序上。

### 45.1 浮层穿模（模态框被后面的控件盖住 / 气泡被按钮盖住）

`Modal` / `Menu` / `Popover` / `Toast` / `Tooltip` 都是 `overlay = true` 的子控件，
但 `Widget.paintChildren` 只是把它们**挪到自己这个容器的最后**再画 —— 只能盖住
**同父的兄弟**。浮层挂在页面的 `Column` 里（Modal 在 root、Select 下拉在卡片里），
页面上**后面的兄弟子树**在之后画，照样盖到浮层上。

修法：**整棵普通树画完之后再统一画浮层**。

```candle
// App.tick 里
tree.paintTree(App.interaction);      // 普通控件（paintChildren 只画非 overlay 子节点）
App.paintOverlays(tree, App.interaction);   // overlay 节点 → paintTree；wantsOverlay() → paintOverlay
```

- `Widget.paintChildren` 不再画 overlay 子节点（全交给 `App.paintOverlays`）
- `App.paintOverlayWalk`：`overlay` 节点 → `paintTree`（自己 + 自己非 overlay 子节点），
  再递归它的 overlay 子节点；`wantsOverlay()` 节点（Select 下拉）→ `paintOverlay`
- 顺序 = 先序遍历（后面的浮层盖前面的）

实测：点「打开模态框」→ 对话框盖住所有普通控件（之前气泡 / 按钮会穿出来）。

### 45.2 点「外面」不收起浮层（三个独立 bug 叠在一起）

1. **`dismissOutside` 的剪枝是 `if (child.id != hitId)`** —— 点**空白处**时
   `hitId == 0`，于是所有 `id == 0` 的容器子节点（没设 id 的 Column/Row/Card）
   整棵子树都被剪掉，浮层长在这些容器里 → 永远收不到 `onOutsideClick`。
   修：`if (hitId == 0 || child.id != hitId)`（点中浮层自己时那一支剪枝才是对的）。
2. **`clicked` 只在按下那一帧为真**（`grandeur_mouse_clicked()` 按下瞬间 latch、
   帧末清掉），按下那一帧 `down == 1` —— 所以 `down == 0 && clicked != 0`
   **永不成立**。修：新增 `Interaction.wasDown`，在 `feed` **末尾无条件**更新
   （原来写在 `down == 0` 分支里 → 永远 false）；判「松开那一帧」用
   `wasDown && down == 0`。
3. **关掉之后不重绘**：点空白没命中控件 → `App.clicks` 不增加 → 不安排新帧 →
   画面还是旧的。修：`Popover.onOutsideClick` / `Menu.onOutsideClick` 里
   关掉时 `grandeur_request_redraw()`。

另外两个配套修正：
- **`Menu` 原来没有 `onOutsideClick`**（只有 `onClick`）→ 弹出来后只能再点按钮
  或点某一项才能消掉。补上，并加 `contains()` 覆盖（`!open` 时返回 false）。
- **「刚打开的那一帧」的宽限**：打开气泡/菜单的那次点击本身就在浮层外面（点在
  按钮上）→ `onOutsideClick` 会立刻把它关掉（设 true 又设 false，看着像「点了没
  反应」）。加 `Interaction.freshOverlay`：`setOpen(true)` 置位，`App.tick` 跑完
  之后清；`onOutsideClick` 里见到它就跳过。

### 45.3 浮层位置

- **Menu**：写死的 `absX/absY`（原来是 0,0 —— 跑到左上角）→ 改 `openAtWidget(btn, 0, 4)`，
  即**锚点按钮的左对齐正下方 4px**（用户要求「菜单应出现在按钮左对齐正下方」）。
- **Popover**：`anchor(btn.x, btn.y + btn.h + 4)` 同样挂到按钮下方；用户后来又要求
  **在鼠标光标处**弹出 → 改 `anchor(clickX + 8, clickY + 10)`（`Interaction.clickX/Y`
  是 `App.feed` 在派发 `onClick` 前写的，就是这次点击的坐标）。
- 两者都改成 **`App.tick` 之后**再做（按钮的 x/y 要等本帧 layout 完才是准的；而且
  提前把 `open` 设成 true 会被同一帧的 `dismissOutside` 立刻关掉）。

### 45.4 Tooltip：延迟显示 + 延迟收起 + 锚点快照

- `delayMs`（默认 500）只管**显示**延迟；**离开后立刻消失**。用户要「延迟消失」：
  新增 `hideDelayMs`（默认 120）—— 离开后还留 120ms，期间挪回来继续显示。
- 三态机（跨帧用 static）：

  | phase | 条件 | 行为 |
  |---|---|---|
  | 0 | 没悬停也没显示 | 状态归零 |
  | 1 | 悬停中 | 记 `hoverStart`，等 `delayMs` |
  | 2 | 已显示 | `hovered` 为假 → 记 `leftAt`，满 `hideDelayMs` 才回 0 |

  `App.tick` 结束时 `hoverTarget` 之前没清 → `busy` 永远为真 → **每帧 request_redraw**
  （实测 `rr=1363`/帧，空闲空转）。修：phase 0 时 `hoverTarget = 0`。
- **锚点快照**：显示时记下目标控件的矩形（`anchorX/Y/W/H`）。进入「延迟收起」之后
  鼠标已不在目标上，`lastHovered` 不再指它 —— 没有快照，气泡会**跳到鼠标位置**
  再消失（闪一下）。
- 位置：目标下方正中；下面放不下翻到上方；左右夹在窗口内。
- 显示时用 `paintCenteredText`，框用 `surfaceRaised` + `borderStrong` + `Elevation.High`。

实测：悬停「悬停我」按钮 → 0.5s 后气泡出现在按钮下方正中 → 鼠标移开 → 120ms 后消失，
期间没有闪烁、没有残留。

### 45.5 回归

- `examples/grandeur/*.candle` 28/28 check 通过
- `cargo test --workspace --exclude grandeur` 0 failed
- `scripts/test-e2e.ps1` → All Candle native differential tests passed
- `grandeur_overlays` 空闲 5 秒：**1 帧**、`rr=0`（不再空转）

## 46. 生命周期「用到每个控件」（2026-12-26 夜）

上一轮核实时发现：生命周期机制（5 个钩子 + `dispatchLifecycle`）已经跑通，但
**只有 2 个控件真正用了它**（`image` / `animated` 覆盖 `dispose`），
`onFocus` / `onBlur` 没人实现、`App.interaction` 还是全局单例、
`toast` 的 15 个 static 状态还没迁。这一轮全部补齐。

### 46.1 焦点生命周期（`onFocus` / `onBlur`）走进基类 + 三个控件

`Widget` 新增：

```candle
void Function()? focusCallback;
void Function()? blurCallback;
Widget onFocused(void Function() callback);   // 拿到焦点时
Widget onBlurred(void Function() callback);   // 失去焦点时
void onFocus() { ... 触发 focusCallback ... }
void onBlur()  { ... 触发 blurCallback ... }
```

默认实现就是「触发回调」，所以子类覆盖 `onFocus`/`onBlur` 必须 `super.onFocus()`。

**`TextField`**：
- `onFocus()` → `super.onFocus()` + 插入点放到文本末尾（浏览器行为）+ 请求重绘
- `onBlur()` → `super.onBlur()` + **触发 `submitOnBlur(String)`**（失焦提交）+ 请求重绘
- 新字段 `void Function(String)? submitOnBlur` —— 表单失焦校验/保存/搜索

**`TextArea`**：同上（`onFocus` / `onBlur` + `submitOnBlur`；它是多行，不自动挪插入点）

**`Button`**：`onFocus` / `onBlur` 只 `super` + `grandeur_request_redraw()`
（按钮的 hover/pressed 是隐式补间，Tab 走到它身上必须能重绘出焦点环）

实测（解释器）：
```
focus 501: focused=1 caret=3
focus 503: blurred=1 submitted=[abc]
focus 0:   btnBlur=1
RESULT focused=1 blurred=1 submitted=[abc] btnBlur=1
```
→ `onFocus` 触发 1 次、失焦拿到文本 `abc`、`onBlur` 回调只发一次（不是每帧）。

### 46.2 GPU 资源：`Video.dispose` + 缓存上限

`Video` 的帧纹理按 `path@ms` 记在静态表 `Video.frameKeys/frameTextures` 里，
同一视频的多个 `Video` 控件共享。新增 `dispose()`：只摘**本实例当前那一帧**
（`this.texture`）并 `grandeur_image_release` —— 其它实例持有的帧不受影响。

`AudioWave` 的峰值缓存（`path@buckets`）之前**只增不减**（换 buckets 就是一条
新记录，图标/素材切换一直涨）。加 `cacheLimit = 12`，超了重建列表淘汰最旧一条。
（`List` 没有 `removeAt`，所以是重建——和 `Image` 的 LRU 一个路子。）

**`Model3D` 不需要 dispose**：`Mesh` 是纯数据（`grandeur_mesh_create` 的注释
明确写「no GPU resource」），顶点每帧上传，没有要释放的句柄。

### 46.3 `toast` 的 static 状态 → 实例字段

上一轮它被列成「最大的一块 static 欠债」（15 个）。**根因是它不配合 `keep`**：
树每帧重建、实例活不过一帧，状态只能放 static。现在有 `keep` 了，正确做法是
状态回到实例字段：

| 之前（static） | 现在（实例字段） |
|---|---|
| `Toast.text` / `until` / `shownAt` / `showing` / `shownPrint` | `this.text` / `until` / `shownAt` / `showing` / `shownPrint` |

保留的 static 只有 `printOf(String)`（文字指纹 = 长度）。
语义不变：`show(text, ms)` 里「正在显示 → 沿用现有计时」「同一句已显示过 → 不自动
重来」；`alive()` / `alphaNow()` 都是纯方法。

调用方（`grandeur_overlays`）里的诊断字段引用（`Toast.showStarts` /
`Toast.paintEntered`）一并清掉。

### 46.4 `App.interaction` 从全局单例 → **每窗口一份**

之前 `static Interaction interaction = new Interaction()` 是全局单例：多窗口下
两个窗口共用同一份焦点/悬停/输入插入点 —— A 窗口点过的控件会点亮 B 窗口同 id 的。

改成：
```candle
static Map<int, Interaction> interactions = Map<int, Interaction>();
static void useWindow(int windowId) {
    if (interactions.containsKey(windowId)) { interaction = interactions[windowId]; return; }
    Interaction fresh = Interaction();
    interactions[windowId] = fresh;
    interaction = fresh;
}
static void forgetWindow(int windowId) { ... 清掉并让 interaction 复位 ... }
```
`App.tick` 开头 `App.useWindow(grandeur_window_id())`。**113 处 `App.interaction`
调用点一个都不用改**（还是读同一个字段，只是它现在指向「当前窗口那一份」）。

### 46.5 回归

- `examples/grandeur/*.candle` **28/28** check 通过
- `cargo test --workspace --exclude grandeur` 0 failed
- `scripts/test-e2e.ps1` → All Candle native differential tests passed
- gallery 真窗口：按钮页 / 主区 / 侧栏渲染正常（截图确认）
- `grandeur_overlays` 空闲 5 秒 1 帧、`rr=0`

**仍剩的**：`Tooltip`/`Popover`/`Snackbar`/`SortableList` 里的跨帧状态还在 static
（不是「欠债」，是它们自己记的全局状态，例如 Tooltip 的当前悬停目标 ——
一个屏幕上只有一个悬停目标，放 static 反而对）。`Image`/`AnimatedImage`/
`Video` 的引用计数已接；`Model3D` 无资源可释放。


### 46.6 补记：Toast 迁移后必须配合 `keep`（回归 + 真窗口验证）

上一轮把 `Toast` 的 static 状态迁到实例字段后**没做真窗口验证** —— 这一轮补上，
发现两处问题并修好：

1. **`grandeur_overlays.candle` 没 `keep<Toast>`** → 每帧新建实例 → 状态每帧重置。
   改成 `keep<Toast>(960, ...)` 并 `S.toast = toast`（click 处理要用它）。
2. **`restart()` 缺失** → `show()` 是「每帧都能调」的幂等接口：同一句正在显示就沿
   用计时、刚过期也不自动重来（否则 `build()` 每帧都 `show`，提示永不消失）。
   但用户**再点一次按钮**时要真的再弹一次 —— 所以补 `restart(text, ms)`：
   无条件重置 `shownAt` / `until` / `showing`。同时 `dismiss()` 里补
   `this.shownPrint = 0`（否则 dismiss 之后同一句 `show` 会被「已显示过」挡住）。

**真窗口验证**（`grandeur_overlays.exe`）：
- 点「弹一条提示」→ 右下角出现 `已保存` 气泡（720×480，位置 633,413 63×43）
- 日志：`win=720x480 text=[已保存] alpha=1.0 left=633 top=413.149999 box=63x42.85`
- `GRANDEUR_TRACE_RECTS=1`：rect 9/10 两行（阴影 + 框）坐标正确
- 淡入 alpha 0.01 → 0.25 → 0.48 → 0.72 → 1.0（160ms 淡入），2.2s 后淡出

**踩过的坑**：测试时 `mouse_click` 反复 `CLICK_FAILED`（抢焦点），改用
`SetCursorPos` + `mouse_event` 才把点击打进去。**不是组件问题**。

**回归**：`examples/grandeur/*.candle` 28/28 check 通过；
`cargo test --workspace --exclude grandeur` 0 failed；
`scripts/test-e2e.ps1` → All Candle native differential tests passed。

### 46.7 收尾（2026-12-27 凌晨）：焦点环对所有 focusable 控件生效 + per-window 验证

**1. 焦点环重绘统一到基类**

`Widget.onFocus()` / `onBlur()` 的默认实现加了：
```candle
if (this.paintsFocusRing()) { grandeur_request_redraw(); }
```
理由：`paintFocusRing()` 在基类 `paintTree` 末尾按
`paintsFocusRing() && interaction.isFocusVisible(this.id)` 画 —— **14 个
`focusable` 控件全都有**（button / checkbox / chip / collapse / datepicker /
radio / segmented / select / slider / switch / tabs / textarea / textfield / tree），
但焦点变化那一刻要有人要一帧才画得出来。之前只有 TextField/TextArea/Button
各自重写 `onFocus`，Tab 走到 Checkbox / Slider / Select 时没有帧 → 看不见环。
现在基类统一发，子类不用记。

**真窗口验证**（`grandeur_focus.exe`，Tab 逐级走）：
- `focused=1`（按钮 A）→ `focusring id=1 x=32 y=82.8 w=62.7 h=42.8`
- `focused=3`（按钮 C）→ `focusring id=3 x=232.6 ...`（**画了，但按钮 C 是 accent
  填充，环也是 accent 色 → 视觉上看不出来**，这是主按钮的固有色问题）
- `focused=4`（TextField）→ 蓝色描边清晰可见（截图 f4.png）
- `focused=5`（Checkbox）→ `focusring id=5 x=32 y=192.5 w=65 h=18`，**截图 g1.png
  里复选框外圈有蓝色描边** ✓
- `focused=2`（Button B，`disabled=true`）→ `paintsFocusRing()` 为 false（正确：
  禁用控件不画环）

**2. per-window interaction 验证**（`winprobe.candle`，解释器）：

| 步骤 | 结果 |
|---|---|
| `useWindow(1)` → focus 501 / hovered 511 / caret(501)=7 | 记在窗口 1 |
| `useWindow(2)` | `focused=0 hovered=0 caret=-1`（干净的一份）|
| 窗口 2 focus 602 | `focused=602` |
| 切回窗口 1 | `focused=501 hovered=511 caret=7`（还在）|
| 窗口 2 | `focused=602`（互不影响）|
| `forgetWindow(1)` → `useWindow(1)` | 新建一份：`focused=0 caret=-1` |

`App.interactions.length` 正确跟踪（2 个窗口）。

**3. 仍遗留（不在本轮范围）**

- 主按钮（accent 填充）上的焦点环看不见 —— 环和应用色相同。修法是给焦点环用
  对比色（如白色/`accentHover` 或加 inner outline），但那是样式问题。
- 焦点环只对 **键盘焦点** 画（`focusByKeyboard`），鼠标点击不画 —— 这是桌面
  通行做法，不是 bug。
- `App.forgetWindow` 目前**没有调用点**：窗口关掉时引擎侧没通知到 Candle。
  属于多窗口生命周期的一处缺口（需要引擎发一个「窗口关闭」事件）。

## 47. 窗口 API：标题 / 图标 / 尺寸 / 位置（2026-12-27 凌晨）

PC 端要设「窗口尺寸、ICON、title」—— 之前只有 `setSize` 和 `setTitle` 两个
半成品（`setTitle` 只写了表、**没真应用到 OS 窗口**），图标设置完全没有。
这一轮补齐，并且把「改标题 → 窗口标题栏变」这条断链接上。

### 47.1 修掉的「标题改了窗口不变」

`grandeur_set_title(id, title)` 只写了 `WINDOW_TITLES` 这张表 —— 因为
`winit::Window::set_title` 必须在**事件循环线程**上调用，FFI 里不能直接碰。
于是表变了，窗口标题栏没变。

修法：`apply_window_requests` 里每帧对一遍：

```rust
for entry in self.windows.values() {
    let wanted = ffi::window_title_string(entry.id);
    if !wanted.is_empty() && entry.window.title() != wanted {
        entry.window.set_title(&wanted);
    }
}
```

（`entry.window.title() != wanted` 才调，避免每帧重复设标题。）

### 47.2 新增 API

**Rust 侧**（`WindowAction` 新增 4 个变体 + 8 个查询 FFI）：

| FFI | 作用 |
|---|---|
| `grandeur_window_set_icon(id, path)` | 换窗口图标。空串 = 内置 Grandeur logo；支持 PNG/JPEG/WebP/SVG，压到 256×256 |
| `grandeur_window_set_min_size(id, w, h)` | 最小尺寸（逻辑像素）；<= 0 取消 |
| `grandeur_window_set_max_size(id, w, h)` | 最大尺寸；<= 0 取消 |
| `grandeur_window_set_resizable(id, on)` | 能不能拖边改大小 |
| `grandeur_window_width()` / `_height()` | 逻辑尺寸（标量 f64）|
| `grandeur_window_x()` / `_y()` | 左上角（物理像素，可为负）|
| `grandeur_window_monitor()` | 所在显示器编号 |
| `grandeur_monitor_width()` / `_height()` | 显示器逻辑尺寸 |

几何查询走**每帧快照**（`ffi::WindowGeometry`，在 `frame_window` 里由事件循环
写一次）—— 帧回调里 `Window` 已经借出去了，而且一帧里这些值不会变。

**一开始写的打包版 `grandeur_window_size()`（返回 `(w<<32)|h`）有个坑**：负坐标
（副屏在主屏左边）会下溢，`& 0xFFFF` 拿不到对的值。所以拆成标量版
（只有一个函数返回 f64）。打包的那两个已经删掉。

**图标**：
- `brand/icon.rs` 新增 `icon_from_bitmap(&Bitmap) -> Option<Icon>` —— 居中裁方、
  缩到 <= 256、box-filter 平均
- `ffi.rs` 加 `ICON_SLOTS: Vec<Option<Icon>>`（`WindowAction` 是 `Copy`，塞不下
  `Icon`，只带下标）
- 解码走 `engine::image::load_path`（和 `Image` 控件同一套 PNG/JPEG/WebP/SVG）

**Candle 侧**（`framework/window.candle`）新增：

```candle
Window.setTitle(id, "新标题");     Window.title(id)
Window.setIcon(id, "assets/logo.png");  Window.resetIcon(id)
Window.setMinSize(id, 480.0, 320.0);    Window.setMaxSize(...)
Window.setResizable(id, true)
Window.width()  Window.height()   Window.x()  Window.y()
Window.monitor()  Window.monitorWidth()  Window.monitorHeight()
```

### 47.3 多窗口的 per-window 状态清理（补上调用点）

上一轮写了 `App.forgetWindow(id)` 但**没有调用点** —— 窗口关掉时引擎没通知到
Candle，`App.interactions` 表会一直涨，重开同 id 还会继承旧焦点/插入点。

这一轮接上：
- Rust：`apply_window_requests` 关窗时 `ffi::note_closed_window(id)`
- FFI：`grandeur_take_closed_window()` —— 一次吐一个 id，空了返回 0
- Candle：`App.tick` 开头 `when (closed != 0) { App.forgetWindow(closed); ... }`

（Candle 的循环关键字是 `when`，不是 `while` —— 第一次写成 `while` 报了
`error[P0042]: expected \`;\` after expression`。）

### 47.4 实测（`.toolshell/tmp/probe_win.candle`，真窗口）

| 步 | 结果 |
|---|---|
| 启动 | 标题 `[Grandeur]`，尺寸 `720.0 x 480.0`，位置 `52, 52`，显示器 `0` `1920x1080` |
| 点「改标题 + 最小尺寸 + 换图标」 | `window_capture` 的 window.title 变成 **`Grandeur 窗口 API 测试`**（操作系统标题栏也改了）；`Window.title(0)` 读回同一个串；`setMinSize(480,320)` / `setResizable(true)` / `setIcon("assets/test_png.png")` 都没报错 |
| 点「最大化」 | 窗口变成 `1920x1057`，`Window.width()/height()` 跟着变；`最大化=T`；位置 `-8, -15`（winit 的最大化边界），显示器 `1920x1080` |

### 47.5 回归

- `examples/grandeur/*.candle` 28/28 check 通过
- `cargo test --workspace --exclude grandeur` rc 0
- `scripts/test-e2e.ps1` rc 0 → All Candle native differential tests passed
- `cargo build --release -p grandeur` 通过

## 48. 多窗口支持（2026-12-27 凌晨，实测确认）

**支持。** 一个 Candle 进程可以开任意多个窗口，而且**不是「每窗口一个引擎」**
—— GPU 设备 / 管线 / 字形图集 / 纹理是**进程级共享**的，一个窗口只多一条
swap chain（`Backend` + 多个 `WindowSurface`）。

### 48.1 API

```candle
// 开 / 关 / 显示
grandeur_open_window("Grandeur #2", 640.0, 420.0);   // 排队，下一帧真的建
grandeur_close_window(grandeur_window_id());         // 关「当前正在画的」这个
grandeur_show_window(id);
grandeur_window_count();
grandeur_focused_window();
grandeur_window_id();                                // 当前帧画的是哪个窗口

// 每个窗口一份的窗口能力（47 节的标题/图标/尺寸都按 id 操作）
Window.setTitle(id, "…");   Window.setIcon(id, "…");
Window.setMinSize(id, w, h);  Window.setResizable(id, true);
Window.width() / height() / x() / y() / monitor()
```

### 48.2 每窗口隔离的东西

| 状态 | 归属 |
|---|---|
| GPU 设备 / 管线 / 字形图集 / 纹理 | **进程共享**（一个 `Backend`） |
| swap chain / surface、DPI scale | 每窗口（`WindowSurface`、`WindowEntry`） |
| 交互状态（焦点 / 悬停 / 插入点 / 选区） | **每窗口一份**（`App.interactions: Map<int, Interaction>`，`App.tick` 开头 `useWindow` 切换）|
| 控件树 | 每窗口各自重建（`frame()` 里读 `grandeur_window_id()` 区分）|
| 窗口标题 / 图标 / 尺寸 | 每窗口（`WINDOW_TITLES`、`WindowAction` 按 id）|
| 事件循环 | 一个（`ApplicationHandler`，按 `WindowEvent.window_id()` 分派）|

### 48.3 这一轮补的两处多窗口缺口

1. **关窗口后 `App.interactions` 不清** —— 上一轮写了 `App.forgetWindow(id)`
   但没有调用点。现在：引擎 `note_closed_window(id)` → FFI
   `grandeur_take_closed_window()`（一次吐一个）→ `App.tick` 开头
   `when (closed != 0) { App.forgetWindow(closed); … }`。
   不补的话：多窗口长跑表一直涨；重开同 id 还会继承旧焦点 / 插入点。
2. **`WindowAction` 之前只有一个全局目标** —— 现在 `grandeur_window_set_*`
   都带 `id`（0 = 当前窗口），`apply_window_requests` 按 `entry.id == target`
   找窗口，找不到就落到第一个（兜底）。

### 48.4 实测（`grandeur_windows.exe`，两个窗口）

| 步 | 结果 |
|---|---|
| 启动 | 1 个窗口：`Grandeur 主窗口` 720×480 |
| 点「再开一个窗口」 | 日志 `window 2 'Grandeur #2' opened`；`window_list` 看到 **2 个窗口**（同 PID 25104）：`Grandeur 主窗口` 900×600 + `Grandeur #2` 640×420 |
| 两个窗口内容 | 各自显示自己的编号（`窗口 #1` / `窗口 #2`），各自渲染正常（截图确认）|
| 点窗口 1 的「关闭本窗口」 | 窗口 1 消失，**窗口 2 还在**（`window_list` 只剩 `Grandeur #2`）|
| 点窗口 2 的「关闭本窗口」 | 最后一个窗口关掉 → 进程干净退出（exit 0）|

### 48.5 已知的多窗口小限制

- **`Window.width()/height()` 读的是「当前帧那个窗口」** —— 在 `frame()` 里就只能
  读到自己这个（本来也是它该读的）。想要「别」的窗口的几何，得等后续加
  per-window 几何表（`WindowGeometry` 目前是 thread_local 单份）。
- 托盘 / 对话框 / 系统文件选择器还是**单窗口语义**（不区分哪个窗口触发）。
- 最大化 / 全屏 / 置顶这类动作按 id 排队，但**没有 per-window 状态机**（
  比如「窗口 2 记住自己最大化过」）。

## 49. `pkgs/sqlite`：SQLite 文件格式的纯 Candle 实现（2026-12-27）

需求是「把 SQLite 移植到 Candle，放第三方库」。判断：SQLite 是 SQL 引擎
（编译器 + 虚拟机 + 事务 + WAL，几万行 C），全量移植不现实。这一轮做的是
**它的存储格式** —— 能读写真正的 `.db` 文件、和 `sqlite3` 双向互通。这是
「移植」里最核心的部分。

### 49.1 目录（`pkgs/sqlite/lib/`）

```
sqlite.candle              公开入口（Sqlite / Database / SqlRow / SqlValue）
abstraction/
  file.candle              文件头：pageSize(含 65536 编码) / reserved / 页数 / 编码
  btree.candle             B-tree 页遍历：0x02/0x05/0x0A/0x0D、溢出页、rowid 二分查找
  record.candle            record 编解码：serial type 1..9/12+、IEEE754 double、varint
  value.candle             SqlValue / SqlKind（Null/Int/Real/Text/Blob + compare）
  row.candle               SqlRow（rowid + 值）
  schema.candle            sqlite_schema 解析 + CREATE TABLE 列解析（rowid 别名）
  writer.candle            写入：页重建、页回收、批量 commit
  varint.candle            变长整数（大端、9 字节负数）
  utf8.candle              UTF-8 编解码 + 字节比较
  text_util.candle         lastIndexOf / split / unquote
storage/bytes.candle       List<int> 上的大端/小端读写
```

### 49.2 关键结论（决定架构的两条实测）

**① `String` 索引是 O(i) 的** —— 1MB 字符串 `s[k]` 100k 次索引 3.3 秒；
迭代器顺序扫 1MB 只要 16ms。所以**二进制数据一律是 `List<int>`**
（1MB 随机访问 100 万次 6ms）。`Fs.writeBytes` / `readBytes` 正好是
「一字符一字节」的 latin-1 映射，往返 0..255 无损（实测 bad=0）。

**② Candle 没有 `<<` / `>>`** —— 全部用 `* 256` / `/ 256` 和 `* 128` / `/ 128`
代替。判断负数时也不能用移位。

顺带踩到的语言点：
- `%` 取模比 `&` 慢 15 倍（20k 次：4982ms vs 328ms）—— 索引时常量上界改用 `&`
- `double -> int` 没有内建转换（`(int)x` / `x.toIndex()` 都不行），自己写
  （`Math.floor` + 循环逼近）
- **`when` 是 while** —— 写「外层 `when` 包内层 `when`」时内层遇到终止符
  停下会让 `i` 不再前进 → 死循环（`parseColumn` 里踩过）
- prelude 里有 `mathPow` / `mathFloor` 等原语（`math_ext` 的扩展方法），
  但 **`core.math` 不在可见范围**（要显式 import 且在 `lib/` 下）
- 没有 `String.lastIndexOf` —— 自己写 `TextUtil.lastIndexOf`

### 49.3 踩掉的真 bug（都是删数据时才发现）

1. **cell pointer 的偏移是相对页起始**（不含第 1 页的 100 字节文件头）。
   一开始写成 `header + cellOffset` → schema 表读出 12 个乱值
2. **`readDouble` 的尾数基线写成 `2.0 +`** → 3.5 读成 5.5（应为 `1.0 +`）
3. **内部页的 key 是子树里最大 rowid**（不是最小）→ `integrity_check`
   报 `Rowid N out of order`
4. **分页容量判断漏算新 cell 的 2 字节指针**（`current.length * 2` 应为
   `(current.length + 1) * 2`）→ `pragma integrity_check` 报
   `Tree 2 page 4: free space corruption`
5. **多页写回后没更新文件头页数 / 没截断** → 悬空页
6. **写回时不回收旧页** → 300 次 append（每次整文件重写）把 8KB 撑到几 MB 且超时

### 49.4 写入的实现取舍

`Fs.writeBytes` 只有整文件覆盖（没有随机写原语）→ 写入策略是
**读 schema + 读表全部行 → 内存里重写页 → 整文件写回**。

- 单条：`appendTo` / `updateByRowid` / `deleteByRowid`
- 批量：`queueAppend` × N + `commit()`（**一次落盘**；325 行 / 300 字节
  实测 1.2 秒）
- 页回收：重写前 `BTree.collectTablePages` 收集该表用过的页，新叶子页先
  复用旧页，不够再从文件尾分配；缩回单页时收紧 `pageCount` 并截断
- 内部页：`(leftChild, key=max rowid)`，最后一棵子树走 `rightMostPointer`

### 49.5 实测

**读**（`examples/sqlite_demo.candle`，`sq_rich.db` = 601 行表 + 索引 + 溢出）：
```
valid=T  pageSize=4096  pages=13
tables=items, tags
columns: id INTEGER | name TEXT | price REAL | qty INTEGER | note TEXT | payload BLOB
rowid alias column: id
rowid=1 [NULL, text:item-0001, real:1.25, int:1, text:note 1, blob:1B]
rowid=3 [NULL, text:item-0003, real:3.75, int:3, text:中文备注, blob:3B]
big: kind=3 textLen=9000 blobLen=200     ← 9000 字节 TEXT 跨溢出页
tags rows=50
rowByRowid 300 -> rowid=300 ... ms=1       ← 二分下降
```
与 Python `sqlite3` 逐行对照一致。

**写**（300 行写进 `sq_big.db` → 更新 150 → 删除 7）：
```
commit=T ms=1200  pages=9 bytes=36864  rows=300
count: (299,)  id150: (150, '改过的标题', 'new body', 42.5)  id7: (0,)
integrity: ('ok',)        ← SQLite 官方 PRAGMA integrity_check 通过
```

### 49.6 已知限制（写进 `pkgs/sqlite/SKILL.md`）

- 写路径**不建溢出链**（> maxLocal 的新行本地部分截断；读路径完整）
- 不支持 WITHOUT ROWID 表
- 索引树能读但不维护（`CREATE INDEX` 的索引在写入后过期）
- 没有 SQL 解析（是存储层，不是 SQL 引擎）
- freelist 不维护；多表时页数不收紧

### 49.7 文件

- 库：`pkgs/sqlite/lib/**`（12 个 `.candle`）+ `pkgs/sqlite/SKILL.md`
- 示例：`examples/sqlite_demo.candle`
- `pkgs/SKILL.md` 现有库表补上 `sqlite`

## 50. `pkgs/sqlite` 的第二层：SQL 引擎（2026-12-27）

§49 做了存储层（读/写 `.db` 文件格式）。这一轮补上 **SQL 层** —— 能写
`SELECT ... WHERE ... ORDER BY ...` 这样的 SQL 文本，执行后直接改文件。

### 50.1 新增文件（`pkgs/sqlite/lib/sql/`）

| 文件 | 内容 |
|---|---|
| `token.candle` | SQL 词法：43 个 Candle 关键字之外的 SQL 关键字表、数字、单引号串（`''` 转义）、引号标识符、双字符运算符（`>=` `!=` `<>` `||`）|
| `ast.candle` | `SqlNode`（kind 用 int 常量——没 enum）、`ColumnDef` |
| `parser.candle` | 递归下降：SELECT / INSERT / UPDATE / DELETE / CREATE TABLE / DROP / PRAGMA；表达式优先级 OR→AND→NOT→比较→加减→乘除→一元→原子 |
| `engine.candle` | 执行器：`eval`（表达式求值）、`rowMatches`（WHERE）、`sortRows`（稳定插入排序）、聚合（COUNT/SUM/AVG/MIN/MAX）、`execInsert/Update/Delete/CreateTable/DropTable/Pragma` |
| `schema_write.candle` | 往 `sqlite_schema` 表追加一行（CREATE TABLE 用）|

`sqlite.candle` 新增 `Sql` 类（`Sql.open(path)` / `query(sql)` / `exec(sql)` /
`scalar(sql)` / `tables()`）和 `ResultSet`（`columns` / `rows` / `changes` / `dump()`）。

### 50.2 实测（真 sqlite3 对照）

**读写来回**（`examples/sqlite_sql.candle`，从空库开始）：
```
create   -> 0
insert   -> 1  (×4)
all rows=4 →  apple/1.5, banana/0.75, cherry/3.25, durian/9.9
WHERE price < 3 ORDER BY price → banana, apple
COUNT/SUM/AVG/MAX → 4 | 15.4 | 3.85 | 9.9
LIKE '%an%' → banana, durian
LIMIT 2 OFFSET 1 → cherry, apple
UPDATE / DELETE / DROP 全部 changes=1 → tables 空
```
跑完用 `sqlite3` 验：`tables: []`, `integrity_check: ok`。

**中间态**（`_mid.candle`：建表 + 3 插入 + 1 更新 + 1 删除）：
```
Candle 读回: (1,'apple',2.0), (2,'banana',0.75)
sqlite3 读:  [(1, 'apple', 2.0), (2, 'banana', 0.75)]   integrity: ok
```

### 50.3 踩到的坑（都是真 bug）

1. **`alias` 是 Candle 关键字**（43 个之一）→ `String alias = ""` 直接解析失败
   （`error[P0042]: expected ';' after expression`）。改名 `aliasName`。
   顺手扫了 pkgs/sqlite 下所有「关键字当变量名」的写法（0 处）。
2. **`CREATE TABLE` 的列类型解析**：`INTEGER` 若被当关键字就漏读 —— 改成
   「ident 或 keyword 都收，排除 PRIMARY/NOT/UNIQUE/... 这些约束词」。
3. **PRAGMA 不是关键字** → 用 ident 文本比较（`text.toUpperCase() == "PRAGMA"`）。
4. **`while` 不存在** → 用 `when`（第 985 行第一次写成了 `while`）。
5. **DROP TABLE 删一行会在第 1 页留空洞** → `integrity_check` 报
   `Fragmentation of 91 bytes reported as 0 on page 1`。
   改成**重建第 1 页**（保留剩下的 schema 行、重排 cell）—— 和 Writer 一个思路。
6. **重建第 1 页时整页清零把文件头也清了**（0..100 是 `SQLite format 3\0`）
   → 文件直接「not a database」。改成只从 100 字节往后清。
7. **删表后页数不收紧** → `integrity_check` 报 `Page 2: never used`。
   空库时把 pageCount 砍回 1 并截断文件。
8. **`makeEmptyDb` 里 page size 字节序写反**（`page[16]=0; page[17]=16` 得到
   0x0010=16 而不是 0x1000=4096）→ 自己造的库打开就 valid=F。

### 50.4 已知限制（写进 README）

- 没有 `JOIN` / 子查询 / `GROUP BY` / `HAVING` / `UNION` / `CASE WHEN`
- `CREATE INDEX` 解析但不执行
- `VARCHAR(n)` / `DEFAULT` / 约束（NOT NULL · UNIQUE · CHECK）不强制
- 没有 SQL 参数绑定（`?` 占位符）—— 值要拼进文本（注意转义）
- `ORDER BY` 用插入排序 O(n²)（几千行还行）

## 51. `Bytes` / `Utf8` 进标准库 + `export` 收口（2026-12-27）

做 `pkgs/sqlite` 时在它内部新建了 `Bytes`（`storage/bytes.candle`）和
`Utf8`（`abstraction/utf8.candle`）。这两个是**通用能力**，不是 sqlite 专属 ——
移到标准库 `lib/core/`，进 prelude 自动加载。

### 51.1 做了什么

- `lib/core/bytes.candle`（新）：`Bytes` 类 —— `fromRaw`/`toRaw`（一字符一字节串
  ↔ `List<int>`）、`zeros`/`slice`/`put`/`growTo`、`readBE`/`writeBE`/`readLE`/
  `writeLE`、`readBESigned`、`equals`/`isAscii`/`asciiOf`/`ofText`/`toHex`
- `lib/core/utf8.candle`（新）：`Utf8` 类 —— `encode`/`decode`/`decodeRange`/
  `compare`/`toInt`/`byteLength`
- `crates/candle-modules/src/lib.rs` 的 `PRELUDE_FILES` 加这两个（在
  `core/tostring.candle` 之后）→ **不用 `import` 就能用**
- `pkgs/sqlite`：删掉 `storage/bytes.candle` 与 `abstraction/utf8.candle`，
  8 个文件的 `import sqlite.storage.bytes;` / `import sqlite.abstraction.utf8;`
  全删（prelude 里已可见）

### 51.2 `export` 的核实结论

**语法**（parser 的 `parse_export` + `parse_import` 都认）：

```
模块 A：export { Visible };          // 只有这些名字对外可见（白名单）
        export all except { Hidden };  // 黑名单
        export all;                    // 全部（= 不写 export 的默认）
        （不写 export = 全部可见）
模块 B：import A export M;           // 只导入 M
        import A except M;           // 导入除 M 之外的全部
        import A;                    // 全部导入
```

**实测**（`.toolshell/tmp/exp/`）：
- `import m2;` 后用未导出的 `Hidden` → `error[S0025]: undefined variable 'Hidden'`
  （白名单真的生效）
- `import m1 export M;` → 能用 `M`、用不了别的
- 选择列表是**裸名字**（不带花括号）—— `import m1 export {M};` 会报
  `error[P0079]: expected imported name`

**现状**：`export` 机制早就实现了（`crates/candle-modules/src/lib.rs` 的
`exported_names`），但**之前 0 个库文件用过**（`pkgs/**` 里一处都没有）。

### 51.3 这一轮补的 export

- `pkgs/sqlite/lib/sqlite.candle` 末尾加
  `export { Sqlite, Sql, Database, Writer, DbFile, BTree, TableDef, SchemaEntry, ColumnInfo, Schema, SqlValue, SqlKind, SqlRow, Record, Varint, SqlEngine, SqlParser, SqlNode, NodeKind, ColumnDef, ResultSet };`
- `pkgs/markdown/lib/markdown.candle` 末尾加
  `export { Markdown, MdDocument, MdNode, MdKind, MdParser, MdLatex, MdView };`

这样这两个第三方库的公开面是显式的 —— 内部实现（`btree` 的内部辅助等）不会被
人误当成 API 用。

### 51.4 回归

- `cargo build -p candle-cli` 通过
- `examples/sqlite_demo.candle` / `sqlite_sql.candle` 双通过（prelude 的 Bytes/Utf8
  替代原 sqlite 内部实现，行为不变）
- `examples/grandeur/grandeur_gallery.candle` check 通过
- `cargo test --workspace --exclude grandeur` rc 0（无 FAILED）
- `scripts/test-e2e.ps1` → All Candle native differential tests passed
- 全仓库 `pkgs/**` 里本来 0 处 `export` → 现已给 sqlite / markdown 两个入口补上
