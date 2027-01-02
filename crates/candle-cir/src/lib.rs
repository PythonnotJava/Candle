//! Typed Candle Intermediate Representation (CIR).
//!
//! CIR owns explicit value types and control-flow. LLVM never needs to infer
//! Candle semantics from AST syntax.

use candle_ast::{BinaryOperator, UnaryOperator};

pub type BlockId = u32;
pub type ValueId = u32;
pub type LocalId = u32;

/// Lower IDs belong to the native runtime, including exceptions raised by primitives.
const FIRST_CLASS_ID: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CirType {
    Int,
    Double,
    Bool,
    Char,
    String,
    Object(u32),
    Void,
    Ptr,
    Function,
    /// A managed box or null. Keep the scalar type for `!` and `??`.
    Nullable(ScalarType),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScalarType {
    Int,
    Double,
    Bool,
    Char,
}

impl CirType {
    fn nullable(self) -> Self {
        match self {
            Self::Int => Self::Nullable(ScalarType::Int),
            Self::Double => Self::Nullable(ScalarType::Double),
            Self::Bool => Self::Nullable(ScalarType::Bool),
            Self::Char => Self::Nullable(ScalarType::Char),
            ty => ty,
        }
    }

    fn non_nullable(self) -> Self {
        match self {
            Self::Nullable(ScalarType::Int) => Self::Int,
            Self::Nullable(ScalarType::Double) => Self::Double,
            Self::Nullable(ScalarType::Bool) => Self::Bool,
            Self::Nullable(ScalarType::Char) => Self::Char,
            ty => ty,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Module {
    pub functions: Vec<Function>,
    pub types: Vec<TypeMetadata>,
    pub statics: Vec<StaticField>,
    pub static_initializers: Vec<StaticInitializer>,
}

/// Associative combine used by a `parallel for` reduction.
///
/// `Subtract` lowers to a plain sum in the runtime and `initial - subtotal`
/// on the main thread, which is correct because `a -= x` repeated is
/// `a - (x1 + x2 + ...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelReductionOp {
    Add,
    Subtract,
    Multiply,
    Min,
    Max,
}

impl ParallelReductionOp {
    /// Op code passed to `candle_rt_parallel_for_reduce` (worker-local combine).
    pub fn runtime_op(self) -> i64 {
        match self {
            ParallelReductionOp::Add | ParallelReductionOp::Subtract => 0,
            ParallelReductionOp::Multiply => 1,
            ParallelReductionOp::Min => 2,
            ParallelReductionOp::Max => 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StaticField {
    pub name: String,
    pub ty: CirType,
}

#[derive(Debug, Clone)]
pub struct StaticInitializer {
    pub name: String,
    pub function: String,
}

#[derive(Debug, Clone)]
pub struct TypeMetadata {
    pub id: u32,
    pub name: String,
    pub parent_id: u32,
}

#[derive(Debug, Clone)]
pub struct Function {
    pub name: String,
    pub return_type: CirType,
    /// `ellipsis T f(...);` declaration: no body here, the symbol comes from a
    /// linked library. Codegen emits `declare` rather than `define`.
    pub is_external: bool,
    /// Fixed-width native ABI kinds, starting with the result. Empty for
    /// ordinary calls. Local SSA values still use the regular CIR carriers.
    pub native_abi: Vec<u8>,
    /// Native async resume functions keep locals in their Future frame.
    pub async_resume: bool,
    /// Native sync-generator resume functions keep locals in a managed frame.
    pub generator_resume: bool,
    /// Native sync-generator close functions dispatch only to cleanup blocks.
    pub generator_close: bool,
    /// Runtime generator state to CIR cleanup block mapping for close functions.
    pub generator_dispatch: Vec<(i64, BlockId)>,
    /// GC reference bitmap for generator frame slots (indexed by LocalId).
    pub generator_reference_mask: u64,
    pub parameters: Vec<Parameter>,
    pub locals: Vec<Local>,
    /// Indexed by `ValueId`.
    pub value_types: Vec<CirType>,
    pub blocks: Vec<BasicBlock>,
}

#[derive(Debug, Clone)]
pub struct Parameter {
    pub name: String,
    pub ty: CirType,
    pub local: LocalId,
}

#[derive(Debug, Clone)]
pub struct Local {
    pub id: LocalId,
    pub name: String,
    pub ty: CirType,
    pub mutable: bool,
}

#[derive(Debug, Clone)]
pub struct BasicBlock {
    pub id: BlockId,
    pub instructions: Vec<Instruction>,
    pub terminator: Terminator,
}

/// One task of a `ParallelRun` batch: the lifted function plus the closure
/// environment that carries its captures.
#[derive(Debug, Clone, PartialEq)]
pub struct ParallelTaskCall {
    pub function: String,
    pub closure: Option<ValueId>,
}

#[derive(Debug, Clone)]
pub enum Instruction {
    ConstInt {
        result: ValueId,
        value: i64,
    },
    ConstDouble {
        result: ValueId,
        value: f64,
    },
    ConstBool {
        result: ValueId,
        value: bool,
    },
    ConstChar {
        result: ValueId,
        value: char,
    },
    ConstString {
        result: ValueId,
        value: String,
    },
    ConstNull {
        result: ValueId,
    },
    ConstFunction {
        result: ValueId,
        function: String,
    },
    ExceptionSet {
        value: ValueId,
    },
    ExceptionHas {
        result: ValueId,
    },
    ExceptionTake {
        result: ValueId,
    },
    ExceptionMatches {
        result: ValueId,
        value: ValueId,
        expected_type: u32,
    },
    CellNew {
        result: ValueId,
        value: ValueId,
        value_type: CirType,
    },
    CellGet {
        result: ValueId,
        cell: ValueId,
    },
    CellSet {
        result: ValueId,
        cell: ValueId,
        value: ValueId,
    },
    ClosureNew {
        result: ValueId,
        function: String,
        captures: Vec<ValueId>,
        reference_mask: u64,
    },
    ClosureCaptureGet {
        result: ValueId,
        closure: ValueId,
        index: usize,
    },
    StringConcat {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    StringLength {
        result: ValueId,
        object: ValueId,
    },
    StringCodePointAt {
        result: ValueId,
        object: ValueId,
        index: ValueId,
    },
    StringSubstring {
        result: ValueId,
        object: ValueId,
        start: ValueId,
        end: ValueId,
    },
    StringContains {
        result: ValueId,
        object: ValueId,
        needle: ValueId,
    },
    StringStartsWith {
        result: ValueId,
        object: ValueId,
        prefix: ValueId,
    },
    StringEndsWith {
        result: ValueId,
        object: ValueId,
        suffix: ValueId,
    },
    StringIteratorNew {
        result: ValueId,
        type_id: u32,
        string: ValueId,
    },
    StringIteratorMoveNext {
        result: ValueId,
        iterator: ValueId,
    },
    StringIteratorCurrent {
        result: ValueId,
        iterator: ValueId,
    },
    GeneratorNew {
        result: ValueId,
        type_id: u32,
        resume_function: String,
        close_function: String,
        slot_count: usize,
        reference_mask: u64,
    },
    GeneratorSetSlot {
        generator: ValueId,
        index: usize,
        value: ValueId,
    },
    AsyncFutureNew {
        result: ValueId,
        type_id: u32,
        resume_function: String,
        slot_count: usize,
        reference_mask: u64,
    },
    AsyncSetSlot {
        future: ValueId,
        index: usize,
        value: ValueId,
    },
    AsyncSchedule {
        future: ValueId,
    },
    AsyncAwaitedValue {
        result: ValueId,
        owner: ValueId,
    },
    StreamNew {
        result: ValueId,
        type_id: u32,
        resume_function: String,
        close_function: String,
        slot_count: usize,
        reference_mask: u64,
    },
    StreamSetSlot {
        stream: ValueId,
        index: usize,
        value: ValueId,
    },
    StreamRequestNext {
        result: ValueId,
        stream: ValueId,
        future_type_id: u32,
    },
    StreamCurrent {
        result: ValueId,
        stream: ValueId,
    },
    StreamCancel {
        stream: ValueId,
    },
    GeneratorMoveNext {
        result: ValueId,
        generator: ValueId,
    },
    GeneratorCurrent {
        result: ValueId,
        generator: ValueId,
    },
    /// Close a generator without resuming ordinary generator body code.
    GeneratorClose {
        generator: ValueId,
    },
    ListNew {
        result: ValueId,
        type_id: u32,
        elements_are_references: bool,
    },
    ListLength {
        result: ValueId,
        object: ValueId,
    },
    ListAdd {
        object: ValueId,
        value: ValueId,
    },
    ListContains {
        result: ValueId,
        object: ValueId,
        value: ValueId,
    },
    ListGet {
        result: ValueId,
        object: ValueId,
        index: ValueId,
    },
    ListSet {
        object: ValueId,
        index: ValueId,
        value: ValueId,
    },
    ListRemove {
        result: ValueId,
        object: ValueId,
        value: ValueId,
    },
    ListIteratorNew {
        result: ValueId,
        type_id: u32,
        list: ValueId,
    },
    ListIteratorMoveNext {
        result: ValueId,
        iterator: ValueId,
    },
    ListIteratorCurrent {
        result: ValueId,
        iterator: ValueId,
    },
    SetNew {
        result: ValueId,
        type_id: u32,
        elements_are_references: bool,
    },
    SetLength {
        result: ValueId,
        object: ValueId,
    },
    SetAdd {
        result: ValueId,
        object: ValueId,
        value: ValueId,
    },
    SetContains {
        result: ValueId,
        object: ValueId,
        value: ValueId,
    },
    SetRemove {
        result: ValueId,
        object: ValueId,
        value: ValueId,
    },
    MapNew {
        result: ValueId,
        type_id: u32,
        keys_are_references: bool,
        values_are_references: bool,
    },
    MapLength {
        result: ValueId,
        object: ValueId,
    },
    MapGet {
        result: ValueId,
        object: ValueId,
        key: ValueId,
    },
    MapSet {
        object: ValueId,
        key: ValueId,
        value: ValueId,
    },
    MapContainsKey {
        result: ValueId,
        object: ValueId,
        key: ValueId,
    },
    MapRemove {
        result: ValueId,
        object: ValueId,
        key: ValueId,
    },
    MapKeys {
        result: ValueId,
        type_id: u32,
        object: ValueId,
    },
    MapValues {
        result: ValueId,
        type_id: u32,
        object: ValueId,
    },
    /// `listDir(path)` — directory listing as `List<String>`.
    ListDir {
        result: ValueId,
        path: ValueId,
        list_type_id: u32,
    },
    /// `argv()` — command-line arguments as `List<String>`.
    Argv {
        result: ValueId,
        list_type_id: u32,
    },
    /// A standard-library primitive (`candle-stdlib`).
    ///
    /// `symbol` is the runtime's `extern "C"` name; `list_type_id` is only used
    /// for primitives that hand back a specialized list.
    StdCall {
        result: Option<ValueId>,
        symbol: String,
        arguments: Vec<ValueId>,
        list_type_id: u32,
    },
    SetToList {
        result: ValueId,
        type_id: u32,
        object: ValueId,
    },
    ObjectHash {
        result: ValueId,
        object: ValueId,
    },
    StdWrite {
        value: ValueId,
        stderr: bool,
        newline: bool,
    },
    FileExists {
        result: ValueId,
        path: ValueId,
    },
    FileLength {
        result: ValueId,
        path: ValueId,
    },
    FileLastModified {
        result: ValueId,
        path: ValueId,
    },
    FileCopy {
        path: ValueId,
        destination: ValueId,
    },
    FileRename {
        path: ValueId,
        destination: ValueId,
    },
    FileReadText {
        result: ValueId,
        path: ValueId,
    },
    FileWriteText {
        path: ValueId,
        value: ValueId,
        append: bool,
    },
    FileDelete {
        path: ValueId,
    },
    FutureDelayed {
        result: ValueId,
        microseconds: ValueId,
        future_type_id: u32,
    },
    HttpGet {
        result: ValueId,
        url: ValueId,
        future_type_id: u32,
    },
    HttpGetResponse {
        result: ValueId,
        url: ValueId,
        future_type_id: u32,
    },
    HttpPost {
        result: ValueId,
        url: ValueId,
        body: ValueId,
        content_type: ValueId,
        future_type_id: u32,
    },
    HttpResponseStatus {
        result: ValueId,
        response: ValueId,
    },
    HttpResponseBody {
        result: ValueId,
        response: ValueId,
    },
    HttpResponseHeader {
        result: ValueId,
        response: ValueId,
        name: ValueId,
    },
    FileOpen {
        result: ValueId,
        path: ValueId,
        mode: ValueId,
        content_type: ValueId,
        encoding: ValueId,
    },
    FileHandleRead {
        result: ValueId,
        handle: ValueId,
    },
    FileHandleReadLine {
        result: ValueId,
        handle: ValueId,
    },
    FileHandleReadLines {
        result: ValueId,
        handle: ValueId,
        list_type_id: u32,
    },
    FileHandleReadBytes {
        result: ValueId,
        handle: ValueId,
        count: ValueId,
        list_type_id: u32,
    },
    FileHandleWriteBytes {
        handle: ValueId,
        bytes: ValueId,
    },
    FileHandleWrite {
        handle: ValueId,
        value: ValueId,
        newline: bool,
    },
    FileHandleFlush {
        handle: ValueId,
    },
    FileHandleClose {
        handle: ValueId,
    },
    FileHandleState {
        result: ValueId,
        handle: ValueId,
        kind: u8,
    },
    FileHandleTell {
        result: ValueId,
        handle: ValueId,
    },
    FileHandleSeek {
        result: ValueId,
        handle: ValueId,
        offset: ValueId,
        origin: ValueId,
    },
    FileHandleTruncate {
        handle: ValueId,
        length: ValueId,
    },
    ObjectRuntimeType {
        result: ValueId,
        object: ValueId,
    },
    TypeId {
        result: ValueId,
        object: ValueId,
    },
    TypeName {
        result: ValueId,
        object: ValueId,
    },
    TypeParent {
        result: ValueId,
        object: ValueId,
    },
    ObjectNew {
        result: ValueId,
        type_id: u32,
        field_count: usize,
        reference_mask: u64,
    },
    FieldGet {
        result: ValueId,
        object: ValueId,
        index: usize,
    },
    FieldSet {
        object: ValueId,
        index: usize,
        value: ValueId,
    },
    Load {
        result: ValueId,
        local: LocalId,
    },
    Store {
        local: LocalId,
        value: ValueId,
    },
    StaticLoad {
        result: ValueId,
        name: String,
    },
    StaticStore {
        name: String,
        value: ValueId,
    },
    IntToDouble {
        result: ValueId,
        operand: ValueId,
    },
    IntToChar {
        result: ValueId,
        operand: ValueId,
    },
    CharToInt {
        result: ValueId,
        operand: ValueId,
    },
    BoxValue {
        result: ValueId,
        operand: ValueId,
        source_type: CirType,
    },
    NullAssert {
        result: ValueId,
        operand: ValueId,
    },
    TypeAssert {
        result: ValueId,
        operand: ValueId,
        target_type: CirType,
    },
    Unary {
        result: ValueId,
        operator: UnaryOperator,
        operand: ValueId,
    },
    Binary {
        result: ValueId,
        operator: BinaryOperator,
        left: ValueId,
        right: ValueId,
    },
    CheckedIntDivide {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    CheckedIntRemainder {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    /// Run all sections in one team and join them. An edge (signal, task)
    /// blocks that task until the signal is published by its producer.
    ///
    /// Each task is a closure: `closure` is the environment object built with
    /// `ClosureNew` in the enclosing frame (`None` when the section captures
    /// nothing — the runtime then passes a null environment). The lifted task
    /// function takes that environment as its hidden first parameter, so a
    /// `parallel { section { ... } }` body can read (and, via a `__Cell`
    /// capture, mutate) outer locals.
    ParallelRun {
        id: u32,
        tasks: Vec<ParallelTaskCall>,
        dependencies: Vec<(u32, u32)>,
    },
    /// Publish a section-local signal after the block has succeeded.
    ParallelSignal { signal: u32, label: String },
    /// Run a canonical integer range loop concurrently and join all workers.
    ParallelForRun {
        id: u32,
        function: String,
        /// Environment for a reduction that captures read-only locals.
        closure: Option<ValueId>,
        start: ValueId,
        end: ValueId,
        reduction_local: Option<LocalId>,
        /// Which associative combine `reduction_local` uses (None = plain loop).
        reduction: Option<ParallelReductionOp>,
    },
    Phi {
        result: ValueId,
        incoming: Vec<(ValueId, BlockId)>,
    },
    Call {
        result: Option<ValueId>,
        function: String,
        arguments: Vec<ValueId>,
    },
    VirtualCall {
        result: Option<ValueId>,
        object: ValueId,
        candidates: Vec<(u32, String)>,
        return_type: CirType,
        parameter_types: Vec<CirType>,
        arguments: Vec<ValueId>,
    },
    CallIndirect {
        result: Option<ValueId>,
        callee: ValueId,
        return_type: CirType,
        parameter_types: Vec<CirType>,
        arguments: Vec<ValueId>,
    },
    AtomicIntNew {
        result: ValueId,
        initial: ValueId,
    },
    AtomicIntLoad {
        result: ValueId,
        object: ValueId,
    },
    AtomicIntStore {
        object: ValueId,
        value: ValueId,
    },
    AtomicIntAdd {
        result: ValueId,
        object: ValueId,
        delta: ValueId,
    },
    AtomicIntCompareAndSwap {
        result: ValueId,
        object: ValueId,
        expected: ValueId,
        desired: ValueId,
    },
    // ==================== Panum Array 指令（自举实现）====================
    /// 分配多维数组内存
    ArrayAllocate {
        result: ValueId,
        type_id: u32,
        shape: ValueId,         // List<int>
        dtype: u8,              // 0=int, 1=float, 2=double, 3=bool, 4=complex
    },
    /// 从缓冲区创建数组（零拷贝）
    ArrayFromBuffer {
        result: ValueId,
        type_id: u32,
        data: ValueId,          // List<T>
        shape: ValueId,         // List<int>
    },
    /// 获取元素（扁平索引）
    ArrayGetFlat {
        result: ValueId,
        array: ValueId,
        index: ValueId,
    },
    /// 设置元素（扁平索引）
    ArraySetFlat {
        array: ValueId,
        index: ValueId,
        value: ValueId,
    },
    /// 并行加法（SIMD 优化）
    ArrayAdd {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    /// 并行求和（规约）
    ArraySum {
        result: ValueId,
        array: ValueId,
    },
    /// 并行 map（应用函数到每个元素）
    ArrayParallelMap {
        result: ValueId,
        array: ValueId,
        /// The closure value (a `Value`, not a name): lambdas are lifted to
        /// `__candle_lambda_N` functions behind a closure object, and only the
        /// object reaches the runtime.
        closure: ValueId,
    },
    /// 并行减法
    ArraySub {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    /// 并行乘法
    ArrayMul {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    /// 并行除法
    ArrayDiv {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    /// 并行求最大值
    ArrayMax {
        result: ValueId,
        array: ValueId,
    },
    /// 并行求最小值
    ArrayMin {
        result: ValueId,
        array: ValueId,
    },
    /// 矩阵乘法
    ArrayMatmul {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    ArraySolve {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    ArrayFastMatmul {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    ArrayDot {
        result: ValueId,
        left: ValueId,
        right: ValueId,
    },
    ArrayConvolve {
        result: ValueId,
        array: ValueId,
        kernel: ValueId,
        mode: ValueId,
    },
    ArraySquaredDeviations {
        result: ValueId,
        array: ValueId,
        mean: ValueId,
    },
    ArrayTranspose {
        result: ValueId,
        array: ValueId,
    },
    ArrayFill {
        result: ValueId,
        array: ValueId,
        value: ValueId,
    },
    ArrayIota {
        result: ValueId,
        array: ValueId,
        start: ValueId,
        step: ValueId,
    },
    ArrayCopy {
        result: ValueId,
        array: ValueId,
    },
    ArrayParallelReduce {
        result: ValueId,
        array: ValueId,
        closure: ValueId,
        initial: ValueId,
    },
    /// 创建零拷贝视图
    ArrayView {
        result: ValueId,
        array: ValueId,
        new_shape: ValueId,     // List<int>
        strides: ValueId,       // List<int>
        offset: ValueId,        // int
    },
    /// `Array.size` / `Array.ndim` / `Array.dtype`
    ArraySize {
        result: ValueId,
        array: ValueId,
    },
    ArrayNdim {
        result: ValueId,
        array: ValueId,
    },
    ArrayDtype {
        result: ValueId,
        array: ValueId,
    },
    /// `Array.shape` as a `List<int>`
    ArrayShape {
        result: ValueId,
        array: ValueId,
        list_type_id: u32,
    },
}

#[derive(Debug, Clone)]
pub enum Terminator {
    Return(Option<ValueId>),
    /// Publish one generator element and suspend at `resume_block`.
    GeneratorYield {
        value: ValueId,
        resume_block: BlockId,
    },
    /// Mark a generator frame complete and return false from moveNext.
    GeneratorComplete,
    /// Suspend an async frame until `awaited` settles, then resume at the block.
    AsyncSuspend {
        owner: ValueId,
        awaited: ValueId,
        resume_block: BlockId,
    },
    /// Complete the async frame's Future with an optional result.
    AsyncComplete {
        owner: ValueId,
        value: Option<ValueId>,
        value_type: CirType,
    },
    /// Fail the async frame's Future with an uncaught exception.
    AsyncFail {
        owner: ValueId,
        error: ValueId,
    },
    StreamSuspend {
        owner: ValueId,
        awaited: ValueId,
        resume_block: BlockId,
    },
    StreamYield {
        owner: ValueId,
        value: ValueId,
        value_type: CirType,
        resume_block: BlockId,
    },
    StreamComplete {
        owner: ValueId,
    },
    StreamFail {
        owner: ValueId,
        error: ValueId,
    },
    Jump(BlockId),
    Branch {
        condition: ValueId,
        then_block: BlockId,
        else_block: BlockId,
    },
    ExceptionReturn,
    Unreachable,
}

mod operands;
mod format;
mod lower;
mod prune;

pub use format::format_module;
pub use lower::{lower, LowerError};
pub use prune::prune_native;

#[cfg(test)]
mod tests;
