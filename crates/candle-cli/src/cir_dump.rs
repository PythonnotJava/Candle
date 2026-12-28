use candle_ast::*;
use candle_source::Span;
use std::{collections::HashMap, fmt::Write};

pub fn format(unit: &CompilationUnit) -> String {
    Adapter::new(unit).run()
}

/// Re-escape a decoded string value into literal backslash sequences so it
/// stays on a single line and survives the pipe-delimited CIR stable dump
/// protocol. `value` holds real control characters (as produced by the
/// parser's string decoding); this converts them back to literal two-
/// character escape sequences so the bootstrap codegen's
/// utf8ByteLength/llvmStringBytes scanners can recognize them.
fn escape_string_for_dump(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 4);
    for ch in value.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out
}


#[derive(Clone)]
struct FunctionInfo {
    id: usize,
    name: String,
    return_type: String,
    generator: bool,
}

struct LocalBinding {
    name: String,
    id: usize,
    depth: usize,
    active: bool,
}

struct Parameter {
    id: usize,
    name: String,
    ty: String,
}

struct Local {
    id: usize,
    name: String,
    ty: String,
    mutable: bool,
}

struct Instruction {
    kind: u8,
    result: i64,
    text: String,
    operands: Vec<usize>,
}

struct BlockOutput {
    id: usize,
    instructions: Vec<Instruction>,
    terminator: (u8, Vec<usize>),
    terminated: bool,
}

struct FunctionOutput {
    info: FunctionInfo,
    parameters: Vec<Parameter>,
    locals: Vec<Local>,
    blocks: Vec<BlockOutput>,
    current_block: usize,
    break_targets: Vec<usize>,
    continue_targets: Vec<usize>,
    generator: bool,
}

#[derive(Clone)]
struct FieldInfo {
    owner: String,
    name: String,
    ty: String,
}
#[derive(Clone)]
struct MethodInfo {
    owner: String,
    name: String,
    return_type: String,
    is_operator: bool,
}

struct Adapter<'a> {
    unit: &'a CompilationUnit,
    functions: Vec<FunctionInfo>,
    classes: Vec<String>,
    class_parents: HashMap<String, String>,
    fields: Vec<FieldInfo>,
    methods: Vec<MethodInfo>,
    output: Vec<FunctionOutput>,
    bindings: Vec<LocalBinding>,
    next_value: usize,
    depth: usize,
    diagnostics: Vec<(String, Span, String)>,
    exception_targets: Vec<(usize, usize)>,
}

impl<'a> Adapter<'a> {
    fn new(unit: &'a CompilationUnit) -> Self {
        Self {
            unit,
            functions: Vec::new(),
            classes: Vec::new(),
            class_parents: HashMap::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            output: Vec::new(),
            bindings: Vec::new(),
            next_value: 0,
            depth: 0,
            diagnostics: Vec::new(),
            exception_targets: Vec::new(),
        }
    }

    fn run(mut self) -> String {
        // Pre-register bootstrap compiler classes for cross-module references
        self.classes.push("BootstrapLexer".into());
        self.classes.push("BootstrapParser".into());
        self.classes.push("BootstrapCir".into());
        self.collect_functions();
        self.lower_functions();
        self.format_output()
    }

