#[derive(Debug, Clone)]
pub struct FunctionInfo {
    pub return_type: Type,
    pub parameters: Vec<Type>,
    pub span: Span,
    pub builtin: bool,
    pub is_static: bool,
    pub visibility: Visibility,
    pub owner: Option<String>,
    pub is_operator: bool,
}

#[derive(Debug, Default)]
pub struct SemanticResult {
    pub diagnostics: Vec<Diagnostic>,
    pub functions: HashMap<String, FunctionInfo>,
    pub classes: HashMap<String, ClassInfo>,
}

#[derive(Debug, Clone)]
pub struct ClassInfo {
    pub is_final: bool,
    pub superclass: Option<String>,
    pub interfaces: Vec<String>,
    pub type_parameters: Vec<String>,
    pub fields: HashMap<String, FieldInfo>,
    pub methods: HashMap<String, FunctionInfo>,
    pub constructors: Vec<Vec<Type>>,
    pub constructor_visibilities: Vec<Visibility>,
    pub span: Span,
}

#[derive(Debug, Clone, Default)]
struct ExtensionInfo {
    fields: HashMap<String, FieldInfo>,
    methods: HashMap<String, FunctionInfo>,
}

#[derive(Debug, Clone)]
pub struct FieldInfo {
    pub ty: Type,
    pub mutable: bool,
    pub is_static: bool,
    pub is_getter: bool,
    pub visibility: Visibility,
    pub owner: Option<String>,
    pub span: Span,
}

pub fn check(unit: &CompilationUnit) -> SemanticResult {
    Checker::new().check(unit, true).0
}

/// Resolve operator protocols against the actual receiver types, then
/// materialize method calls in the same unit consumed by either backend.
pub fn check_and_lower(unit: &mut CompilationUnit) -> SemanticResult {
    check_module_and_lower(unit, true)
}

/// A library may omit main, but an explicitly declared main must still be valid.
pub fn check_module_and_lower(unit: &mut CompilationUnit, executable: bool) -> SemanticResult {
    let (semantic, plans) = Checker::new().check(unit, executable);
    if !semantic
        .diagnostics
        .iter()
        .any(|d| d.severity == candle_diagnostics::Severity::Error)
    {
        plans.apply(unit);
    }
    semantic
}

#[derive(Debug, Clone, PartialEq)]
enum ConstValue {
    Int(i64),
    Double(f64),
    Bool(bool),
    Char(char),
    String(String),
    Null,
    /// A validated immutable const construction. Runtime construction still
    /// uses the ordinary constructor pipeline.
    Object,
}

#[derive(Debug, Clone)]
struct VariableInfo {
    ty: Type,
    mutable: bool,
    constant: Option<ConstValue>,
    span: Span,
}

#[derive(Debug, Clone)]
struct DeprecationInfo {
    message: Option<String>,
    span: Span,
}

struct Checker {
    protocols: protocols::Plans,
    diagnostics: Vec<Diagnostic>,
    functions: HashMap<String, FunctionInfo>,
    classes: HashMap<String, ClassInfo>,
    extensions: HashMap<Type, ExtensionInfo>,
    deprecated_fields: HashMap<(String, String), DeprecationInfo>,
    deprecated_methods: HashMap<(String, String), DeprecationInfo>,
    deprecated_extension_fields: HashMap<(Type, String), DeprecationInfo>,
    deprecated_extension_methods: HashMap<(Type, String), DeprecationInfo>,
    scopes: Vec<HashMap<String, VariableInfo>>,
    current_return_type: Type,
    current_function_mode: FunctionMode,
    current_yield_type: Option<Type>,
    current_class: Option<String>,
    type_parameters: Vec<HashMap<String, Type>>,
    loop_depth: usize,
    parallel_depth: usize,
    section_depth: usize,
}

