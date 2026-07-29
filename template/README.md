# Candle 编程语言模板文件

本目录包含 Candle 编程语言的完整语法和 API 模板，帮助开发者快速学习和使用 Candle 语言。

## 📚 模板文件列表

### 1. **01_keywords.candle** - 关键字模板
展示 Candle 语言的所有关键字及其用法：
- 类型关键字：`int`, `double`, `bool`, `char`, `String`
- 控制流：`if`, `else`, `while`, `for`, `break`, `continue`
- 函数：`return`, `void`
- 类和继承：`class`, `inherit`, `super`, `this`
- 访问修饰符：`public`, `private`, `static`, `final`
- 异常处理：`try`, `catch`, `finally`, `throw`
- 其他：`null`, `new`, `interface`, `implements`, `extension`, `import`, `export`

### 2. **02_operators.candle** - 运算符模板
展示所有运算符和符号的使用：
- 算术运算符：`+`, `-`, `*`, `/`, `%`
- 比较运算符：`==`, `!=`, `>`, `<`, `>=`, `<=`
- 逻辑运算符：`&&`, `||`, `!`
- 位运算符：`&`, `|`, `^`, `~`, `<<`, `>>`
- 赋值运算符：`=`, `+=`, `-=`, `*=`, `/=`, `%=`
- 自增自减：`++`, `--`
- 三元运算符：`? :`
- 空值运算符：`??`, `??=`, `?.`
- 其他符号：`.`, `[]`, `()`, `{}`, `:`, `;`, `,`

### 3. **03_annotations.candle** - 注解模板
展示所有内置注解的使用方法：
- `@builtin` - 标记运行时实现的函数
- `@operator` - 运算符重载
- `@deprecated` - 标记废弃代码
- `@override` - 标记重写方法
- 其他可能的注解：`@async`, `@parallel`, `@inline`, `@pure`, `@test`

### 4. **04_classes.candle** - 类和继承模板
展示面向对象编程特性：
- 基础类定义
- 构造函数
- 静态成员和方法
- Final 不可变字段
- 单继承和多层继承
- 接口定义和实现
- 抽象类模拟
- 类型扩展（Extension）
- 访问控制（public/private）
- 泛型类
- 多态

### 5. **05_generics.candle** - 泛型模板
展示泛型编程特性：
- 泛型类
- 多类型参数泛型
- 泛型函数
- 泛型接口
- 泛型容器：Stack, Queue, Tree
- Optional/Result 类型模式
- 嵌套泛型
- 类型约束

### 6. **06_exceptions.candle** - 异常处理模板
展示异常处理机制：
- Try-Catch-Finally 结构
- 抛出异常（throw）
- 自定义异常类
- 多个 Catch 块
- 异常传播
- 重新抛出异常
- 资源清理模式
- 异常处理最佳实践

### 7. **07_stdlib_api.candle** - 标准库 API 模板
展示内置类型和标准库的使用：
- **List API** - 动态数组操作
- **Map API** - 键值映射
- **Set API** - 无重复集合
- **String API** - 字符串操作
- **Math API** - 数学函数库
- **Object API** - 对象基类
- **Iterator API** - 迭代器
- **Type API** - 类型反射
- 常用工具函数

### 8. **08_lambda_functional.candle** - Lambda 和函数式编程模板
展示函数式编程特性：
- Lambda 表达式语法
- 高阶函数：map, filter, reduce
- 闭包和变量捕获
- 函数工厂
- 柯里化（Currying）
- 函数组合
- 递归 Lambda
- 函数式工具库
- 数据处理管道

## 🚀 使用方法

### 1. 查看模板
直接打开对应的 `.candle` 文件查看示例代码和注释说明。

### 2. 编译模板
使用 Candle 编译器编译模板文件：
```bash
candlec build template/01_keywords.candle
```

### 3. 运行模板
直接运行模板文件查看输出：
```bash
candlec run template/01_keywords.candle
```

### 4. 作为参考
在编写 Candle 代码时，参考这些模板文件了解正确的语法和用法。

## 📖 学习路径

**初学者建议按以下顺序学习：**