    fn type_text(ty: &TypeRef) -> String {
        if ty.arguments.is_empty() {
            ty.name.text.clone()
        } else {
            format!(
                "{}<{}>",
                ty.name.text,
                ty.arguments
                    .iter()
                    .map(Self::type_text)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
    }

    fn collect_functions(&mut self) {
        for declaration in &self.unit.declarations {
            match declaration {
                Declaration::Class(class) => {
                    let owner = class.name.text.clone();
                    self.classes.push(owner.clone());
                    if let Some(parent) = &class.superclass {
                        self.class_parents
                            .insert(owner.clone(), parent.name.text.clone());
                    }
                    for field in &class.fields {
                        self.fields.push(FieldInfo {
                            owner: owner.clone(),
                            name: field.name.text.clone(),
                            ty: Self::type_text(&field.ty),
                        });
                    }
                    for _ in &class.constructors {
                        self.functions.push(FunctionInfo {
                            id: self.functions.len(),
                            name: format!("{owner}.__init__"),
                            return_type: "void".into(),
                            generator: false,
                        });
                    }
                    for method in &class.methods {
                        let result = Self::type_text(&method.function.return_type);
                        self.methods.push(MethodInfo {
                            owner: owner.clone(),
                            name: method.function.name.text.clone(),
                            return_type: result.clone(),
                            is_operator: method
                                .annotations
                                .iter()
                                .any(|annotation| annotation.name.text == "operator"),
                        });
                        self.functions.push(FunctionInfo {
                            id: self.functions.len(),
                            name: format!("{owner}.{}", method.function.name.text),
                            return_type: result,
                            generator: false,
                        });
                    }
                }
                Declaration::Function(function) => self.functions.push(FunctionInfo {
                    id: self.functions.len(),
                    name: function.name.text.clone(),
                    return_type: Self::type_text(&function.return_type),
                    generator: function.mode == FunctionMode::SyncGenerator,
                }),
                _ => {}
            }
        }
    }

    fn find_field(&self, owner: &str, name: &str) -> Option<FieldInfo> {
        self.fields
            .iter()
            .find(|v| v.owner == owner && v.name == name)
            .cloned()
    }
    fn find_method(&self, owner: &str, name: &str) -> Option<MethodInfo> {
        let mut current = Some(owner);
        while let Some(owner) = current {
            if let Some(method) = self
                .methods
                .iter()
                .find(|v| v.owner == owner && v.name == name)
            {
                return Some(method.clone());
            }
            current = self.class_parents.get(owner).map(String::as_str);
        }
        None
    }
    fn local_type(function: &FunctionOutput, id: usize) -> String {
        function
            .parameters
            .iter()
            .find(|v| v.id == id)
            .map(|v| v.ty.clone())
            .or_else(|| {
                function
                    .locals
                    .iter()
                    .find(|v| v.id == id)
                    .map(|v| v.ty.clone())
            })
            .unwrap_or_else(|| "<error>".into())
    }
    fn expression_type(&self, function: &FunctionOutput, expression: &Expression) -> String {
        match expression {
            Expression::Integer { .. } => "int".into(),
            Expression::Float { .. } => "double".into(),
            Expression::Bool { .. } => "bool".into(),
            Expression::String { .. } => "String".into(),
            Expression::Character { .. } => "char".into(),
            Expression::Null { .. } => "null".into(),
            Expression::Group { expression, .. } => self.expression_type(function, expression),
            // Both arms of a conditional have the same type, so the then-arm
            // is representative.
            Expression::Conditional { then_expression, .. } => {
                self.expression_type(function, then_expression)
            }
            Expression::Name(name) => Self::local_type(function, self.find_local(&name.text)),
            Expression::Binary { left, .. } => self.expression_type(function, left),
            Expression::ListLiteral { elements, .. } => {
                let element = elements
                    .first()
                    .map(|v| self.expression_type(function, v))
                    .unwrap_or_else(|| "<error>".into());
                format!("List<{element}>")
            }
            Expression::Index { object, .. } => {
                let ty = self.expression_type(function, object);
                if ty == "String" {
                    "char".into()
                } else if ty.starts_with("List<") {
                    ty[5..ty.len() - 1].to_owned()
                } else if ty.starts_with("Map<") {
                    ty[4..ty.len() - 1]
                        .split_once(',')
                        .map(|(_, value)| value.to_owned())
                        .unwrap_or_else(|| "<error>".into())
                } else {
                    let owner = ty.strip_prefix("object:").unwrap_or(&ty);
                    self.find_method(owner, "__get__")
                        .filter(|method| method.is_operator)
                        .map(|method| method.return_type)
                        .unwrap_or_else(|| "<error>".into())
                }
            }
            Expression::Call { callee, .. } => match callee.as_ref() {
                Expression::Name(name) if self.classes.contains(&name.text) => {
                    format!("object:{}", name.text)
                }
                Expression::Name(name) => match name.text.as_str() {
                    "chr" => "char".into(),
                    "ord" => "int".into(),
                    "print" => "void".into(),
                    "file_read" => "String".into(),
                    "file_read_lines" => "List<String>".into(),
                    "jsonGetInt" => "int".into(),
                    "jsonGetString" => "String".into(),
                    _ => self
                        .find_function(&name.text)
                        .map(|value| value.return_type.clone())
                        .unwrap_or_else(|| "<error>".into()),
                },
                Expression::Member { object, member, .. } => {
                    // `File(path).read()` / `.readLines()` are lowered to
                    // runtime helpers, so their result type is fixed here.
                    if let Expression::Call { callee: file_callee, .. } = object.as_ref() {
                        if let Expression::Name(file_name) = file_callee.as_ref() {
                            if file_name.text == "File" {
                                if member.text == "read" {
                                    return "String".into();
                                }
                                if member.text == "readLines" {
                                    return "List<String>".into();
                                }
                            }
                        }
                    }
                    let ty = self.expression_type(function, object);
                    let owner = ty.strip_prefix("object:").unwrap_or(&ty);
                    self.find_method(owner, &member.text)
                        .map(|value| value.return_type)
                        .unwrap_or_else(|| "<error>".into())
                }
                _ => "<error>".into(),
            },
            Expression::Member { object, member, .. } => {
                let ty = self.expression_type(function, object);
                let owner = ty.strip_prefix("object:").unwrap_or(&ty);
                if ty == "String" && member.text == "length" {
                    return "int".into();
                }
                if ty.starts_with("List<") && member.text == "add" {
                    return "void".into();
                }
                self.find_field(owner, &member.text)
                    .map(|value| value.ty)
                    .or_else(|| {
                        self.find_method(owner, &member.text)
                            .map(|value| value.return_type)
                    })
                    .unwrap_or_else(|| "<error>".into())
            }
            _ => "<error>".into(),
        }
    }

    fn find_function(&self, name: &str) -> Option<&FunctionInfo> {
        self.functions.iter().find(|function| function.name == name)
    }

    fn enter_scope(&mut self) {
        self.depth += 1;
    }

    fn leave_scope(&mut self) {
        for binding in &mut self.bindings {
            if binding.active && binding.depth == self.depth {
                binding.active = false;
            }
        }
        self.depth -= 1;
    }

    fn find_local(&self, name: &str) -> usize {
        self.bindings
            .iter()
            .rev()
            .find(|binding| binding.active && binding.name == name)
            .map(|binding| binding.id)
            .unwrap_or(usize::MAX)
    }

    fn new_block(function: &mut FunctionOutput) -> usize {
        let id = function.blocks.len();
        function.blocks.push(BlockOutput {
            id,
            instructions: Vec::new(),
            terminator: (3, Vec::new()),
            terminated: false,
        });
        id
    }

    fn terminate(function: &mut FunctionOutput, kind: u8, operands: Vec<usize>) {
        let block = &mut function.blocks[function.current_block];
        block.terminator = (kind, operands);
        block.terminated = true;
    }

    /// Give every block of a `void` body that falls off the end an explicit
    /// `Return`. The default terminator is `Unreachable`, which the native
    /// backend lowers to a trap, so a `void` function without a trailing
    /// `return` would abort at runtime. `void` is the only case that can
    /// legally fall through: the semantic stage rejects non-void functions that
    /// may complete without returning (BS0014), so those keep `Unreachable`,
    /// which is also the only correct terminator there because a valueless
    /// `Return` would not match the declared result type.
    fn close_fallthrough(function: &mut FunctionOutput) {
        if function.info.return_type != "void" {
            return;
        }
        for index in 0..function.blocks.len() {
            if !function.blocks[index].terminated {
                function.blocks[index].terminator = (2, vec![]);
                function.blocks[index].terminated = true;
            }
        }
    }

    fn emit(
        &mut self,
        function: &mut FunctionOutput,
        kind: u8,
        text: impl Into<String>,
        operands: Vec<usize>,
        has_result: bool,
    ) -> usize {
        if function.blocks[function.current_block].terminated {
            return usize::MAX;
        }
        let result = if has_result {
            let value = self.next_value;
            self.next_value += 1;
            value as i64
        } else {
            -1
        };
        function.blocks[function.current_block]
            .instructions
            .push(Instruction {
                kind,
                result,
                text: text.into(),
                operands,
            });
        result as usize
    }

    fn lower_expression(
        &mut self,
        function: &mut FunctionOutput,
        expression: &Expression,
    ) -> usize {
        match expression {
            Expression::Integer { value, .. } => {
                self.emit(function, 0, value.to_string(), vec![], true)
            }
            Expression::Float { value, .. } => {
                self.emit(function, 1, value.to_string(), vec![], true)
            }
            Expression::Bool { value, .. } => {
                self.emit(function, 2, value.to_string(), vec![], true)
            }
            Expression::Character { value, .. } => {
                // The stable dump protocol stores a ConstChar as the decimal
                // Unicode scalar value, so the record stays single-line and
                // ASCII regardless of the character, and codegen can use the
                // text directly as an LLVM integer literal.
                self.emit(function, 3, (*value as u32).to_string(), vec![], true)
            }
            Expression::String { value, .. } => {
                self.emit(function, 4, format!("\"{}\"", escape_string_for_dump(value)), vec![], true)
            }
            Expression::Null { .. } => self.emit(function, 5, "", vec![], true),
            Expression::Group { expression, .. } => self.lower_expression(function, expression),
            Expression::Name(name) => {
                // stdout/stderr are not real locals - emit a sentinel for method call handling
                if name.text == "stdout" || name.text == "stderr" {
                    return self.emit(function, 0, "0", vec![], true);
                }
                let local = self.find_local(&name.text);
                if local == usize::MAX {
                    self.diagnostics.push((
                        "BC0001".into(),
                        name.span,
                        format!("undefined Bootstrap CIR local `{}`", name.text),
                    ));
                    usize::MAX
                } else {
                    self.emit(function, 6, "", vec![local], true)
                }
            }
            Expression::ListLiteral { elements, .. } => {
                let mut values = Vec::new();
                for element in elements {
                    values.push(self.lower_expression(function, element));
                }
                let element = elements
                    .first()
                    .map(|v| self.expression_type(function, v))
                    .unwrap_or_else(|| "<error>".into());
                self.emit(function, 15, element, values, true)
            }
            Expression::Index {
                object,
                index,
                span,
            } => {
                let object_value = self.lower_expression(function, object);
                let index_value = self.lower_expression(function, index);
                let ty = self.expression_type(function, object);
                if ty.starts_with("List<") {
                    let element = ty[5..ty.len() - 1].to_owned();
                    self.emit(
                        function,
                        16,
                        &element,
                        vec![object_value, index_value],
                        true,
                    )
                } else if ty == "String" {
                    self.emit(
                        function,
                        14,
                        "String.__get__",
                        vec![object_value, index_value],
                        true,
                    )
                } else if ty.starts_with("Map<") {
                    self.emit(
                        function,
                        14,
                        "Map.__get__",
                        vec![object_value, index_value],
                        true,
                    )
                } else {
                    let owner = ty.strip_prefix("object:").unwrap_or(&ty);
                    if let Some(method) = self
                        .find_method(owner, "__get__")
                        .filter(|method| method.is_operator)
                    {
                        self.emit(
                            function,
                            14,
                            format!("{}.__get__", method.owner),
                            vec![object_value, index_value],
                            method.return_type != "void",
                        )
                    } else if ty == "<error>" || ty.is_empty() {
                        // Fallback: treat unknown index as ListGet with int element
                        self.emit(function, 16, "int", vec![object_value, index_value], true)
                    } else {
                        self.diagnostics.push((
                            "BC0001".into(),
                            *span,
                            "indexed object has no @operator __get__ method".into(),
                        ));
                        usize::MAX
                    }
                }
            }
            Expression::Member { object, member, .. } => {
                let object_value = self.lower_expression(function, object);
                let ty = self.expression_type(function, object);
                let owner = ty.strip_prefix("object:").unwrap_or(&ty);
                if ty == "String" && member.text == "length" {
                    return self.emit(function, 18, "", vec![object_value], true);
                }
                // Encode the field's declared type as a suffix (":Type") so the
                // bootstrap codegen can emit a correctly-typed load without a
                // separate field-type lookup table. extractMemberName() only
                // reads the segment right after the last '.', so this suffix
                // must be stripped before that lookup by the FieldGet handler.
                let field_type = self
                    .find_field(owner, &member.text)
                    .map(|f| f.ty)
                    .unwrap_or_else(|| "int".into());
                self.emit(
                    function,
                    12,
                    format!("{owner}.{}:{field_type}", member.text),
                    vec![object_value],
                    true,
                )
            }
            Expression::Unary {
                operator,
                operand,
                span,
            } => {
                if matches!(
                    operator,
                    UnaryOperator::PreIncrement | UnaryOperator::PreDecrement
                ) {
                    if let Expression::Name(name) = operand.as_ref() {
                        let local = self.find_local(&name.text);
                        if local == usize::MAX {
                            self.diagnostics.push((
                                "BC0001".into(),
                                name.span,
                                format!("undefined Bootstrap CIR local `{}`", name.text),
                            ));
                            return usize::MAX;
                        }
                        let old_value = self.emit(function, 6, "", vec![local], true);
                        let one = self.emit(function, 0, "1", vec![], true);
                        let op = if *operator == UnaryOperator::PreIncrement {
                            "+"
                        } else {
                            "-"
                        };
                        let updated = self.emit(function, 9, op, vec![old_value, one], true);
                        self.emit(function, 7, "", vec![local, updated], false);
                        updated
                    } else {
                        self.diagnostics.push((
                            "BC0001".into(),
                            *span,
                            "increment target must be a local variable".into(),
                        ));
                        usize::MAX
                    }
                } else {
                    let operand = self.lower_expression(function, operand);
                    self.emit(function, 8, unary_text(*operator), vec![operand], true)
                }
            }
            Expression::Postfix {
                operand,
                operator,
                span,
            } => {
                if matches!(
                    operator,
                    PostfixOperator::Increment | PostfixOperator::Decrement
                ) {
                    if let Expression::Name(name) = operand.as_ref() {
                        let local = self.find_local(&name.text);
                        if local == usize::MAX {
                            self.diagnostics.push((
                                "BC0001".into(),
                                name.span,
                                format!("undefined Bootstrap CIR local `{}`", name.text),
                            ));
                            return usize::MAX;
                        }
                        let old_value = self.emit(function, 6, "", vec![local], true);
                        let one = self.emit(function, 0, "1", vec![], true);
                        let op = if *operator == PostfixOperator::Increment {
                            "+"
                        } else {
                            "-"
                        };
                        let updated = self.emit(function, 9, op, vec![old_value, one], true);
                        self.emit(function, 7, "", vec![local, updated], false);
                        old_value
                    } else {
                        self.diagnostics.push((
                            "BC0001".into(),
                            *span,
                            "increment target must be a local variable".into(),
                        ));
                        usize::MAX
                    }
                } else {
                    self.diagnostics.push((
                        "BC0001".into(),
                        *span,
                        format!(
                            "unsupported Bootstrap CIR expression kind 22 operator `{}`",
                            postfix_text(*operator)
                        ),
                    ));
                    usize::MAX
                }
            }
            Expression::Binary {
                left,
                operator,
                right,
                ..
            } => {
                let left_type = self.expression_type(function, left);
                let right_type = self.expression_type(function, right);
                let is_string_concat = matches!(operator, BinaryOperator::Add)
                    && (left_type == "String"
                        || left_type == "char"
                        || right_type == "String"
                        || right_type == "char");
                let left_val = self.lower_expression(function, left);
                let right_val = self.lower_expression(function, right);
                if is_string_concat {
                    let actual_left = if left_type == "char" {
                        self.emit(function, 21, "", vec![left_val], true)
                    } else {
                        left_val
                    };
                    let actual_right = if right_type == "char" {
                        self.emit(function, 21, "", vec![right_val], true)
                    } else {
                        right_val
                    };
                    self.emit(function, 20, "", vec![actual_left, actual_right], true)
                } else {
                    self.emit(
                        function,
                        9,
                        binary_text(*operator),
                        vec![left_val, right_val],
                        true,
                    )
                }
            }
            Expression::Call {
                callee, arguments, ..
            } => match callee.as_ref() {
                Expression::Name(name) if self.classes.contains(&name.text) => {
                    let mut values = Vec::new();
                    for argument in arguments {
                        values.push(self.lower_expression(function, argument));
                    }
                    self.emit(function, 11, &name.text, values, true)
                }
                Expression::Member { object, member, .. } => {
                    // Special: stdout.write(x) / stderr.write(x) -> emit as print_string call
                    if let Expression::Name(obj_name) = object.as_ref() {
                        if (obj_name.text == "stdout" || obj_name.text == "stderr") && member.text == "write" {
                            let mut values = Vec::new();
                            for argument in arguments {
                                values.push(self.lower_expression(function, argument));
                            }
                            return self.emit(function, 10, "print_string", values, false);
                        }
                    }
                    // Special: File("path").read() / .readLines() lower to a
                    // single runtime helper call so no File object has to exist
                    // in the CIR value space.
                    if let Expression::Call { callee: file_callee, arguments: file_args, .. } = object.as_ref() {
                        if let Expression::Name(file_name) = file_callee.as_ref() {
                            if file_name.text == "File"
                                && (member.text == "read" || member.text == "readLines")
                            {
                                let mut values = Vec::new();
                                for arg in file_args {
                                    values.push(self.lower_expression(function, arg));
                                }
                                let helper = if member.text == "read" {
                                    "file_read"
                                } else {
                                    "file_read_lines"
                                };
                                return self.emit(function, 10, helper, values, true);
                            }
                        }
                    }
                    let mut values = vec![self.lower_expression(function, object)];
                    for argument in arguments {
                        values.push(self.lower_expression(function, argument));
                    }
                    let ty = self.expression_type(function, object);
                    let owner = ty.strip_prefix("object:").unwrap_or(&ty);
                    if ty.starts_with("List<") && member.text == "add" {
                        let element = if ty == "List<int>" { "int" } else { "String" };
                        return self.emit(function, 17, element, values, false);
                    }
                    let has_result = self
                        .find_method(owner, &member.text)
                        .is_some_and(|method| method.return_type != "void");
                    self.emit(
                        function,
                        14,
                        format!("{owner}.{}", member.text),
                        values,
                        has_result,
                    )
                }
                Expression::Name(name) => {
                    let target = self.find_function(&name.text).cloned();
                    if target.as_ref().is_some_and(|target| target.generator) {
                        self.diagnostics.push((
                            "BC0001".into(),
                            name.span,
                            "Bootstrap CIR generator construction/call is not implemented".into(),
                        ));
                        for argument in arguments {
                            self.lower_expression(function, argument);
                        }
                        return usize::MAX;
                    }
                    if name.text != "print" && name.text != "chr" && name.text != "ord" && name.text != "file_read" && name.text != "jsonGetInt" && name.text != "jsonGetString" && name.text != "bootstrap_lexer" && name.text != "bootstrap_parser" && name.text != "bootstrap_cir" && target.is_none() {
                        self.diagnostics.push((
                            "BC0001".into(),
                            name.span,
                            format!("unknown Bootstrap CIR function `{}`", name.text),
                        ));
                        for argument in arguments {
                            self.lower_expression(function, argument);
                        }
                        return usize::MAX;
                    }
                    let mut values = Vec::new();
                    for argument in arguments {
                        let value = self.lower_expression(function, argument);
                        if value == usize::MAX {
                            return usize::MAX;
                        }
                        values.push(value);
                    }
                    let has_result = name.text != "print"
                        && (name.text == "chr" || name.text == "ord" || name.text == "file_read" || name.text == "jsonGetInt" || name.text == "jsonGetString" || name.text == "bootstrap_lexer" || name.text == "bootstrap_parser" || name.text == "bootstrap_cir" || target.is_some_and(|target| target.return_type != "void"));
                    self.emit(function, 10, &name.text, values, has_result)
                }
                // TypeApply: List<int>(), Map<String,int>(), Class<Arg>()
                Expression::TypeApply { callee: inner, arguments: type_args, .. } => {
                    if let Expression::Name(name) = inner.as_ref() {
                        if name.text == "List" {
                            // Lower the Call arguments (constructor args to List)
                            let mut values = Vec::new();
                            for argument in arguments {
                                values.push(self.lower_expression(function, argument));
                            }
                            let element = if type_args.is_empty() { "Object".into() } 
                                else { Self::type_text(&type_args[0]) };
                            self.emit(function, 15, &element, values, true)
                        } else {
                            // Generic class construction like Map<K,V>()
                            let mut values = Vec::new();
                            for argument in arguments {
                                values.push(self.lower_expression(function, argument));
                            }
                            self.emit(function, 11, &name.text, values, true)
                        }
                    } else {
                        // Non-name inside TypeApply - unsupported
                        self.diagnostics.push((
                            "BC0001".into(),
                            callee.span(),
                            "unsupported Bootstrap CIR call target".into(),
                        ));
                        usize::MAX
                    }
                }
                _ => {
                    self.diagnostics.push((
                        "BC0001".into(),
                        callee.span(),
                        "unsupported Bootstrap CIR call target".into(),
                    ));
                    usize::MAX
                }
            },
            Expression::Assignment {
                target,
                operator,
                value,
                span,
            } => {
                if let Expression::Index {
                    object,
                    index,
                    span: target_span,
                } = target.as_ref()
                {
                    if *operator != AssignmentOperator::Assign {
                        self.diagnostics.push((
                            "BC0001".into(),
                            *span,
                            "Bootstrap CIR indexed compound assignment is not implemented".into(),
                        ));
                        return usize::MAX;
                    }
                    let object_value = self.lower_expression(function, object);
                    let index_value = self.lower_expression(function, index);
                    let assigned = self.lower_expression(function, value);
                    let ty = self.expression_type(function, object);
                    if ty.starts_with("List<") || ty.starts_with("Map<") {
                        let protocol = if ty.starts_with("List<") {
                            "List.__set__"
                        } else {
                            "Map.__set__"
                        };
                        self.emit(
                            function,
                            14,
                            protocol,
                            vec![object_value, index_value, assigned],
                            false,
                        );
                        return assigned;
                    }
                    let owner = ty.strip_prefix("object:").unwrap_or(&ty);
                    if let Some(method) = self
                        .find_method(owner, "__set__")
                        .filter(|method| method.is_operator)
                    {
                        self.emit(
                            function,
                            14,
                            format!("{}.__set__", method.owner),
                            vec![object_value, index_value, assigned],
                            method.return_type != "void",
                        );
                        return assigned;
                    }
                    self.diagnostics.push((
                        "BC0001".into(),
                        *target_span,
                        "indexed object has no @operator __set__ method".into(),
                    ));
                    return usize::MAX;
                }
                // Field assignment is handled separately and returns early
                if let Expression::Member { object, member, .. } = target.as_ref() {
                    let object_value = self.lower_expression(function, object);
                    let assigned = self.lower_expression(function, value);
                    let ty = self.expression_type(function, object);
                    let owner = ty.strip_prefix("object:").unwrap_or(&ty);
                    self.emit(
                        function,
                        13,
                        format!("{owner}.{}", member.text),
                        vec![object_value, assigned],
                        false,
                    );
                    return assigned;
                }
                // Local assignment
                let local = if let Expression::Name(name) = target.as_ref() {
                    let local = self.find_local(&name.text);
                    if local == usize::MAX {
                        self.diagnostics.push((
                            "BC0001".into(),
                            name.span,
                            format!("undefined Bootstrap CIR local `{}`", name.text),
                        ));
                        return usize::MAX;
                    }
                    local
                } else {
                    self.diagnostics.push((
                        "BC0001".into(),
                        target.span(),
                        "Bootstrap CIR assignment target must be a local variable or index expression".into(),
                    ));
                    return usize::MAX;
                };
                let value = self.lower_expression(function, value);
                if value == usize::MAX {
                    return usize::MAX;
                }
                if *operator == AssignmentOperator::Assign {
                    self.emit(function, 7, "", vec![local, value], false);
                    value
                } else if let Some(binary) = assignment_binary_text(*operator) {
                    let old_value = self.emit(function, 6, "", vec![local], true);
                    let updated = self.emit(function, 9, binary, vec![old_value, value], true);
                    self.emit(function, 7, "", vec![local, updated], false);
                    updated
                } else {
                    self.diagnostics.push((
                        "BC0001".into(),
                        *span,
                        format!(
                            "unsupported Bootstrap CIR assignment operator `{}`",
                            assignment_text(*operator)
                        ),
                    ));
                    usize::MAX
                }
            }
            Expression::Conditional { condition, then_expression, else_expression, .. } => {
                // The protocol forbids phi nodes, so both arms are evaluated
                // unconditionally and kind 22 Select picks the result. That
                // costs short-circuiting, which the spec documents.
                let condition_val = self.lower_expression(function, condition);
                let then_val = self.lower_expression(function, then_expression);
                let else_val = self.lower_expression(function, else_expression);
                self.emit(function, 22, "", vec![condition_val, then_val, else_val], true)
            }
            Expression::NullCoalesce { span, .. } => {
                self.diagnostics.push((
                    "BC0001".into(),
                    *span,
                    "unsupported Bootstrap CIR expression kind".into(),
                ));
                usize::MAX
            }
            unsupported => {
                self.diagnostics.push((
                    "BC0001".into(),
                    unsupported.span(),
                    "unsupported Bootstrap CIR expression kind".into(),
                ));
                usize::MAX
            }
        }
    }

    fn lower_statement(&mut self, function: &mut FunctionOutput, statement: &Statement) {
        if function.blocks[function.current_block].terminated {
            return;
        }
        match statement {
            Statement::Block(block) => {
                self.enter_scope();
                for statement in &block.statements {
                    self.lower_statement(function, statement);
                }
                self.leave_scope();
            }
            Statement::Variable(variable) => {
                let initializer = variable
                    .initializer
                    .as_ref()
                    .map(|value| self.lower_expression(function, value));
                let ty = variable
                    .ty
                    .as_ref()
                    .map(Self::type_text)
                    .unwrap_or_else(|| {
                        variable
                            .initializer
                            .as_ref()
                            .map(|v| self.expression_type(function, v))
                            .unwrap_or_else(|| "<error>".into())
                    });
                let id = function.parameters.len() + function.locals.len();
                function.locals.push(Local {
                    id,
                    name: variable.name.text.clone(),
                    ty,
                    mutable: matches!(
                        variable.binding,
                        BindingKind::Mutable | BindingKind::Inferred
                    ),
                });
                self.bindings.push(LocalBinding {
                    name: variable.name.text.clone(),
                    id,
                    depth: self.depth,
                    active: true,
                });
                if let Some(initializer) = initializer.filter(|value| *value != usize::MAX) {
                    self.emit(function, 7, "", vec![id, initializer], false);
                }
            }
            Statement::Expression(statement) => {
                self.lower_expression(function, &statement.expression);
            }
            Statement::Return(statement) => {
                if function.generator {
                    if statement.value.is_some() {
                        self.diagnostics.push((
                            "BC0001".into(),
                            statement.span,
                            "Bootstrap CIR generator return cannot include a value".into(),
                        ));
                    } else {
                        Self::terminate(function, 6, vec![]);
                    }
                } else {
                    let values = statement
                        .value
                        .as_ref()
                        .map(|value| self.lower_expression(function, value))
                        .filter(|value| *value != usize::MAX)
                        .map(|value| vec![value])
                        .unwrap_or_default();
                    Self::terminate(function, 2, values);
                }
            }
            Statement::If(statement) => {
                let condition = self.lower_expression(function, &statement.condition);
                let then_block = Self::new_block(function);
                let else_block = Self::new_block(function);
                let merge_block = Self::new_block(function);
                Self::terminate(function, 1, vec![condition, then_block, else_block]);
                function.current_block = then_block;
                self.lower_statement(function, &Statement::Block(statement.then_branch.clone()));
                if !function.blocks[function.current_block].terminated {
                    Self::terminate(function, 0, vec![merge_block]);
                }
                function.current_block = else_block;
                if let Some(else_branch) = &statement.else_branch {
                    self.lower_statement(function, else_branch);
                }
                if !function.blocks[function.current_block].terminated {
                    Self::terminate(function, 0, vec![merge_block]);
                }
                function.current_block = merge_block;
            }
            Statement::When(statement) => {
                let condition_block = Self::new_block(function);
                let body_block = Self::new_block(function);
                let exit_block = Self::new_block(function);
                Self::terminate(function, 0, vec![condition_block]);
                function.current_block = condition_block;
                let condition = self.lower_expression(function, &statement.condition);
                Self::terminate(function, 1, vec![condition, body_block, exit_block]);
                function.current_block = body_block;
                function.break_targets.push(exit_block);
                function.continue_targets.push(condition_block);
                self.lower_statement(function, &Statement::Block(statement.body.clone()));
                function.continue_targets.pop();
                function.break_targets.pop();
                if !function.blocks[function.current_block].terminated {
                    Self::terminate(function, 0, vec![condition_block]);
                }
                function.current_block = exit_block;
            }
            Statement::For(statement) | Statement::ParallelFor(statement) => {
                self.enter_scope();
                if let Some(initializer) = &statement.initializer {
                    self.lower_statement(function, initializer);
                }
                let condition_block = Self::new_block(function);
                let body_block = Self::new_block(function);
                let increment_block = Self::new_block(function);
                let exit_block = Self::new_block(function);
                Self::terminate(function, 0, vec![condition_block]);
                function.current_block = condition_block;
                let condition = statement
                    .condition
                    .as_ref()
                    .map(|value| self.lower_expression(function, value))
                    .unwrap_or_else(|| self.emit(function, 2, "true", vec![], true));
                Self::terminate(function, 1, vec![condition, body_block, exit_block]);
                function.current_block = body_block;
                function.break_targets.push(exit_block);
                function.continue_targets.push(increment_block);
                self.lower_statement(function, &Statement::Block(statement.body.clone()));
                function.continue_targets.pop();
                function.break_targets.pop();
                if !function.blocks[function.current_block].terminated {
                    Self::terminate(function, 0, vec![increment_block]);
                }
                function.current_block = increment_block;
                if let Some(increment) = &statement.increment {
                    self.lower_expression(function, increment);
                }
                Self::terminate(function, 0, vec![condition_block]);
                function.current_block = exit_block;
                self.leave_scope();
            }
            Statement::Break(_) => {
                let target = *function.break_targets.last().unwrap();
                Self::terminate(function, 0, vec![target]);
            }
            Statement::Continue(span) => {
                if let Some(target) = function.continue_targets.last().copied() {
                    Self::terminate(function, 0, vec![target]);
                } else {
                    self.diagnostics.push((
                        "BC0001".into(),
                        *span,
                        "continue is only valid inside a Bootstrap CIR loop".into(),
                    ));
                }
            }
            Statement::Yield(statement) => {
                if !function.generator {
                    self.diagnostics.push((
                        "BC0001".into(),
                        statement.span,
                        "yield requires Bootstrap CIR generator lowering".into(),
                    ));
                    return;
                }
                if Self::expression_contains_call(&statement.value) {
                    self.diagnostics.push((
                        "BC0001".into(),
                        statement.span,
                        "Bootstrap CIR generator yield cannot contain a call in this slice".into(),
                    ));
                    return;
                }
                let value = self.lower_expression(function, &statement.value);
                if value == usize::MAX {
                    return;
                }
                let resume = Self::new_block(function);
                Self::terminate(function, 5, vec![value, resume]);
                function.current_block = resume;
            }
            Statement::Throw(statement) => {
                let value = self.lower_expression(function, &statement.value);
                if value == usize::MAX {
                    return;
                }
                if let Some((target, local)) = self.exception_targets.last().copied() {
                    self.emit(function, 7, "", vec![local, value], false);
                    Self::terminate(function, 0, vec![target]);
                } else {
                    self.emit(function, 19, "", vec![value], false);
                    Self::terminate(function, 4, vec![]);
                }
            }
            Statement::Try(statement) => self.lower_try(function, statement),
            unsupported => {
                self.diagnostics.push((
                    "BC0001".into(),
                    statement_span(unsupported),
                    "unsupported Bootstrap CIR statement kind".into(),
                ));
            }
        }
    }

    fn expression_contains_call(expression: &Expression) -> bool {
        match expression {
            Expression::Call { .. } => true,
            Expression::Group { expression, .. }
            | Expression::Const { expression, .. }
            | Expression::Unary {
                operand: expression,
                ..
            }
            | Expression::Postfix {
                operand: expression,
                ..
            } => Self::expression_contains_call(expression),
            Expression::Binary { left, right, .. } => {
                Self::expression_contains_call(left) || Self::expression_contains_call(right)
            }
            Expression::NullCoalesce { left, .. } => {
                Self::expression_contains_call(left)
            }
            Expression::Assignment { target, value, .. } => {
                Self::expression_contains_call(target) || Self::expression_contains_call(value)
            }
            Expression::Member { object, .. } | Expression::SafeMember { object, .. } => {
                Self::expression_contains_call(object)
            }
            Expression::Index { object, index, .. } => {
                Self::expression_contains_call(object) || Self::expression_contains_call(index)
            }
            Expression::ListLiteral { elements, .. } => {
                elements.iter().any(Self::expression_contains_call)
            }
            _ => false,
        }
    }

    fn statement_contains_call(statement: &Statement) -> bool {
        match statement {
            Statement::Block(block) => block.statements.iter().any(Self::statement_contains_call),
            Statement::Variable(variable) => variable
                .initializer
                .as_ref()
                .is_some_and(Self::expression_contains_call),
            Statement::Expression(statement) => {
                Self::expression_contains_call(&statement.expression)
            }
            Statement::Return(statement) => statement
                .value
                .as_ref()
                .is_some_and(Self::expression_contains_call),
            Statement::Throw(statement) => Self::expression_contains_call(&statement.value),
            Statement::If(statement) => {
                Self::expression_contains_call(&statement.condition)
                    || statement
                        .then_branch
                        .statements
                        .iter()
                        .any(Self::statement_contains_call)
                    || statement
                        .else_branch
                        .as_ref()
                        .is_some_and(|value| Self::statement_contains_call(value))
            }
            Statement::For(statement) => {
                statement
                    .initializer
                    .as_ref()
                    .is_some_and(|value| Self::statement_contains_call(value))
                    || statement
                        .condition
                        .as_ref()
                        .is_some_and(Self::expression_contains_call)
                    || statement
                        .increment
                        .as_ref()
                        .is_some_and(Self::expression_contains_call)
                    || statement
                        .body
                        .statements
                        .iter()
                        .any(Self::statement_contains_call)
            }
            _ => false,
        }
    }

    fn statement_has_finalizer_escape(statement: &Statement, catch_body: bool) -> bool {
        match statement {
            Statement::Return(_) | Statement::Break(_) | Statement::Continue(_) => true,
            Statement::Throw(_) => catch_body,
            Statement::Block(block) => block
                .statements
                .iter()
                .any(|value| Self::statement_has_finalizer_escape(value, catch_body)),
            Statement::If(statement) => {
                statement
                    .then_branch
                    .statements
                    .iter()
                    .any(|value| Self::statement_has_finalizer_escape(value, catch_body))
                    || statement.else_branch.as_ref().is_some_and(|value| {
                        Self::statement_has_finalizer_escape(value, catch_body)
                    })
            }
            Statement::For(statement) => statement
                .body
                .statements
                .iter()
                .any(|value| Self::statement_has_finalizer_escape(value, catch_body)),
            _ => false,
        }
    }

    fn lower_try(&mut self, function: &mut FunctionOutput, statement: &TryStatement) {
        if statement
            .body
            .statements
            .iter()
            .any(Self::statement_contains_call)
        {
            self.diagnostics.push((
                "BC0001".into(),
                statement.span,
                "Bootstrap CIR calls inside try require pending-exception lowering".into(),
            ));
            return;
        }
        if statement.finalizer.is_some()
            && (statement
                .body
                .statements
                .iter()
                .any(|value| Self::statement_has_finalizer_escape(value, false))
                || statement.catches.iter().any(|clause| {
                    clause
                        .body
                        .statements
                        .iter()
                        .any(|value| Self::statement_has_finalizer_escape(value, true))
                }))
        {
            self.diagnostics.push((
                "BC0001".into(),
                statement.span,
                "Bootstrap CIR control flow escaping try/catch with final is not implemented"
                    .into(),
            ));
            return;
        }
        if statement.catches.len() > 1
            || statement
                .catches
                .first()
                .is_some_and(|clause| clause.exception_type.is_some())
        {
            self.diagnostics.push((
                "BC0001".into(),
                statement.span,
                "Bootstrap CIR typed or multiple catch clauses are not implemented".into(),
            ));
            return;
        }
        if statement.catches.is_empty() {
            self.diagnostics.push((
                "BC0001".into(),
                statement.span,
                "Bootstrap CIR try-final without catch is not implemented".into(),
            ));
            return;
        }
        let catch_block = Self::new_block(function);
        let final_block = statement
            .finalizer
            .as_ref()
            .map(|_| Self::new_block(function));
        let merge_block = Self::new_block(function);
        let exception_local = function.parameters.len() + function.locals.len();
        function.locals.push(Local {
            id: exception_local,
            name: "__exception".into(),
            ty: "<exception>".into(),
            mutable: true,
        });
        self.exception_targets.push((catch_block, exception_local));
        self.lower_statement(function, &Statement::Block(statement.body.clone()));
        self.exception_targets.pop();
        if !function.blocks[function.current_block].terminated {
            Self::terminate(function, 0, vec![final_block.unwrap_or(merge_block)]);
        }
        function.current_block = catch_block;
        let clause = &statement.catches[0];
        self.enter_scope();
        let catch_local = function.parameters.len() + function.locals.len();
        function.locals.push(Local {
            id: catch_local,
            name: clause.name.text.clone(),
            ty: "<exception>".into(),
            mutable: false,
        });
        self.bindings.push(LocalBinding {
            name: clause.name.text.clone(),
            id: catch_local,
            depth: self.depth,
            active: true,
        });
        let exception_value = self.emit(function, 6, "", vec![exception_local], true);
        self.emit(function, 7, "", vec![catch_local, exception_value], false);
        self.lower_statement(function, &Statement::Block(clause.body.clone()));
        self.leave_scope();
        if !function.blocks[function.current_block].terminated {
            Self::terminate(function, 0, vec![final_block.unwrap_or(merge_block)]);
        }
        if let (Some(finalizer), Some(block)) = (&statement.finalizer, final_block) {
            function.current_block = block;
            self.lower_statement(function, &Statement::Block(finalizer.clone()));
            if !function.blocks[function.current_block].terminated {
                Self::terminate(function, 0, vec![merge_block]);
            }
        }
        function.current_block = merge_block;
    }

    fn begin_function(&mut self, info: FunctionInfo) -> FunctionOutput {
        self.bindings.clear();
        self.exception_targets.clear();
        self.next_value = 0;
        self.depth = 1;
        FunctionOutput {
            info,
            parameters: Vec::new(),
            locals: Vec::new(),
            blocks: vec![BlockOutput {
                id: 0,
                instructions: Vec::new(),
                terminator: (3, Vec::new()),
                terminated: false,
            }],
            current_block: 0,
            break_targets: Vec::new(),
            continue_targets: Vec::new(),
            generator: false,
        }
    }

    fn add_parameter(&mut self, function: &mut FunctionOutput, name: &str, ty: String) -> usize {
        let id = function.parameters.len();
        function.parameters.push(Parameter {
            id,
            name: name.into(),
            ty,
        });
        self.bindings.push(LocalBinding {
            name: name.into(),
            id,
            depth: self.depth,
            active: true,
        });
        id
    }

    fn lower_functions(&mut self) {
        let mut index = 0;
        for declaration in &self.unit.declarations {
            match declaration {
                Declaration::Class(class) => {
                    let owner = &class.name.text;
                    for constructor in &class.constructors {
                        let mut function = self.begin_function(self.functions[index].clone());
                        index += 1;
                        self.add_parameter(&mut function, "$this", format!("object:{owner}"));
                        for parameter in &constructor.parameters {
                            if let ConstructorParameter::Field { name, .. } = parameter {
                                let field = self.find_field(owner, &name.text).unwrap();
                                let local = self.add_parameter(&mut function, &name.text, field.ty);
                                let object = self.emit(&mut function, 6, "", vec![0], true);
                                let value = self.emit(&mut function, 6, "", vec![local], true);
                                self.emit(
                                    &mut function,
                                    13,
                                    format!("{owner}.{}", name.text),
                                    vec![object, value],
                                    false,
                                );
                            }
                        }
                        Self::terminate(&mut function, 2, vec![]);
                        self.output.push(function);
                    }
                    for method in &class.methods {
                        let mut function = self.begin_function(self.functions[index].clone());
                        index += 1;
                        self.add_parameter(&mut function, "$this", format!("object:{owner}"));
                        self.bindings.push(LocalBinding {
                            name: "this".into(),
                            id: 0,
                            depth: self.depth,
                            active: true,
                        });
                        for parameter in &method.function.parameters {
                            self.add_parameter(
                                &mut function,
                                &parameter.name.text,
                                Self::type_text(&parameter.ty),
                            );
                        }
                        for statement in &method.function.body.statements {
                            self.lower_statement(&mut function, statement);
                        }
                        Self::close_fallthrough(&mut function);
                        self.output.push(function);
                    }
                }
                Declaration::Function(declaration) => {
                    let mut function = self.begin_function(self.functions[index].clone());
                    index += 1;
                    if declaration.mode == FunctionMode::AsyncGenerator {
                        self.diagnostics.push((
                            "BC0001".into(),
                            declaration.span,
                            "Bootstrap CIR async* generators are not implemented".into(),
                        ));
                    }
                    function.generator = declaration.mode == FunctionMode::SyncGenerator;
                    for parameter in &declaration.parameters {
                        self.add_parameter(
                            &mut function,
                            &parameter.name.text,
                            Self::type_text(&parameter.ty),
                        );
                    }
                    if function.generator
                        && declaration.body.statements.iter().any(|statement| {
                            matches!(
                                statement,
                                Statement::If(_)
                                    | Statement::For(_)
                                    | Statement::Try(_)
                                    | Statement::Break(_)
                                    | Statement::Continue(_)
                            )
                        })
                    {
                        self.diagnostics.push((
                            "BC0001".into(),
                            declaration.span,
                            "Bootstrap CIR generator control flow is not implemented in the linear slice".into(),
                        ));
                    } else {
                        for statement in &declaration.body.statements {
                            self.lower_statement(&mut function, statement);
                        }
                    }
                    if function.generator && !function.blocks[function.current_block].terminated {
                        Self::terminate(&mut function, 6, vec![]);
                    }
                    Self::close_fallthrough(&mut function);
                    self.output.push(function);
                }
                _ => {}
            }
        }
    }

    fn format_output(self) -> String {
        let mut output = String::new();
        for function in self.output {
            let _ = writeln!(
                output,
                "F|{}|{}|{}",
                function.info.id, function.info.name, function.info.return_type
            );
            for parameter in function.parameters {
                let _ = writeln!(
                    output,
                    "P|{}|{}|{}|{}",
                    function.info.id, parameter.id, parameter.name, parameter.ty
                );
            }
            for local in function.locals {
                let _ = writeln!(
                    output,
                    "L|{}|{}|{}|{}|{}",
                    function.info.id,
                    local.id,
                    local.name,
                    local.ty,
                    u8::from(local.mutable)
                );
            }
            let mut value_map = HashMap::new();
            let mut next_value = 0usize;
            for block in &function.blocks {
                for instruction in &block.instructions {
                    if instruction.result >= 0 {
                        value_map.insert(instruction.result as usize, next_value);
                        next_value += 1;
                    }
                }
            }
            let map_value = |value: usize| *value_map.get(&value).unwrap_or(&value);
            for block in function.blocks {
                let _ = writeln!(output, "K|{}|{}", function.info.id, block.id);
                for (index, instruction) in block.instructions.iter().enumerate() {
                    let operands = instruction
                        .operands
                        .iter()
                        .enumerate()
                        .map(|(index, value)| {
                            if instruction.kind == 6 || (instruction.kind == 7 && index == 0) {
                                *value
                            } else {
                                map_value(*value)
                            }
                        })
                        .map(|value| value.to_string())
                        .collect::<Vec<_>>()
                        .join(",");
                    let result = if instruction.result >= 0 {
                        map_value(instruction.result as usize) as i64
                    } else {
                        -1
                    };
                    let _ = writeln!(
                        output,
                        "I|{}|{}|{}|{}|{}|{}|{}",
                        function.info.id,
                        block.id,
                        index,
                        instruction.kind,
                        result,
                        instruction.text,
                        operands
                    );
                }
                let operands = block
                    .terminator
                    .1
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        if (block.terminator.0 == 1 && index == 0) || block.terminator.0 == 2 {
                            map_value(*value)
                        } else {
                            *value
                        }
                    })
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                let _ = writeln!(
                    output,
                    "R|{}|{}|{}|{}",
                    function.info.id, block.id, block.terminator.0, operands
                );
            }
        }
        for (code, span, message) in self.diagnostics {
            let _ = writeln!(
                output,
                "D|{code}|{}|{}|{}",
                span.start,
                span.end,
                message.replace('|', "\\|")
            );
        }
        output
    }
}

