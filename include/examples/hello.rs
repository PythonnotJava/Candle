use candle::{Runtime, Value};

fn main() -> candle::Result<()> {
    println!("=== Candle Rust API 示例 ===\n");

    // 创建运行时
    let mut rt = Runtime::new();
    println!("✓ 运行时创建成功");

    // 测试字符串
    println!("\n--- 字符串操作 ---");
    let s = Value::string("Hello, Candle!");
    let candle_str = s.as_string()?;
    println!("字符串: {}", candle_str);
    println!("长度: {}", candle_str.len());
    println!("是否为空: {}", candle_str.is_empty());

    let sub = candle_str.substring(0, 5)?;
    println!("子串 [0:5]: {}", sub);

    println!("包含 'Candle': {}", candle_str.contains("Candle"));
    println!("以 'Hello' 开头: {}", candle_str.starts_with("Hello"));
    println!("以 '!' 结尾: {}", candle_str.ends_with("!"));

    // 测试列表
    println!("\n--- 列表操作 ---");
    let list = rt.create_list::<i64>();
    let mut candle_list = list.as_list()?;

    candle_list.add(Value::int(10));
    candle_list.add(Value::int(20));
    candle_list.add(Value::int(30));

    println!("列表长度: {}", candle_list.len());
    println!("是否为空: {}", candle_list.is_empty());

    for (i, val) in candle_list.iter().enumerate() {
        if let Ok(num) = val.as_int() {
            println!("列表[{}] = {}", i, num);
        }
    }

    println!("包含 20: {}", candle_list.contains(&Value::int(20)));
    println!("包含 99: {}", candle_list.contains(&Value::int(99)));

    // 测试映射
    println!("\n--- 映射操作 ---");
    let map = rt.create_map::<String, i64>();
    let mut candle_map = map.as_map()?;

    candle_map.set_str("Alice", Value::int(30));
    candle_map.set_str("Bob", Value::int(25));
    candle_map.set_str("Charlie", Value::int(35));

    println!("映射长度: {}", candle_map.len());
    println!("是否为空: {}", candle_map.is_empty());

    if let Ok(age) = candle_map.get_str("Alice") {
        if let Ok(num) = age.as_int() {
            println!("Alice 的年龄: {}", num);
        }
    }

    println!("包含键 'Bob': {}", candle_map.contains_str("Bob"));
    println!("包含键 'David': {}", candle_map.contains_str("David"));

    // 测试值类型
    println!("\n--- 值类型测试 ---");
    let null_val = Value::null();
    let bool_val = Value::bool(true);
    let int_val = Value::int(42);
    let str_val = Value::string("test");

    println!("null 值类型: {:?}", null_val.value_type());
    println!("bool 值类型: {:?}", bool_val.value_type());
    println!("int 值类型: {:?}", int_val.value_type());
    println!("string 值类型: {:?}", str_val.value_type());

    println!("\nis_null: {}", null_val.is_null());
    println!("is_bool: {}", bool_val.is_bool());
    println!("is_int: {}", int_val.is_int());
    println!("is_string: {}", str_val.is_string());

    println!("\n=== 所有测试完成 ===");
    Ok(())
}