1. **01_keywords.candle** - 了解基础语法和关键字
2. **02_operators.candle** - 掌握运算符使用
3. **07_stdlib_api.candle** - 熟悉标准库 API
4. **04_classes.candle** - 学习面向对象编程
5. **06_exceptions.candle** - 理解异常处理
6. **05_generics.candle** - 掌握泛型编程
7. **08_lambda_functional.candle** - 学习函数式编程
8. **03_annotations.candle** - 了解高级特性

## 💡 代码风格建议

### 命名约定
- **类名**：使用 PascalCase（大驼峰）- `MyClass`, `PersonInfo`
- **函数名**：使用 camelCase（小驼峰）- `calculateSum`, `getUserName`
- **变量名**：使用 camelCase - `userName`, `totalCount`
- **常量名**：使用 UPPER_SNAKE_CASE - `MAX_SIZE`, `DEFAULT_VALUE`
- **泛型参数**：使用单个大写字母 - `T`, `K`, `V`, `E`, `R`

### 缩进和格式
- 使用 **4 个空格** 缩进（不使用制表符）
- 左花括号 `{` 放在同一行
- 右花括号 `}` 单独一行
- 运算符两侧加空格：`a + b` 而非 `a+b`
- 逗号后面加空格：`func(a, b)` 而非 `func(a,b)`

### 注释规范
- 使用 `///` 进行文档注释（类、函数、字段）
- 使用 `//` 进行单行注释
- 使用 `/* */` 进行多行注释
- 为公开 API 编写详细的文档注释

## 🔧 常见编程模式

### 1. 构建器模式
```candle
class Builder {
    String name;
    int age;
    
    Builder setName(String name) {
        this.name = name;
        return this;
    }
    
    Builder setAge(int age) {
        this.age = age;
        return this;
    }
    
    Person build() {
        return Person(this.name, this.age);
    }
}
```

### 2. 单例模式
```candle
class Singleton {
    static Singleton? instance = null;
    
    private Singleton() {
    }
    
    static Singleton getInstance() {
        if (Singleton.instance == null) {
            Singleton.instance = Singleton();
        }
        return Singleton.instance;
    }
}
```

### 3. 工厂模式
```candle
class ShapeFactory {
    static Shape createShape(String type) {
        if (type == "circle") {
            return Circle();
        } else if (type == "square") {
            return Square();
        }
        return null;
    }
}
```

### 4. 观察者模式
```candle
interface Observer {
    void update(String message);
}

class Subject {
    List<Observer> observers;
    
    void attach(Observer observer) {
        this.observers.add(observer);
    }
    
    void notify(String message) {
        for (Observer obs in this.observers) {
            obs.update(message);
        }
    }
}
```

## ⚠️ 注意事项

1. **Candle 语言特性支持**
   - 部分模板中的功能可能需要特定的编译器版本
   - 某些高级特性（如 async/await）可能尚未完全实现
   - 参考实际编译器文档确认功能可用性

2. **性能考虑**
   - 泛型可能有运行时开销
   - 过度使用闭包可能影响性能
   - 异常处理有性能成本，避免用于正常流程控制

3. **内存管理**
   - Candle 使用垃圾回收（GC）
   - 避免循环引用导致内存泄漏
   - 及时释放大对象和资源

4. **并发编程**
   - 使用 `AtomicInt` 等原子类型进行线程安全操作
   - 注意共享状态的同步问题
   - 考虑使用不可变数据结构

## 📞 获取帮助

- 查看编译器帮助：`candlec help`
- 检查语法：`candlec check <file.candle>`
- 查看 LLVM IR：`candlec emit llvm <file.candle>`
- 查看 CIR：`candlec emit cir <file.candle>`

## 🎯 快速参考

### 编译和运行
```bash
# 编译
candlec build main.candle

# 运行
candlec run main.candle

# 指定输出文件
candlec build main.candle -o myapp.exe

# Release 构建
candlec build main.candle --release
```

### 主函数模板
```candle
int main() {
    print("Hello, Candle!\n");
    return 0;
}
```

---

**Candle 编程语言** - 现代、高效、类型安全的编程语言
