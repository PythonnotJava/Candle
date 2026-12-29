fn is_reference_type(ty: CirType) -> bool {
    matches!(ty, CirType::String | CirType::Object(_) | CirType::Ptr | CirType::Nullable(_))
}

// A callable has its own conversion rules, but its representation is a
// managed closure. Trace it in fields, captures, containers and generators.
fn is_gc_reference(ty: CirType) -> bool {
    is_reference_type(ty) || ty == CirType::Function
}

fn cir_type_mangle(ty: CirType, classes: &HashMap<String, ClassLayout>) -> String {
    match ty {
        CirType::Int => "int".into(),
        CirType::Double => "double".into(),
        CirType::Bool => "bool".into(),
        CirType::Char => "char".into(),
        CirType::String => "String".into(),
        CirType::Object(3) | CirType::Ptr => "Object".into(),
        CirType::Nullable(_) => format!("{}{}", candle_ast::NULLABLE_TYPE_PREFIX, cir_type_mangle(ty.non_nullable(), classes)),
        CirType::Object(id) => classes
            .values()
            .find(|class| class.id == id)
            .map(|class| class.name.clone())
            .unwrap_or_else(|| "Object".into()),
        CirType::Void | CirType::Function => "Object".into(),
    }
}

fn prelude_map_types(name: &str, classes: &HashMap<String, u32>) -> Option<(CirType, CirType)> {
    let suffix = name.strip_prefix("Map__")?;
    let mut parts = suffix.splitn(2, "__");
    let key = parts.next()?;
    let value = parts.next()?;
    Some((prelude_argument(key, classes), prelude_argument(value, classes)))
}

fn prelude_element_type(name: &str, classes: &HashMap<String, u32>) -> Option<CirType> {
    let suffix = name
        .strip_prefix("List__")
        .or_else(|| name.strip_prefix("Iterator__"))
        .or_else(|| name.strip_prefix("Iterable__"))
        .or_else(|| name.strip_prefix("Future__"))
        .or_else(|| name.strip_prefix("Stream__"))
        .or_else(|| name.strip_prefix("Set__"))?;
    Some(prelude_argument(suffix, classes))
}

fn prelude_argument(name: &str, classes: &HashMap<String, u32>) -> CirType {
    if let Some(inner) = name.strip_prefix(candle_ast::NULLABLE_TYPE_PREFIX) {
        return prelude_argument(inner, classes).nullable();
    }
    match name {
        "int" => CirType::Int,
        "double" => CirType::Double,
        "bool" => CirType::Bool,
        "char" => CirType::Char,
        "String" => CirType::String,
        "Object" => CirType::Object(3),
        other => classes
            .get(other)
            .copied()
            .map(CirType::Object)
            .unwrap_or(CirType::Ptr),
    }
}

pub(super) fn generator_reference_mask(locals: &[Local]) -> u64 {
    // Function values are managed closure objects too. A generator may keep
    // one alive across a yield, so its frame slot must be traced by the GC.
    locals
        .iter()
        .filter(|local| local.id < 64 && is_gc_reference(local.ty))
        .fold(0u64, |mask, local| mask | (1u64 << local.id))
}

fn generator_element_type(
    ty: &TypeRef,
    classes: &HashMap<String, u32>,
) -> Result<CirType, LowerError> {
    if let Some(element) = ty.arguments.first() {
        return lower_type_with_classes(element, classes);
    }
    prelude_element_type(&ty.name.text, classes)
        .ok_or_else(|| error("generator return type requires an element type"))
}

fn lower_type_with_classes(
    ty: &TypeRef,
    classes: &HashMap<String, u32>,
) -> Result<CirType, LowerError> {
    if let Some(id) = classes.get(&ty.name.text) {
        return Ok(CirType::Object(*id));
    }
    lower_type(ty)
}

fn lower_type(ty: &TypeRef) -> Result<CirType, LowerError> {
    let scalar = match ty.name.text.as_str() {
        "int" => CirType::Int,
        "double" => CirType::Double,
        "bool" => CirType::Bool,
        "char" => CirType::Char,
        "String" => CirType::String,
        "void" => CirType::Void,
        "Function" => CirType::Function,
        "__Cell" => CirType::Ptr,
        other => return Err(error(format!("unsupported CIR type `{other}`"))),
    };
    Ok(if ty.nullable { scalar.nullable() } else { scalar })
}
