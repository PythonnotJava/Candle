fn collect_strings(module: &Module) -> HashMap<String, usize> {
    let mut strings = HashMap::new();
    for instruction in module
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
    {
        if let Instruction::ConstString { value, .. } = instruction {
            let next = strings.len();
            strings.entry(value.clone()).or_insert(next);
        }
    }
    strings
}

fn local_type(function: &Function, id: LocalId) -> Result<CirType, CodegenError> {
    function
        .locals
        .get(id as usize)
        .map(|local| local.ty)
        .ok_or_else(|| error(format!("invalid local id {id}")))
}

fn value_type(function: &Function, id: ValueId) -> Result<CirType, CodegenError> {
    function
        .value_types
        .get(id as usize)
        .copied()
        .ok_or_else(|| error(format!("invalid value id {id}")))
}

fn is_gc_reference(ty: CirType) -> bool {
    matches!(
        ty,
        CirType::String | CirType::Object(_) | CirType::Ptr | CirType::Function | CirType::Nullable(_)
    )
}

fn llvm_zero(ty: CirType) -> &'static str {
    match ty {
        CirType::Double => "0.0",
        CirType::String | CirType::Object(_) | CirType::Ptr | CirType::Function | CirType::Nullable(_) => "null",
        CirType::Void => "zeroinitializer",
        _ => "0",
    }
}

fn llvm_type(ty: CirType) -> &'static str {
    match ty {
        CirType::Int => "i64",
        CirType::Double => "double",
        CirType::Bool => "i1",
        CirType::Char => "i32",
        CirType::String | CirType::Object(_) | CirType::Ptr | CirType::Function | CirType::Nullable(_) => "ptr",
        CirType::Void => "void",
    }
}

fn llvm_align(ty: CirType) -> u8 {
    match ty {
        CirType::Bool => 1,
        CirType::Char => 4,
        _ => 8,
    }
}

fn native_function_name(name: &str) -> &str {
    if name == "main" { "candle_main" } else { name }
}

fn llvm_symbol(name: &str) -> String {
    if name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$'))
    {
        name.into()
    } else {
        format!("\"{}\"", escape_llvm_name(name))
    }
}

fn escape_llvm_name(value: &str) -> String {
    value.replace('\\', "\\5C").replace('"', "\\22")
}

fn escape_llvm_bytes(bytes: &[u8]) -> String {
    let mut output = String::new();
    for byte in bytes {
        if (0x20..=0x7e).contains(byte) && !matches!(*byte, b'"' | b'\\') {
            output.push(*byte as char);
        } else {
            write!(output, "\\{byte:02X}").unwrap();
        }
    }
    output
}

fn llvm_float(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.17e}")
    } else {
        format!("0x{:016X}", value.to_bits())
    }
}

