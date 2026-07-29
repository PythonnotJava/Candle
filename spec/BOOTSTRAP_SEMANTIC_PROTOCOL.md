# Bootstrap Semantic 稳定协议

状态：Bootstrap 2 首版冻结

## 1. 目标

该协议用于比较 Rust Semantic 与 Candle Bootstrap Semantic 的可观察结果，不暴露两者内部 HashMap、enum 或对象布局。

输出顺序固定为：

1. Type 记录；
2. Symbol 记录；
3. Binding 记录；
4. Expression type 记录；
5. Diagnostic 记录。

首版差分允许只输出实际被用到的 Type；Type ID 必须按首次规范化出现顺序分配。

## 2. 转义

所有文本字段依次执行：

- `\\` → `\\\\`
- 换行 → `\\n`
- 回车 → `\\r`
- `|` → `\\|`

Span 为 UTF-8 字节半开区间。

## 3. Type

```text
Y|<type-id>|<kind-id>|<escaped-display>
```

Type kind 见 `BOOTSTRAP_2.md`：0～11。

约束：

- 结构相同的类型只输出一次；
- Type ID 从 0 递增；
- display 使用规范格式，不使用 Debug；
- ErrorType 固定为首个内建类型，可使用 ID 0。

建议首版预注册顺序：

```text
<error>, int, double, bool, char, String, void, null
```

## 4. Symbol

```text
S|<symbol-id>|<kind-id>|<start>|<end>|<name>|<type-id>|<mutable>
```

- symbol-id 从 0 递增；
- 顶层函数按源码顺序；
- builtin 在源码函数前，按协议固定顺序；
- 参数按参数顺序；
- 局部变量按声明顺序；
- mutable 为 `0` 或 `1`。

首版 builtin 顺序：

1. `print`：`void Function(<error>)`


## 4.1 对象阶段增量

对象垂直切片追加符号 kind：

| ID | 名称 |
|---:|---|
| 4 | Class |
| 5 | Field |
| 6 | Method |
| 8 | Constructor |

对象记录顺序固定为源码 class 顺序；每个 class 内按 Class → fields → constructor → methods 输出。Class type 使用 Type kind 8，display 为类名。方法体中的隐式 `this` 作为 Parameter symbol 输出，名称固定为 `$this`。

## 5. Binding

```text
B|<name-start>|<name-end>|<symbol-id>
```

每个成功解析的 Name expression 输出一条，按 AST 先序遍历顺序排列。

声明位置本身不输出 Binding；只有名称使用点输出。

未定义名称没有 Binding，只产生诊断。

## 6. Expression Type

```text
E|<start>|<end>|<type-id>
```

对每个表达式节点输出一条，按 AST 先序遍历顺序排列。

规则：

- 出错表达式使用 ErrorType；
- Group 使用内部表达式类型；
- 赋值表达式使用目标类型；
- 调用使用函数返回类型；
- 比较和逻辑表达式使用 bool；
- `int` 与 `double` 混合算术结果为 double。

## 7. Diagnostic

```text
D|<code>|<start>|<end>|<escaped-message>
```

Code 见 `BOOTSTRAP_2.md` 的 BS0001～BS0016。

差分要求：

- code、primary span、message 一致；
- 按发现顺序输出；
- 首版不输出 secondary labels 与 notes；
- warning 与 error 若未来并存，另加 severity 字段并升级协议版本，首版全部为 error。

## 8. 最小验收样例

成功输入：factorial。

错误语料至少包括：

```candle
int bad(int value) {
    final int fixed = value;
    fixed = 1;
    missing = 2;
    if (value) { return true; }
}
```

必须稳定覆盖：

- BS0005 immutable 赋值；
- BS0004 未定义名称；
- BS0011 条件非 bool；
- BS0013 return 类型错误；
- BS0014 可能不返回。
## 9. 下标运算符增量

Bootstrap Semantic 将下标统一绑定到运算符协议：

- `object[index]` 查找带 `@operator` 的 `__get__`；
- `object[index] = value` 查找带 `@operator` 的 `__set__`；
- `__get__` 接收一个参数，其返回类型是下标表达式类型；
- `__set__` 接收索引和值两个参数，且必须返回 `void`；
- 运算符可从父类继承；普通同名方法不参与分派；
- `String`、`List<T>`、`Map<K,V>` 是协议的内建实现。

Stable dump 不新增记录种类；方法参数与 operator 标记仅作为内部检查元数据。
