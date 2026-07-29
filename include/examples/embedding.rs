use candle::{Runtime, Value};

/// 演示如何在 Rust 应用中嵌入 Candle 脚本引擎
fn main() -> candle::Result<()> {
    println!("=== Candle 嵌入式脚本引擎示例 ===\n");

    let mut rt = Runtime::new();

    // 场景 1：配置脚本
    println!("--- 场景 1: 使用 Candle 作为配置语言 ---");
    let config_script = r#"
        // 应用配置
        String app_name = "MyApp";
        int port = 8080;
        bool debug_mode = true;

        // 数据库配置
        Map<String, String> db_config = Map<String, String>();
        db_config["host"] = "localhost";
        db_config["port"] = "5432";
        db_config["database"] = "mydb";
    "#;

    match rt.eval(config_script) {
        Ok(_) => println!("✓ 配置加载成功"),
        Err(e) => println!("配置加载失败: {}", e),
    }

    // 场景 2：业务规则引擎
    println!("\n--- 场景 2: 业务规则引擎 ---");
    let rules_script = r#"
        // 定义折扣规则
        int calculate_discount(int amount, bool is_vip) {
            if (is_vip) {
                if (amount > 1000) {
                    return 20; // VIP 大额订单 20% 折扣
                }
                return 10; // VIP 普通订单 10% 折扣
            }
            if (amount > 500) {
                return 5; // 普通用户大额订单 5% 折扣
            }
            return 0; // 无折扣
        }
    "#;

    match rt.eval(rules_script) {
        Ok(_) => println!("✓ 规则定义成功"),
        Err(e) => println!("规则定义失败: {}", e),
    }

    // 场景 3：插件系统
    println!("\n--- 场景 3: 插件系统 ---");
    let plugin_script = r#"
        // 用户提供的插件脚本
        class DataProcessor {
            String name;

            DataProcessor(this.name);

            String process(String data) {
                // 自定义数据处理逻辑
                return data + " (processed by " + name + ")";
            }
        }

        DataProcessor processor = DataProcessor("MyPlugin");
    "#;

    match rt.eval(plugin_script) {
        Ok(_) => println!("✓ 插件加载成功"),
        Err(e) => println!("插件加载失败: {}", e),
    }

    // 场景 4：表达式求值器
    println!("\n--- 场景 4: 动态表达式求值 ---");
    let expressions = vec![
        "2 + 3 * 4",
        "(10 + 5) / 3",
        "100 > 50",
    ];

    for expr in expressions {
        match rt.eval(expr) {
            Ok(result) => {
                print!("{} = ", expr);
                if let Ok(num) = result.as_int() {
                    println!("{}", num);
                } else if let Ok(b) = result.as_bool() {
                    println!("{}", b);
                } else {
                    println!("{:?}", result);
                }
            }
            Err(e) => println!("{} 错误: {}", expr, e),
        }
    }

    // 场景 5：Rust 与 Candle 互操作
    println!("\n--- 场景 5: Rust ↔ Candle 数据交换 ---");

    // Rust → Candle：传递数据
    println!("从 Rust 创建数据...");
    let rust_list = rt.create_list::<i64>();
    let mut list = rust_list.as_list()?;
    list.add(Value::int(100));
    list.add(Value::int(200));
    list.add(Value::int(300));
    println!("✓ 创建了包含 {} 个元素的列表", list.len());

    let rust_map = rt.create_map::<String, i64>();
    let mut map = rust_map.as_map()?;
    map.set_str("x", Value::int(10));
    map.set_str("y", Value::int(20));
    println!("✓ 创建了包含 {} 个键值对的映射", map.len());

    // Candle → Rust：获取数据
    println!("\n从 Candle 读取数据...");
    if let Ok(val) = map.get_str("x") {
        if let Ok(num) = val.as_int() {
            println!("✓ 读取到 x = {}", num);
        }
    }

    // 场景 6：错误处理
    println!("\n--- 场景 6: 错误处理 ---");

    // 类型错误
    let int_val = Value::int(42);
    match int_val.as_string() {
        Ok(_) => println!("不应该成功"),
        Err(e) => println!("预期的类型错误: {}", e),
    }

    // 索引越界
    let empty_list = rt.create_list::<i64>();
    let list = empty_list.as_list()?;
    match list.get(0) {
        Ok(_) => println!("不应该成功"),
        Err(e) => println!("预期的索引越界: {}", e),
    }

    // 键不存在
    let empty_map = rt.create_map::<String, i64>();
    let map = empty_map.as_map()?;
    match map.get_str("nonexistent") {
        Ok(_) => println!("不应该成功"),
        Err(e) => println!("预期的键不存在错误: {}", e),
    }

    println!("\n=== 嵌入示例完成 ===");
    println!("\n💡 使用建议：");
    println!("  1. 将 Candle 用作配置语言，替代 JSON/TOML");
    println!("  2. 构建业务规则引擎，让非程序员编写规则");
    println!("  3. 提供插件系统，允许用户自定义行为");
    println!("  4. 动态表达式求值，无需重新编译");
    println!("  5. 脚本化测试和自动化任务");

    Ok(())
}