fn assignment_binary_text(operator: AssignmentOperator) -> Option<&'static str> {
    Some(match operator {
        AssignmentOperator::Power => "**",
        AssignmentOperator::FloorDivide => "~/",
        AssignmentOperator::Add => "+",
        AssignmentOperator::Subtract => "-",
        AssignmentOperator::Multiply => "*",
        AssignmentOperator::Divide => "/",
        AssignmentOperator::Remainder => "%",
        _ => return None,
    })
}

fn assignment_text(operator: AssignmentOperator) -> &'static str {
    match operator {
        AssignmentOperator::Power => "**=",
        AssignmentOperator::FloorDivide => "~/=",
        AssignmentOperator::Assign => "=",
        AssignmentOperator::Add => "+=",
        AssignmentOperator::Subtract => "-=",
        AssignmentOperator::Multiply => "*=",
        AssignmentOperator::Divide => "/=",
        AssignmentOperator::Remainder => "%=",
        AssignmentOperator::BitwiseAnd => "&=",
        AssignmentOperator::BitwiseOr => "|=",
        AssignmentOperator::BitwiseXor => "^=",
        AssignmentOperator::ShiftLeft => "<<=",
        AssignmentOperator::ShiftRight => ">>=",
        AssignmentOperator::UnsignedShiftRight => ">>>=",
        AssignmentOperator::NullCoalesce => "??=",
    }
}

