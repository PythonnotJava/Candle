# Candle 的 65 个魔法方法

Candle 通过 `@operator` 把公开实例方法绑定到表达式。下面的类只实现了加法、右侧加法、相等和字符串转换。运行时还可以直接使用 `+=`、`!=` 和插值。

```candle
class Count {
    int n;
    Count(this.n);
    @operator Count __add__(int v) => Count(this.n + v);
    @operator Count __radd__(int v) => Count(v + this.n);
    @operator bool __eq__(Count other) => this.n == other.n;
    @operator String __str__() => this.n.toString();
}

int main() {
    Count n = 2 + Count(3);
    n += 4;
    if (n != Count(9)) { return 1; }
    print(f"count={n}");
    return 0;
}
```

只有带注解的方法参与重载。继承时从最近的声明开始查找。子类同名普通方法会遮蔽基类的重载，仍可显式调用。除 `__call__` 外，表中的方法都采用同步、固定数量的位置参数，不能设默认值。`__set__` 必须返回 `void`，`__call__` 可返回 `void`，其余方法必须有返回值。

## 算术、位运算和写回

每个方法接收一个参数。对于 `a - b`，先找接受 `b` 的 `a.__sub__`，再找接受 `a` 的 `b.__rsub__`。反向分派仍然先求值左操作数。

| 运算 | 左侧方法 | 右侧方法 | 复合赋值 | 优先调用 |
|---|---|---|---|---|
| `+` | `__add__` | `__radd__` | `+=` | `__iadd__` |
| `-` | `__sub__` | `__rsub__` | `-=` | `__isub__` |
| `*` | `__mul__` | `__rmul__` | `*=` | `__imul__` |
| `/` | `__div__` | `__rdiv__` | `/=` | `__idiv__` |
| `%` | `__mod__` | `__rmod__` | `%=` | `__imod__` |
| `**` | `__pow__` | `__rpow__` | `**=` | `__ipow__` |
| `~/` | `__floordiv__` | `__rfloordiv__` | `~/=` | `__ifloordiv__` |
| `&` | `__and__` | `__rand__` | `&=` | `__iand__` |
| `\|` | `__or__` | `__ror__` | `\|=` | `__ior__` |
| `^` | `__xor__` | `__rxor__` | `^=` | `__ixor__` |
| `<<` | `__lshift__` | `__rlshift__` | `<<=` | `__ilshift__` |
| `>>` | `__rshift__` | `__rrshift__` | `>>=` | `__irshift__` |
| `>>>` | `__urshift__` | `__rurshift__` | `>>>=` | `__iurshift__` |

`a += b` 优先使用能接收 `b` 的 `__iadd__`，找不到时按 `a + b` 解析。两条路径都将结果写回 `a`，返回类型必须可赋给原位置。字段接收者和下标表达式各求值一次。若运算抛出异常，写回不会执行。方法本身已经做过的修改仍然保留。

| 写法 | 方法 | 规则 |
|---|---|---|
| `-x`、`+x` | `__neg__()`、`__pos__()` | 一元负号、正号 |
| `!x`、`~x` | `__not__()`、`__invert__()` | 逻辑非、按位取反 |
| `++x`、`x++` | `__inc__()` | 返回值写回，前缀取新值，后缀取原值 |
| `--x`、`x--` | `__dec__()` | 同上，原值是原引用，不会深复制对象 |
| `x[i]` | `__get__(i)` | 返回元素 |
| `x[i] = v` | `__set__(i, v)` | 读改写时，索引类型和元素类型必须与读取方法匹配 |

短路逻辑 `&&`、`||`、空值合并 `??` 和后缀空断言 `x!` 仍使用语言本身的语义。

## 比较和符号约束

| 写法 | 左侧方法 | 右侧方法 |
|---|---|---|
| `a == b` | `__eq__` | `__eq__` |
| `a != b` | `__ne__` | `__ne__` |
| `a < b` | `__lt__` | `__gt__` |
| `a <= b` | `__le__` | `__ge__` |
| `a > b` | `__gt__` | `__lt__` |
| `a >= b` | `__ge__` | `__le__` |

六种方法各接收一个参数。优先使用匹配的显式实现。若只实现返回 `bool` 的 `__eq__` 或 `__ne__`，另一种运算可取反得到。普通对象默认按身份比较。与 `null` 做相等或不等比较时仍检查空值。

比较也可以返回自定义类型。例如 [Solver](../pkgs/sciple/MODEL.md) 中的 `Expr` 返回 `Constraint`。创建约束和加入模型可以分开写。

```candle
Constraint capacity = 2 * x + y <= 8;
m.addConstraint(capacity);
m.addConstraint(x ** 2.0 * y >= 18.0);
```

`if`、`when` 和逻辑条件要求 `bool`，符号结果不能自动转为真假。连续变量的严格比较和不等约束需要在 `addConstraint` 中指定 `separation`，详见[建模规则](../pkgs/sciple/MODEL.md#约束与-panum)。

## 调用、转换、容器和文本

| 方法 | 触发方式 | 返回值 |
|---|---|---|
| `__call__(...)` | `x(...)`，支持零个或多个参数，静态可确定的目标支持默认值和命名参数 | 由方法声明决定 |
| `__len__()` | `len(x)`、`x.length` | `int` |
| `__contains__(v)` | `v in x`、`x.contains(v)`、`contains(x, v)` | `bool` |
| `__int__()` | `int(x)`、`x.toInt()` | `int` |
| `__double__()` | `double(x)`、`x.toDouble()` | `double` |
| `__bool__()` | `bool(x)`、`x.toBool()` | `bool` |
| `__str__()` | `str(x)`、`String(x)`、`x.toString()`、`print(x)`、字符串拼接 | `String` |
| `__repr__()` | `repr(x)`、`x.repr()` | `String` |
| `__format__(String spec)` | `format(x, "hi")`、`x.format("hi")`、`f"{x:hi}"` | `String` |
| `__hash__()` | `hash(x)`、`x.hashCode` | `int` |
| `__iter__()` | `iter(x)`、`x.iterator()`、同步 `for (T v in x)` | 可迭代值或游标 |
| `__next__()` | `next(cursor)`、`cursor.next()`、循环推进 | `bool` 配合 `current` 或 `T?` |

这些函数名没有成为关键字。已有同名函数和显式成员优先于对应的简写。无格式说明的 `f"{x}"` 优先传空字符串给 `__format__`，其次调用 `__str__`。格式文本由类自己解释。定义 `__hash__` 可以显式取得哈希值，内置 `Map` 和 `Set` 的键匹配规则保持原样。

同步循环只调用一次 `__iter__`。它可以直接返回列表等可迭代值，也可以返回游标。游标有两种写法。

- 返回 `bool` 的 `__next__()` 或公开的 `moveNext()` 表示是否还有元素。返回真时，循环读取公开实例字段 `current`。
- 返回 `T?` 的 `__next__()` 直接给出元素。`null` 表示结束，`0`、`false` 等是有效元素。要遍历含空值的集合，使用第一种写法。

可运行的完整例子见[算术与写回](../examples/operator_arithmetic.candle)、[调用与迭代](../examples/operator_protocols.candle)以及[符号约束](../examples/sciple_symbolic.candle)。
