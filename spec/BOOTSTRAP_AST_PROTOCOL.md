# Bootstrap AST 稳定协议

状态：Bootstrap 1 冻结

## 1. 节点格式

```text
A|depth|kind|start|end|text
```

节点按先序遍历输出。`start/end` 是 UTF-8 字节偏移。

## 2. Kind ID

| ID | 名称 | text | children |
|---:|---|---|---|
| 0 | CompilationUnit | 空 | declarations |
| 1 | FunctionDeclaration | 函数名；非普通同步模式追加 `:async/:sync*/:async*` | return type, type parameters, parameters, body |
| 2 | Parameter | 普通为名称；named 为 `named:name`；required named 为 `required:name` | type, default value（可选） |
| 3 | TypeRef | 类型名；nullable 追加 `?` | type arguments |
| 4 | Block | 空 | statements |
| 5 | VariableStatement | binding 名称：`alias/final/const/mutable` | type（可选）, name, initializer（可选） |
| 6 | ExpressionStatement | 空 | expression |
| 7 | ReturnStatement | 空 | value（可选） |
| 8 | Name | 名称文本 | 空 |
| 9 | IntegerLiteral | 原始文本 | 空 |
| 10 | FloatLiteral | 原始文本 | 空 |
| 11 | BoolLiteral | `true`/`false` | 空 |
| 12 | StringLiteral | 原始源码文本 | 空 |
| 13 | CharacterLiteral | 原始源码文本 | 空 |
| 14 | NullLiteral | `null` | 空 |
| 15 | GroupExpression | 空 | expression |
| 16 | UnaryExpression | 操作符文本 | operand |
| 17 | BinaryExpression | 操作符文本 | left, right |
| 18 | CallExpression | 空 | callee, arguments |
| 19 | IfStatement | 空 | condition, then block, else statement（可选） |
| 20 | MemberExpression | 成员名 | object |
| 21 | IndexExpression | 空 | object, index |
| 22 | PostfixExpression | 操作符文本 | operand |
| 23 | AssignmentExpression | 操作符文本 | target, value |
| 24 | BreakStatement | 空 | 空 |
| 25 | ForStatement | 空 | initializer（可选）, condition（可选）, increment（可选）, body |
| 26 | ListLiteral | 空 | elements |
| 27 | MapLiteral | 空 | 交替排列的 key, value |
| 28 | SafeMemberExpression | 成员名 | object |
| 29 | SafeIndexExpression | 空 | object, index |
| 30 | TypeAssertExpression | 空 | expression, target type |
| 31 | NullCoalesceExpression | 空 | left, right |
| 32 | ConditionalExpression | 空 | condition, then expression, else expression |
| 33 | WhenStatement | 空 | condition, body |
| 34 | ForEachStatement | 同步为空，异步为 `async` | variable type, variable Name, iterable, body |
| 35 | FormattedString | 完整原始字面量 | 按出现顺序排列的 interpolation expressions |
| 36 | NamedArgument | 参数名 | value |
| 37 | LambdaExpression | `sync/async/sync*/async*`，表达式体追加 `:expr` | parameters, body |
| 38 | TypeParameter | 参数名 | 空 |
| 39 | Annotation | 注解名 | arguments |
| 40 | ClassDeclaration | 普通为类名，修饰类为 `final:name` / `ellipsis:name` | type parameters, superclass（可选）, interfaces, fields, constructors, methods |
| 41 | FieldDeclaration | `visibility:static/instance:binding:getter/field:name` | annotations, type, initializer（可选） |
| 42 | ConstructorDeclaration | `visibility:name`，默认构造 name 为空 | parameters, super arguments, body |
| 43 | FieldConstructorParameter | 字段名 | 空 |
| 44 | MethodDeclaration | `visibility:static/instance` | annotations, FunctionDeclaration |
| 45 | TypeApplyExpression | 空 | callee, type arguments |
| 46 | ThrowStatement | 空 | value |
| 47 | TryStatement | 空 | try body, catch clauses, final block（可选） |
| 48 | CatchClause | 异常变量名 | exception type（可选）, body |
| 49 | YieldStatement | 空 | value |
| 50 | AwaitExpression | 空 | expression |
| 51 | ParallelStatement | 空 | sections |
| 52 | ParallelSection | `section` / `implicit` | delayed signal Name nodes, body |
| 53 | SignalStatement | 信号名 | body |
| 54 | ParallelForStatement | 空 | initializer（可选）, condition（可选）, increment（可选）, body |
| 55 | ImportDeclaration | `path:all/only/except` | alias Name（可选）, selection Name nodes |
| 56 | ExportDeclaration | `all/only/except` | selection Name nodes |
| 57 | TypeAliasDeclaration | 别名 | target type |
| 58 | ExtensionDeclaration | `reflect` | target type, fields, methods |
| 59 | EllipsisStatement（已废弃，保留编号不复用） | 空 | 空 |
| 60 | ConstExpression | 空 | expression |
| 61 | ContinueStatement | 空 | 空 |

## 3. 名称和变量声明

变量节点 children 固定顺序：

```text
[type?] -> Name -> [initializer?]
```

是否存在显式类型由 `text` 判断：

- `alias`：无显式类型
- `final` / `const`：可能有显式类型
- `mutable`：必须有显式类型

## 4. 表达式优先级

从低到高：

1. `||`
2. `&&`
3. `|`
4. `^`
5. `&`
6. `== !=`
7. `< <= > >=`
8. `<< >> >>>`
9. `+ -`
10. `* / %`
11. unary `! ~ + - ++ --`
12. member/index/call/postfix

额外优先级关系：

- `assert Type` 与 `??` 高于条件表达式及赋值
- `??` 右结合
- 条件表达式 `condition ? then : else` 右结合
- 赋值及复合赋值优先级最低，且为右结合
- 二元操作符左结合

## 5. 转义

`text` 字段按顺序转义：

- `\\` -> `\\\\`
- 换行 -> `\\n`
- 回车 -> `\\r`
- `|` -> `\\|`

首版差分用例避免在名称和操作符中出现需要转义的字符；字符串字面量保留原始源码文本并执行上述转义。

## 6. 诊断

```text
D|code|start|end|message
```

Bootstrap Parser 使用：

- `BP0001`：缺少期望 Token
- `BP0002`：当前 Token 不能开始表达式
- `BP0003`：无法识别的顶层声明
- `BP0004`：错误恢复跳过 Token