fn postfix_text(operator: PostfixOperator) -> &'static str {
    match operator {
        PostfixOperator::Increment => "++",
        PostfixOperator::Decrement => "--",
        PostfixOperator::NullAssert => "!",
    }
}

fn statement_span(statement: &Statement) -> Span {
    match statement {
        Statement::Block(v) => v.span,
        Statement::Variable(v) => v.span,
        Statement::Expression(v) => v.span,
        Statement::If(v) => v.span,
        Statement::When(v) => v.span,
        Statement::For(v) | Statement::ParallelFor(v) => v.span,
        Statement::ForEach(v) => v.span,
        Statement::Break(v) | Statement::Continue(v) => *v,
        Statement::Return(v) => v.span,
        Statement::Yield(v) => v.span,
        Statement::Throw(v) => v.span,
        Statement::Try(v) => v.span,
        Statement::Parallel(v) => v.span,
        Statement::Signal(v) => v.span,
    }
}

fn unary_text(operator: UnaryOperator) -> &'static str {
    match operator {
        UnaryOperator::Not => "!",
        UnaryOperator::Negate => "-",
        UnaryOperator::Positive => "+",
        UnaryOperator::BitwiseNot => "~",
        UnaryOperator::PreIncrement => "++",
        UnaryOperator::PreDecrement => "--",
    }
}

fn binary_text(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Remainder => "%",
        BinaryOperator::Equal => "==",
        BinaryOperator::NotEqual => "!=",
        BinaryOperator::Less => "<",
        BinaryOperator::LessEqual => "<=",
        BinaryOperator::Greater => ">",
        BinaryOperator::GreaterEqual => ">=",
        BinaryOperator::LogicalAnd => "&&",
        BinaryOperator::LogicalOr => "||",
        BinaryOperator::BitwiseAnd => "&",
        BinaryOperator::BitwiseOr => "|",
        BinaryOperator::BitwiseXor => "^",
        BinaryOperator::ShiftLeft => "<<",
        BinaryOperator::ShiftRight => ">>",
        BinaryOperator::UnsignedShiftRight => ">>>",
        BinaryOperator::Power => "**",
        BinaryOperator::FloorDivide => "~/",
    }
}
