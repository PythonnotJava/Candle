//! Abstract syntax tree for the executable Candle MVP.

use candle_source::Span;

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct CompilationUnit {
    pub imports: Vec<ImportDeclaration>,
    pub exports: Option<ExportDeclaration>,
    pub declarations: Vec<Declaration>,
    pub documentation: Vec<DocComment>,
    pub span: Span,
}

/// Bound by source identity, so same-spelled locals, imports and renamed
/// specializations never share documentation by accident.
#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocComment {
    /// Name span, or the whole declaration for an unnamed constructor.
    pub declaration: Span,
    pub span: Span,
    pub text: std::sync::Arc<str>,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ImportDeclaration {
    pub path: Vec<Name>,
    pub alias: Option<Name>,
    pub selection: ImportSelection,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub enum ImportSelection {
    All,
    Only(Vec<Name>),
    Except(Vec<Name>),
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ExportDeclaration {
    pub selection: ExportSelection,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub enum ExportSelection {
    All,
    Only(Vec<Name>),
    Except(Vec<Name>),
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub enum Declaration {
    Function(FunctionDeclaration),
    Class(ClassDeclaration),
    TypeAlias(TypeAliasDeclaration),
    Extension(ExtensionDeclaration),
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ExtensionDeclaration {
    pub target: TypeRef,
    pub fields: Vec<FieldDeclaration>,
    pub methods: Vec<MethodDeclaration>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct TypeAliasDeclaration {
    pub name: Name,
    pub target: TypeRef,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ClassDeclaration {
    pub name: Name,
    pub type_parameters: Vec<Name>,
    pub is_final: bool,
    pub superclass: Option<TypeRef>,
    pub interfaces: Vec<TypeRef>,
    pub fields: Vec<FieldDeclaration>,
    pub constructors: Vec<ConstructorDeclaration>,
    pub methods: Vec<MethodDeclaration>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Private,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    pub name: Name,
    pub arguments: Vec<Expression>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct FieldDeclaration {
    pub annotations: Vec<Annotation>,
    pub visibility: Visibility,
    pub is_getter: bool,
    pub is_static: bool,
    pub binding: BindingKind,
    pub ty: TypeRef,
    pub name: Name,
    pub initializer: Option<Expression>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ConstructorDeclaration {
    pub visibility: Visibility,
    pub name: Option<Name>,
    pub parameters: Vec<ConstructorParameter>,
    /// Arguments passed to the direct superclass constructor.
    pub super_arguments: Option<Vec<Expression>>,
    pub body: Block,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub enum ConstructorParameter {
    Value(Parameter),
    Field { name: Name, span: Span },
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct MethodDeclaration {
    pub annotations: Vec<Annotation>,
    pub visibility: Visibility,
    pub is_static: bool,
    pub function: FunctionDeclaration,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionMode {
    Sync,
    Async,
    SyncGenerator,
    AsyncGenerator,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionDeclaration {
    /// Top-level function attributes. Member attributes live on MethodDeclaration.
    pub annotations: Vec<Annotation>,
    /// Whether this lifted function receives a hidden closure environment.
    /// This remains true for captureless Lambdas so every function value uses
    /// one uniform indirect-call ABI.
    pub is_closure: bool,
    /// Internal closure environment slots; empty for captureless closures and
    /// ordinary source functions.
    pub closure_capture_types: Vec<TypeRef>,
    /// True for `ellipsis T f(...);` declarations: the function has no body in
    /// this module and refers to an `extern "C"` symbol provided by a library
    /// (the runtime, or a linked system library). The backend emits a `declare`
    /// instead of a `define`.
    pub is_external: bool,
    pub mode: FunctionMode,
    pub return_type: TypeRef,
    pub type_parameters: Vec<Name>,
    pub name: Name,
    pub parameters: Vec<Parameter>,
    pub body: Block,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    pub ty: TypeRef,
    pub name: Name,
    pub required: bool,
    pub named: bool,
    pub default_value: Option<Expression>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct TypeRef {
    pub name: Name,
    pub arguments: Vec<TypeRef>,
    pub nullable: bool,
    pub span: Span,
}

/// Prefix for a nullable type argument in a specialized name. A prefix keeps
/// List<T?> distinct from List<T>? and cannot be confused with a trailing
/// underscore in a user identifier. Dollar signs are legal in LLVM symbols.
pub const NULLABLE_TYPE_PREFIX: &str = "$nullable$";

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    Block(Block),
    Variable(VariableDeclaration),
    Expression(ExpressionStatement),
    If(IfStatement),
    When(WhenStatement),
    For(ForStatement),
    ForEach(ForEachStatement),
    Break(Span),
    Continue(Span),
    Return(ReturnStatement),
    Yield(YieldStatement),
    Throw(ThrowStatement),
    Try(TryStatement),
    Parallel(ParallelStatement),
    ParallelFor(ForStatement),
    Signal(SignalStatement),
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingKind {
    Mutable,
    Inferred,
    Final,
    Const,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct VariableDeclaration {
    pub binding: BindingKind,
    pub ty: Option<TypeRef>,
    pub name: Name,
    pub initializer: Option<Expression>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ExpressionStatement {
    pub expression: Expression,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct IfStatement {
    pub condition: Expression,
    pub then_branch: Block,
    pub else_branch: Option<Box<Statement>>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct WhenStatement {
    pub condition: Expression,
    pub body: Block,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ForStatement {
    pub initializer: Option<Box<Statement>>,
    pub condition: Option<Expression>,
    pub increment: Option<Expression>,
    pub body: Block,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ForEachStatement {
    pub is_async: bool,
    pub variable_type: TypeRef,
    pub variable: Name,
    pub iterable: Expression,
    pub body: Block,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct YieldStatement {
    pub value: Expression,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ReturnStatement {
    pub value: Option<Expression>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ParallelStatement {
    pub sections: Vec<ParallelSection>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ParallelSection {
    pub delays: Vec<Name>,
    pub body: Block,
    pub implicit: bool,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct SignalStatement {
    pub name: Name,
    pub body: Block,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct ThrowStatement {
    pub value: Expression,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct TryStatement {
    pub body: Block,
    pub catches: Vec<CatchClause>,
    pub finalizer: Option<Block>,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub struct CatchClause {
    pub exception_type: Option<TypeRef>,
    pub name: Name,
    pub body: Block,
    pub span: Span,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub enum FormattedStringPart {
    Text(String),
    Expression(Expression),
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq)]
pub enum Expression {
    Integer {
        value: i64,
        span: Span,
    },
    Float {
        value: f64,
        span: Span,
    },
    Bool {
        value: bool,
        span: Span,
    },
    String {
        value: String,
        span: Span,
    },
    FormattedString {
        parts: Vec<FormattedStringPart>,
        span: Span,
    },
    Character {
        value: char,
        span: Span,
    },
    Null {
        span: Span,
    },
    /// Source-level `const` marker applied to a construction or call expression.
    /// Semantic analysis decides whether the wrapped expression is a valid
    /// compile-time constant; later passes preserve runtime construction.
    Const {
        expression: Box<Expression>,
        span: Span,
    },
    ListLiteral {
        elements: Vec<Expression>,
        span: Span,
    },
    MapLiteral {
        entries: Vec<(Expression, Expression)>,
        /// Filled by generic rewriting when an empty literal has a declared
        /// `Map<K, V>` context. Non-empty literals infer these from entries.
        key_type: Option<TypeRef>,
        value_type: Option<TypeRef>,
        span: Span,
    },
    Name(Name),
    Lambda {
        mode: FunctionMode,
        parameters: Vec<Parameter>,
        body: Block,
        expression_body: bool,
        /// Present when source syntax declared a named local function.
        local_name: Option<Name>,
        local_type: Option<TypeRef>,
        span: Span,
    },
    /// Internal closure-converted expression produced by `candle-lambda`.
    Closure {
        function: Name,
        captures: Vec<Expression>,
        capture_types: Vec<TypeRef>,
        span: Span,
    },
    /// Internal shared mutable storage introduced by closure conversion.
    CellNew {
        value: Box<Expression>,
        value_type: TypeRef,
        span: Span,
    },
    CellGet {
        cell: Box<Expression>,
        value_type: TypeRef,
        span: Span,
    },
    CellSet {
        cell: Box<Expression>,
        value: Box<Expression>,
        value_type: TypeRef,
        span: Span,
    },
    /// Internal reference to the currently executing closure. Used by
    /// recursively named local functions after closure conversion.
    ClosureSelf {
        ty: TypeRef,
        span: Span,
    },
    /// Internal access to a closure environment slot.
    ClosureCapture {
        index: usize,
        ty: TypeRef,
        span: Span,
    },
    NamedArgument {
        name: Name,
        value: Box<Expression>,
        span: Span,
    },
    TypeApply {
        callee: Box<Expression>,
        arguments: Vec<TypeRef>,
        span: Span,
    },
    Member {
        object: Box<Expression>,
        member: Name,
        span: Span,
    },
    SafeMember {
        object: Box<Expression>,
        member: Name,
        span: Span,
    },
    Index {
        object: Box<Expression>,
        index: Box<Expression>,
        span: Span,
    },
    SafeIndex {
        object: Box<Expression>,
        index: Box<Expression>,
        span: Span,
    },
    TypeAssert {
        expression: Box<Expression>,
        target: TypeRef,
        span: Span,
    },
    Group {
        expression: Box<Expression>,
        span: Span,
    },
    Await {
        expression: Box<Expression>,
        span: Span,
    },
    Unary {
        operator: UnaryOperator,
        operand: Box<Expression>,
        span: Span,
    },
    Binary {
        left: Box<Expression>,
        operator: BinaryOperator,
        right: Box<Expression>,
        span: Span,
    },
    NullCoalesce {
        left: Box<Expression>,
        right: Box<Expression>,
        span: Span,
    },
    Conditional {
        condition: Box<Expression>,
        then_expression: Box<Expression>,
        else_expression: Box<Expression>,
        span: Span,
    },
    Assignment {
        target: Box<Expression>,
        operator: AssignmentOperator,
        value: Box<Expression>,
        span: Span,
    },
    Call {
        callee: Box<Expression>,
        arguments: Vec<Expression>,
        span: Span,
    },
    Postfix {
        operand: Box<Expression>,
        operator: PostfixOperator,
        span: Span,
    },
}

impl Expression {
    pub const fn span(&self) -> Span {
        match self {
            Self::Integer { span, .. }
            | Self::Float { span, .. }
            | Self::Bool { span, .. }
            | Self::String { span, .. }
            | Self::FormattedString { span, .. }
            | Self::Character { span, .. }
            | Self::Null { span }
            | Self::Const { span, .. }
            | Self::ListLiteral { span, .. }
            | Self::MapLiteral { span, .. }
            | Self::Lambda { span, .. }
            | Self::Closure { span, .. }
            | Self::CellNew { span, .. }
            | Self::CellGet { span, .. }
            | Self::CellSet { span, .. }
            | Self::ClosureSelf { span, .. }
            | Self::ClosureCapture { span, .. }
            | Self::NamedArgument { span, .. }
            | Self::TypeApply { span, .. }
            | Self::Index { span, .. }
            | Self::SafeIndex { span, .. }
            | Self::TypeAssert { span, .. }
            | Self::Group { span, .. }
            | Self::Await { span, .. }
            | Self::Unary { span, .. }
            | Self::Binary { span, .. }
            | Self::NullCoalesce { span, .. }
            | Self::Conditional { span, .. }
            | Self::Assignment { span, .. }
            | Self::Call { span, .. }
            | Self::Postfix { span, .. } => *span,
            Self::Name(name) => name.span,
            Self::Member { span, .. } | Self::SafeMember { span, .. } => *span,
        }
    }
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOperator {
    Not,
    Negate,
    Positive,
    BitwiseNot,
    PreIncrement,
    PreDecrement,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostfixOperator {
    Increment,
    Decrement,
    NullAssert,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOperator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    LogicalAnd,
    LogicalOr,
    BitwiseAnd,
    BitwiseOr,
    BitwiseXor,
    ShiftLeft,
    ShiftRight,
    UnsignedShiftRight,
    Power,
    FloorDivide,
}

#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignmentOperator {
    Power,
    FloorDivide,
    Assign,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    BitwiseAnd,
    BitwiseOr,
    BitwiseXor,
    ShiftLeft,
    ShiftRight,
    UnsignedShiftRight,
    NullCoalesce,
}

pub mod magic;
