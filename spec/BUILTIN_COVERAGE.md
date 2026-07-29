# Builtin API 全链路审计

Candle 核心 builtin 的实现分散在标准库声明、语义层、解释器、CIR、LLVM 与 Runtime。为避免新增或重构时出现“声明存在但某后端缺失”，项目提供：

```powershell
python scripts/audit-builtins.py
```

脚本当前审计 34 个代表性核心 API，覆盖：

- `Object`
- `String`
- `List`
- `Set`
- `Map`
- `Iterator`
- `Type`
- `File`

输出 Markdown 矩阵；任一必需层缺少实现标记时返回非零退出码，可接入 CI。

注意：这是实现耦合的静态标记审计，不替代行为测试。具体语义仍由 `scripts/test-e2e.ps1` 的解释器/LLVM 差分测试验证。纯 Candle 实现（例如 `Object.toString`）不要求独立 Runtime ABI，相应列显示 `n/a`。
