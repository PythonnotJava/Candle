use candle_ast::*;
use candle_source::Span;
use std::collections::HashMap;

pub fn format(unit: &CompilationUnit) -> String {
    Adapter::new(unit).run()
}

#[derive(Clone)]
struct Symbol {
    id: usize,
    kind: u8,
    name: String,
    ty: u8,
    span: Span,
    mutable: bool,
}

struct FunctionRecord<'a> {
    node: &'a FunctionDeclaration,
    symbol: Symbol,
    parameter_types: Vec<u8>,
}

#[derive(Clone)]
struct MethodRecord {
    owner: String,
    name: String,
    return_type: u8,
    parameter_types: Vec<u8>,
    is_operator: bool,
}

struct Active {
    symbol: Symbol,
    depth: usize,
    active: bool,
}

struct Adapter<'a> {
    unit: &'a CompilationUnit,
    symbols: Vec<Symbol>,
    functions: Vec<FunctionRecord<'a>>,
    methods: Vec<MethodRecord>,
    class_parents: HashMap<String, String>,
    active: Vec<Active>,
    bindings: Vec<(Span, usize)>,
    expression_types: Vec<(Span, u8)>,
    diagnostics: Vec<(String, Span, String)>,
    class_types: Vec<String>,
    depth: usize,
    current_return: u8,
    loop_depth: usize,
    current_yield: Option<u8>,
    current_generator: bool,
    /// Symbol index of the builtin `stdout` value once it has been used.
    stdout_symbol: Option<usize>,
}

impl<'a> Adapter<'a> {
    fn new(unit: &'a CompilationUnit) -> Self {
        Self {
            unit,
            symbols: Vec::new(),
            functions: Vec::new(),
            methods: Vec::new(),
            class_parents: HashMap::new(),
            active: Vec::new(),
            bindings: Vec::new(),
            expression_types: Vec::new(),
            diagnostics: Vec::new(),
            class_types: Vec::new(),
            depth: 0,
            current_return: 0,
            loop_depth: 0,
            current_yield: None,
            current_generator: false,
            stdout_symbol: None,
        }
    }

    fn run(mut self) -> String {
        // Kind 3 marks a builtin function: arity and argument types are not
        // checked, matching how `print` accepts any single printable value.
        let origin = Span::new(self.unit.span.file, 0, 0);
        for (kind, name, ty) in [(3u8, "print", 6u8), (3, "ord", 1), (3, "chr", 4)] {
            let id = self.symbols.len();
            self.symbols.push(Symbol {
                id,
                kind,
                name: name.into(),
                ty,
                span: origin,
                mutable: false,
            });
        }
        self.collect_classes();
        self.collect_functions();
        self.check_functions();
        self.check_methods();
        self.check_main();
        self.output()
    }

    fn type_id(&mut self, ty: &TypeRef) -> u8 {
        match ty.name.text.as_str() {
            "int" => 1,
            "double" => 2,
            "bool" => 3,
            "char" => 4,
            "String" => 5,
            "void" => 6,
            "null" => 7,
            "Map" if ty.arguments.len() == 2 => {
                let key = self.type_id(&ty.arguments[0]);
                let value = self.type_id(&ty.arguments[1]);
                let display = format!(
                    "Map<{},{}>",
                    type_display(key, &self.class_types),
                    type_display(value, &self.class_types)
                );
                self.class_type(&display)
            }
            "List" | "Iterable" | "Stream" if ty.arguments.len() == 1 => {
                let element = self.type_id(&ty.arguments[0]);
                let display = format!(
                    "{}<{}>",
                    ty.name.text,
                    type_display(element, &self.class_types)
                );
                self.class_type(&display)
            }
            other if self.class_types.iter().any(|name| name == other) => {
                (8 + self
                    .class_types
                    .iter()
                    .position(|name| name == other)
                    .unwrap()) as u8
            }
            other => {
                self.diagnostics.push((
                    "BS0001".into(),
                    ty.span,
                    format!("unknown type `{other}`"),
                ));
                0
            }
        }
    }

    /// `char` and `int` are interchangeable, matching the production semantic
    /// analyzer: `codePointAt` returns a char that bootstrap sources store in
    /// int locals and compare against int literals. `int` also widens to
    /// `double` on assignment.
    fn same_type(left: u8, right: u8) -> bool {
        left == right
            || left == 0
            || right == 0
            || matches!((left, right), (1, 4) | (4, 1) | (2, 1))
    }

    /// True when `ty` participates in arithmetic. `char` counts because the
    /// production analyzer treats it as numeric for arithmetic operators.
    fn is_numeric(ty: u8) -> bool {
        matches!(ty, 0 | 1 | 2 | 4)
    }

    /// True when the operands make this a String concatenation. Candle allows
    /// `String + String` and appending a primitive to a String.
    fn is_string_concat(left: u8, right: u8) -> bool {
        if left == 5 {
            return matches!(right, 0 | 1 | 2 | 3 | 4 | 5);
        }
        // `char + String` also concatenates.
        left == 4 && right == 5
    }

    /// True when the operands may be compared. `same_type` models assignability
    /// and is deliberately asymmetric (`double` accepts `int`), so comparison
    /// needs its own symmetric rule: any two numeric operands, or types that
    /// are assignable in either direction.
    fn is_comparable(left: u8, right: u8) -> bool {
        (Self::is_numeric(left) && Self::is_numeric(right))
            || Self::same_type(left, right)
            || Self::same_type(right, left)
    }

    /// True when `target op= value` is allowed: numeric compound assignment or
    /// String append via `+=`.
    fn can_compound_assign(target: u8, value: u8, operator: &AssignmentOperator) -> bool {
        if matches!(operator, AssignmentOperator::Add) && Self::is_string_concat(target, value) {
            return true;
        }
        Self::is_numeric(target) && Self::is_numeric(value)
    }

    /// Element type named inside a generic display such as `List<int>`.
    fn element_of(&mut self, display: &str) -> u8 {
        match (display.find('<'), display.rfind('>')) {
            (Some(open), Some(close)) if open + 1 < close => {
                let inner = display[open + 1..close].to_string();
                self.type_from_display(&inner)
            }
            _ => 0,
        }
    }

    /// Type of a member provided by a builtin type rather than a user class.
    /// Returns 0 (the error type) when `member` is not builtin on `owner`, so
    /// callers fall through to normal class member lookup.
    fn builtin_member_type(&mut self, owner: &str, member: &str) -> u8 {
        if owner == "String" {
            return match member {
                "length" => 1,
                "codePointAt" => 4,
                "substring" | "trim" => 5,
                "startsWith" | "endsWith" | "contains" => 3,
                "iterator" => self.class_type("Iterator<char>"),
                _ => 0,
            };
        }
        if owner == "stdout" {
            return match member {
                "write" | "writeln" | "flush" => 6,
                _ => 0,
            };
        }
        if owner.starts_with("List<") {
            return match member {
                "length" => 1,
                "add" | "clear" => 6,
                "iterator" => {
                    let element = self.element_of(owner);
                    let display = type_display(element, &self.class_types);
                    self.class_type(&format!("Iterator<{display}>"))
                }
                _ => 0,
            };
        }
        if owner.starts_with("Iterator<") {
            return match member {
                "moveNext" => 3,
                "current" => self.element_of(owner),
                _ => 0,
            };
        }
        if owner.starts_with("Map<") {
            return match member {
                "length" => 1,
                "containsKey" => 3,
                _ => 0,
            };
        }
        if owner == "File" {
            return match member {
                "read" => 5,
                "readLines" => self.class_type("List<String>"),
                "write" | "close" => 6,
                "exists" => 3,
                _ => 0,
            };
        }
        0
    }

    /// Result type of a builtin constructor call. `callee` is the call target: a
    /// TypeApply for `List<T>()` / `Map<K,V>()`, or a plain name for
    /// `File(path)`. Returns 0 when this is not a builtin constructor so normal
    /// resolution continues.
    fn builtin_constructor_type(&mut self, callee: &Expression) -> u8 {
        match callee {
            Expression::TypeApply { callee, arguments, .. } => {
                let Expression::Name(name) = callee.as_ref() else {
                    return 0;
                };
                match name.text.as_str() {
                    "List" | "Iterable" | "Stream" if arguments.len() == 1 => {
                        let element = self.type_id(&arguments[0]);
                        let display =
                            format!("{}<{}>", name.text, type_display(element, &self.class_types));
                        self.class_type(&display)
                    }
                    "Map" if arguments.len() == 2 => {
                        let key = self.type_id(&arguments[0]);
                        let value = self.type_id(&arguments[1]);
                        let display = format!(
                            "Map<{},{}>",
                            type_display(key, &self.class_types),
                            type_display(value, &self.class_types)
                        );
                        self.class_type(&display)
                    }
                    _ => 0,
                }
            }
            Expression::Name(name) if name.text == "File" && self.find_class("File").is_none() => {
                self.class_type("File")
            }
            _ => 0,
        }
    }

    fn find_function(&self, name: &str) -> Option<Symbol> {
        self.symbols
            .iter()
            .cloned()
            .find(|symbol| (symbol.kind == 0 || symbol.kind == 3) && symbol.name == name)
    }

    /// Builtin values such as `stdout` are not declared anywhere, so they are
    /// registered the first time a name resolves to them. Registering lazily
    /// keeps them out of dumps for sources that never mention them.
    fn find_builtin_value(&mut self, name: &str) -> Option<Symbol> {
        if name != "stdout" {
            return None;
        }
        if let Some(index) = self.stdout_symbol {
            return Some(self.symbols[index].clone());
        }
        let ty = self.class_type("stdout");
        let id = self.symbols.len();
        let symbol = Symbol {
            id,
            kind: 1,
            name: "stdout".into(),
            ty,
            span: Span::new(self.unit.span.file, 0, 0),
            mutable: false,
        };
        self.symbols.push(symbol.clone());
        self.stdout_symbol = Some(id);
        Some(symbol)
    }

    fn function_index(&self, name: &str) -> Option<usize> {
        self.functions
            .iter()
            .position(|function| function.symbol.name == name)
    }

    fn find_class(&self, name: &str) -> Option<Symbol> {
        self.symbols
            .iter()
            .find(|symbol| symbol.kind == 4 && symbol.name == name)
            .cloned()
    }

    fn find_member(&self, owner: &str, member: &str, kind: u8) -> Option<Symbol> {
        let full = format!("{owner}.{member}");
        self.symbols
            .iter()
            .find(|symbol| symbol.kind == kind && symbol.name == full)
            .cloned()
    }

    fn find_operator_method(&self, owner: &str, name: &str) -> Option<MethodRecord> {
        let mut current = Some(owner);
        while let Some(owner) = current {
            if let Some(method) = self
                .methods
                .iter()
                .find(|method| method.owner == owner && method.name == name && method.is_operator)
            {
                return Some(method.clone());
            }
            current = self.class_parents.get(owner).map(String::as_str);
        }
        None
    }

    fn type_from_display(&mut self, display: &str) -> u8 {
        match display {
            "int" => 1,
            "double" => 2,
            "bool" => 3,
            "char" => 4,
            "String" => 5,
            "void" => 6,
            "null" => 7,
            other => self.class_type(other),
        }
    }

    fn class_type(&mut self, name: &str) -> u8 {
        if let Some(index) = self.class_types.iter().position(|value| value == name) {
            return (8 + index) as u8;
        }
        self.class_types.push(name.to_owned());
        (7 + self.class_types.len()) as u8
    }

    fn collect_classes(&mut self) {
        // Register every class name before any field or signature is resolved.
        // Declaration order is not significant in Candle, so a class may refer
        // to one declared later in the file.
        for declaration in &self.unit.declarations {
            if let Declaration::Class(class) = declaration {
                self.class_type(&class.name.text);
            }
        }
        for declaration in &self.unit.declarations {
            let Declaration::Class(class) = declaration else {
                continue;
            };
            let owner = self.class_type(&class.name.text);
            if let Some(parent) = &class.superclass {
                self.class_parents
                    .insert(class.name.text.clone(), parent.name.text.clone());
            }
            self.symbols.push(Symbol {
                id: self.symbols.len(),
                kind: 4,
                name: class.name.text.clone(),
                ty: owner,
                span: class.span,
                mutable: false,
            });
            for field in &class.fields {
                let ty = self.type_id(&field.ty);
                self.symbols.push(Symbol {
                    id: self.symbols.len(),
                    kind: 5,
                    name: format!("{}.{}", class.name.text, field.name.text),
                    ty,
                    span: field.span,
                    mutable: field.binding == BindingKind::Mutable,
                });
            }
            for constructor in &class.constructors {
                self.symbols.push(Symbol {
                    id: self.symbols.len(),
                    kind: 8,
                    name: format!("{}.__init__", class.name.text),
                    ty: owner,
                    span: constructor.span,
                    mutable: false,
                });
            }
            for method in &class.methods {
                let ty = self.type_id(&method.function.return_type);
                self.symbols.push(Symbol {
                    id: self.symbols.len(),
                    kind: 6,
                    name: format!("{}.{}", class.name.text, method.function.name.text),
                    ty,
                    span: method.function.span,
                    mutable: false,
                });
                let parameter_types = method
                    .function
                    .parameters
                    .iter()
                    .map(|parameter| self.type_id(&parameter.ty))
                    .collect::<Vec<_>>();
                let is_operator = method
                    .annotations
                    .iter()
                    .any(|annotation| annotation.name.text == "operator");
                self.methods.push(MethodRecord {
                    owner: class.name.text.clone(),
                    name: method.function.name.text.clone(),
                    return_type: ty,
                    parameter_types: parameter_types.clone(),
                    is_operator,
                });
                if is_operator
                    && method.function.name.text == "__get__"
                    && parameter_types.len() != 1
                {
                    self.diagnostics.push((
                        "BS0009".into(),
                        method.function.span,
                        "@operator method `__get__` expects exactly one parameter".into(),
                    ));
                }
                if is_operator && method.function.name.text == "__set__" {
                    if parameter_types.len() != 2 {
                        self.diagnostics.push((
                            "BS0009".into(),
                            method.function.span,
                            "@operator method `__set__` expects exactly two parameters".into(),
                        ));
                    }
                    if ty != 6 {
                        self.diagnostics.push((
                            "BS0010".into(),
                            method.function.return_type.span,
                            "@operator method `__set__` must return void".into(),
                        ));
                    }
                }
            }
        }
    }

    fn collect_functions(&mut self) {
        for declaration in &self.unit.declarations {
            let Declaration::Function(function) = declaration else {
                continue;
            };
            if self.find_function(&function.name.text).is_some() {
                self.diagnostics.push((
                    "BS0002".into(),
                    function.span,
                    format!("duplicate function `{}`", function.name.text),
                ));
                continue;
            }
            let return_type = self.type_id(&function.return_type);
            let symbol = Symbol {
                id: self.symbols.len(),
                kind: 0,
                name: function.name.text.clone(),
                ty: return_type,
                span: function.span,
                mutable: false,
            };
            self.symbols.push(symbol.clone());
            let parameter_types = function
                .parameters
                .iter()
                .map(|parameter| self.type_id(&parameter.ty))
                .collect();
            self.functions.push(FunctionRecord {
                node: function,
                symbol,
                parameter_types,
            });
        }
    }

    fn enter_scope(&mut self) {
        self.depth += 1;
    }

    fn leave_scope(&mut self) {
        for binding in &mut self.active {
            if binding.active && binding.depth == self.depth {
                binding.active = false;
            }
        }
        self.depth -= 1;
    }

    fn find_active(&self, name: &str) -> Option<Symbol> {
        self.active
            .iter()
            .rev()
            .find(|binding| binding.active && binding.symbol.name == name)
            .map(|binding| binding.symbol.clone())
    }

    fn declare(&mut self, name: &str, ty: u8, span: Span, mutable: bool, kind: u8) -> Symbol {
        if let Some(existing) = self
            .active
            .iter()
            .find(|binding| {
                binding.active && binding.depth == self.depth && binding.symbol.name == name
            })
            .map(|binding| binding.symbol.clone())
        {
            self.diagnostics
                .push(("BS0003".into(), span, format!("duplicate local `{name}`")));
            return existing;
        }
        let symbol = Symbol {
            id: self.symbols.len(),
            kind,
            name: name.to_owned(),
            ty,
            span,
            mutable,
        };
        self.symbols.push(symbol.clone());
        self.active.push(Active {
            symbol: symbol.clone(),
            depth: self.depth,
            active: true,
        });
        symbol
    }

    fn record_expression(&mut self, expression: &Expression, ty: u8) -> u8 {
        self.expression_types.push((expression.span(), ty));
        ty
    }

    fn check_expression(&mut self, expression: &'a Expression) -> u8 {
        let result = match expression {
            Expression::Integer { .. } => 1,
            Expression::Float { .. } => 2,
            Expression::Bool { .. } => 3,
            Expression::String { .. } => 5,
            Expression::Character { .. } => 4,
            Expression::Null { .. } => 7,
            Expression::Group { expression, .. } => self.check_expression(expression),
            Expression::Name(name) => {
                let symbol = self
                    .find_active(&name.text)
                    .or_else(|| self.find_function(&name.text))
                    .or_else(|| self.find_builtin_value(&name.text));
                if let Some(symbol) = symbol {
                    self.bindings.push((name.span, symbol.id));
                    symbol.ty
                } else {
                    self.diagnostics.push((
                        "BS0004".into(),
                        name.span,
                        format!("undefined name `{}`", name.text),
                    ));
                    0
                }
            }
            Expression::ListLiteral { elements, .. } => {
                let mut element = 0;
                for (index, value) in elements.iter().enumerate() {
                    let ty = self.check_expression(value);
                    if index == 0 {
                        element = ty;
                    } else if !Self::same_type(element, ty) {
                        self.diagnostics.push((
                            "BS0010".into(),
                            value.span(),
                            "list element type mismatch".into(),
                        ));
                    }
                }
                let display = format!("List<{}>", type_display(element, &self.class_types));
                self.class_type(&display)
            }
            Expression::Index {
                object,
                index,
                span,
            } => {
                let object_type = self.check_expression(object);
                let index_type = self.check_expression(index);
                let display = type_display(object_type, &self.class_types);
                if display == "String" {
                    if !Self::same_type(index_type, 1) {
                        self.diagnostics.push((
                            "BS0010".into(),
                            index.span(),
                            "index type does not match __get__ parameter".into(),
                        ));
                    }
                    4
                } else if display.starts_with("List<") {
                    if !Self::same_type(index_type, 1) {
                        self.diagnostics.push((
                            "BS0010".into(),
                            index.span(),
                            "index type does not match __get__ parameter".into(),
                        ));
                    }
                    let element = &display[5..display.len() - 1];
                    self.type_from_display(element)
                } else if display.starts_with("Map<") {
                    let pair = &display[4..display.len() - 1];
                    let (key, value) = pair.split_once(',').unwrap_or(("<error>", "<error>"));
                    let key_type = self.type_from_display(key);
                    if !Self::same_type(index_type, key_type) {
                        self.diagnostics.push((
                            "BS0010".into(),
                            index.span(),
                            "index type does not match __get__ parameter".into(),
                        ));
                    }
                    self.type_from_display(value)
                } else if let Some(method) = self.find_operator_method(&display, "__get__") {
                    if let Some(expected) = method.parameter_types.first() {
                        if !Self::same_type(index_type, *expected) {
                            self.diagnostics.push((
                                "BS0010".into(),
                                index.span(),
                                "index type does not match __get__ parameter".into(),
                            ));
                        }
                    }
                    method.return_type
                } else {
                    self.diagnostics.push((
                        "BS0016".into(),
                        *span,
                        format!("type `{display}` is not indexable"),
                    ));
                    0
                }
            }
            Expression::Member {
                object,
                member,
                span,
            } => {
                let object_type = self.check_expression(object);
                let owner = type_display(object_type, &self.class_types);
                let builtin = self.builtin_member_type(&owner, &member.text);
                if builtin != 0 {
                    builtin
                } else {
                    let symbol = self
                        .find_member(&owner, &member.text, 5)
                        .or_else(|| self.find_member(&owner, &member.text, 6));
                    if let Some(symbol) = symbol {
                        self.bindings.push((*span, symbol.id));
                        symbol.ty
                    } else {
                        self.diagnostics.push((
                            "BS0004".into(),
                            *span,
                            format!("undefined member `{owner}.{}`", member.text),
                        ));
                        0
                    }
                }
            }
            Expression::Unary {
                operator,
                operand,
                span,
                ..
            } => {
                let operand_type = self.check_expression(operand);
                if matches!(
                    operator,
                    UnaryOperator::PreIncrement | UnaryOperator::PreDecrement
                ) {
                    if let Expression::Name(name) = operand.as_ref() {
                        if let Some(target) = self.find_active(&name.text) {
                            if !target.mutable {
                                self.diagnostics.push((
                                    "BS0005".into(),
                                    name.span,
                                    format!("cannot assign to immutable `{}`", name.text),
                                ));
                            }
                            if !matches!(target.ty, 0 | 1 | 2) {
                                self.diagnostics.push((
                                    "BS0006".into(),
                                    *span,
                                    "increment requires int or double variable".into(),
                                ));
                            }
                        } else {
                            self.diagnostics.push((
                                "BS0004".into(),
                                name.span,
                                format!("undefined name `{}`", name.text),
                            ));
                        }
                    } else {
                        self.diagnostics.push((
                            "BS0016".into(),
                            operand.span(),
                            "Bootstrap Semantic increment target must be a local variable".into(),
                        ));
                    }
                    operand_type
                } else if *operator == UnaryOperator::Not {
                    if !Self::same_type(operand_type, 3) {
                        self.diagnostics.push((
                            "BS0006".into(),
                            *span,
                            "operator `!` requires bool".into(),
                        ));
                    }
                    3
                } else {
                    if !matches!(operand_type, 0 | 1 | 2) {
                        self.diagnostics.push((
                            "BS0006".into(),
                            *span,
                            "numeric unary operator requires int or double".into(),
                        ));
                    }
                    operand_type
                }
            }
            Expression::Binary {
                left,
                operator,
                right,
                span,
            } => {
                let left_type = self.check_expression(left);
                let right_type = self.check_expression(right);
                if matches!(
                    operator,
                    BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr
                ) {
                    if !Self::same_type(left_type, 3) || !Self::same_type(right_type, 3) {
                        self.diagnostics.push((
                            "BS0007".into(),
                            *span,
                            "logical operator requires bool operands".into(),
                        ));
                    }
                    3
                } else if matches!(
                    operator,
                    BinaryOperator::Equal
                        | BinaryOperator::NotEqual
                        | BinaryOperator::Less
                        | BinaryOperator::LessEqual
                        | BinaryOperator::Greater
                        | BinaryOperator::GreaterEqual
                ) {
                    if !Self::is_comparable(left_type, right_type) {
                        self.diagnostics.push((
                            "BS0007".into(),
                            *span,
                            "comparison operands have incompatible types".into(),
                        ));
                    }
                    3
                } else if matches!(operator, BinaryOperator::Add)
                    && Self::is_string_concat(left_type, right_type)
                {
                    5
                } else {
                    if !Self::is_numeric(left_type) || !Self::is_numeric(right_type) {
                        self.diagnostics.push((
                            "BS0007".into(),
                            *span,
                            "arithmetic operator requires numeric operands".into(),
                        ));
                    }
                    if left_type == 2 || right_type == 2 {
                        2
                    } else {
                        1
                    }
                }
            }
            Expression::Call {
                callee,
                arguments,
                span,
            } => {
                let builtin_constructed = self.builtin_constructor_type(callee);
                if builtin_constructed != 0 {
                    // Builtin constructor such as `List<T>()` or `File(path)`.
                    for argument in arguments {
                        self.check_expression(argument);
                    }
                    builtin_constructed
                } else if let Expression::Name(name) = callee.as_ref() {
                    if let Some(class) = self.find_class(&name.text) {
                        if let Some(init) = self.find_member(&class.name, "__init__", 8) {
                            self.bindings.push((name.span, init.id));
                        }
                        for argument in arguments {
                            self.check_expression(argument);
                        }
                        class.ty
                    } else if let Some(function) = self.find_function(&name.text) {
                        self.bindings.push((name.span, function.id));
                        let parameter_types = self
                            .function_index(&function.name)
                            .map(|index| self.functions[index].parameter_types.clone())
                            .unwrap_or_default();
                        if function.kind != 3 && parameter_types.len() != arguments.len() {
                            self.diagnostics.push((
                                "BS0009".into(),
                                *span,
                                format!(
                                    "function `{}` expects a different argument count",
                                    function.name
                                ),
                            ));
                        }
                        for (index, argument) in arguments.iter().enumerate() {
                            let argument_type = self.check_expression(argument);
                            if function.kind != 3
                                && parameter_types.get(index).is_some_and(|expected| {
                                    !Self::same_type(argument_type, *expected)
                                })
                            {
                                self.diagnostics.push((
                                    "BS0010".into(),
                                    argument.span(),
                                    "argument type does not match parameter".into(),
                                ));
                            }
                        }
                        function.ty
                    } else {
                        self.diagnostics.push((
                            "BS0008".into(),
                            name.span,
                            "call target is not a function".into(),
                        ));
                        for argument in arguments {
                            self.check_expression(argument);
                        }
                        0
                    }
                } else if let Expression::Member {
                    object,
                    member,
                    span: member_span,
                } = callee.as_ref()
                {
                    let receiver_type = self.check_expression(object);
                    let owner = type_display(receiver_type, &self.class_types);
                    let builtin = self.builtin_member_type(&owner, &member.text);
                    if builtin != 0 {
                        // Builtin methods have no declared symbol, so no binding
                        // record is emitted for them.
                        for argument in arguments {
                            self.check_expression(argument);
                        }
                        builtin
                    } else if let Some(method) = self.find_member(&owner, &member.text, 6) {
                        self.bindings.push((*member_span, method.id));
                        for argument in arguments {
                            self.check_expression(argument);
                        }
                        method.ty
                    } else {
                        self.diagnostics.push((
                            "BS0008".into(),
                            *member_span,
                            "call target is not a function".into(),
                        ));
                        for argument in arguments {
                            self.check_expression(argument);
                        }
                        0
                    }
                } else {
                    self.diagnostics.push((
                        "BS0008".into(),
                        callee.span(),
                        "call target is not a function".into(),
                    ));
                    for argument in arguments {
                        self.check_expression(argument);
                    }
                    0
                }
            }
            Expression::Postfix {
                operand,
                operator,
                span,
            } => {
                let operand_type = self.check_expression(operand);
                if matches!(
                    operator,
                    PostfixOperator::Increment | PostfixOperator::Decrement
                ) {
                    if let Expression::Name(name) = operand.as_ref() {
                        if let Some(target) = self.find_active(&name.text) {
                            if !target.mutable {
                                self.diagnostics.push((
                                    "BS0005".into(),
                                    name.span,
                                    format!("cannot assign to immutable `{}`", name.text),
                                ));
                            }
                            if !matches!(target.ty, 0 | 1 | 2) {
                                self.diagnostics.push((
                                    "BS0006".into(),
                                    *span,
                                    "increment requires int or double variable".into(),
                                ));
                            }
                        } else {
                            self.diagnostics.push((
                                "BS0004".into(),
                                name.span,
                                format!("undefined name `{}`", name.text),
                            ));
                        }
                    } else {
                        self.diagnostics.push((
                            "BS0016".into(),
                            operand.span(),
                            "Bootstrap Semantic increment target must be a local variable".into(),
                        ));
                    }
                    operand_type
                } else {
                    self.diagnostics.push((
                        "BS0016".into(),
                        *span,
                        format!(
                            "unsupported Bootstrap Semantic expression kind 22 operator `{}`",
                            postfix_text(*operator)
                        ),
                    ));
                    0
                }
            }
            Expression::Assignment {
                target,
                operator,
                value,
                ..
            } => {
                if let Expression::Index {
                    object,
                    index,
                    span,
                } = target.as_ref()
                {
                    let object_type = self.check_expression(object);
                    let index_type = self.check_expression(index);
                    let value_type = self.check_expression(value);
                    if *operator != AssignmentOperator::Assign {
                        self.diagnostics.push((
                            "BS0016".into(),
                            expression.span(),
                            "Bootstrap Semantic indexed compound assignment is not implemented"
                                .into(),
                        ));
                    }
                    let display = type_display(object_type, &self.class_types);
                    let expected = if display.starts_with("List<") {
                        Some((1, self.type_from_display(&display[5..display.len() - 1])))
                    } else if display.starts_with("Map<") {
                        let pair = &display[4..display.len() - 1];
                        let (key, item) = pair.split_once(',').unwrap_or(("<error>", "<error>"));
                        Some((self.type_from_display(key), self.type_from_display(item)))
                    } else {
                        self.find_operator_method(&display, "__set__")
                            .map(|method| {
                                (
                                    method.parameter_types.first().copied().unwrap_or(0),
                                    method.parameter_types.get(1).copied().unwrap_or(0),
                                )
                            })
                    };
                    if let Some((expected_index, expected_value)) = expected {
                        if !Self::same_type(index_type, expected_index) {
                            self.diagnostics.push((
                                "BS0010".into(),
                                index.span(),
                                "index type does not match __set__ parameter".into(),
                            ));
                        }
                        if !Self::same_type(value_type, expected_value) {
                            self.diagnostics.push((
                                "BS0010".into(),
                                value.span(),
                                "assigned value does not match __set__ parameter".into(),
                            ));
                        }
                    } else {
                        self.diagnostics.push((
                            "BS0016".into(),
                            *span,
                            format!("type `{display}` does not support indexed assignment"),
                        ));
                    }
                    value_type
                } else if let Expression::Member {
                    object,
                    member,
                    span,
                } = target.as_ref()
                {
                    // Field assignment `object.field = value`. The field is
                    // resolved on the receiver type; `final` fields stay
                    // immutable.
                    let object_type = self.check_expression(object);
                    let value_type = self.check_expression(value);
                    let owner = type_display(object_type, &self.class_types);
                    if let Some(field) = self.find_member(&owner, &member.text, 5) {
                        self.bindings.push((*span, field.id));
                        if !field.mutable {
                            self.diagnostics.push((
                                "BS0005".into(),
                                *span,
                                format!("cannot assign to immutable `{}`", member.text),
                            ));
                        }
                        let compound = *operator != AssignmentOperator::Assign;
                        let supported = matches!(
                            operator,
                            AssignmentOperator::Assign
                                | AssignmentOperator::Add
                                | AssignmentOperator::Subtract
                                | AssignmentOperator::Multiply
                                | AssignmentOperator::Divide
                                | AssignmentOperator::Power
                                | AssignmentOperator::FloorDivide
                                | AssignmentOperator::Remainder
                        );
                        if !supported {
                            self.diagnostics.push((
                                "BS0016".into(),
                                expression.span(),
                                format!(
                                    "unsupported Bootstrap Semantic assignment operator `{}`",
                                    assignment_text(*operator)
                                ),
                            ));
                        } else if compound
                            && !Self::can_compound_assign(field.ty, value_type, operator)
                        {
                            self.diagnostics.push((
                                "BS0007".into(),
                                expression.span(),
                                "compound assignment requires numeric operands".into(),
                            ));
                        } else if !compound && !Self::same_type(field.ty, value_type) {
                            self.diagnostics.push((
                                "BS0010".into(),
                                value.span(),
                                "assigned value has incompatible type".into(),
                            ));
                        }
                        field.ty
                    } else {
                        self.diagnostics.push((
                            "BS0004".into(),
                            *span,
                            format!("undefined member `{owner}.{}`", member.text),
                        ));
                        0
                    }
                } else {
                    let symbol = if let Expression::Name(name) = target.as_ref() {
                        self.find_active(&name.text)
                            .map(|symbol| (name.span, symbol))
                    } else {
                        None
                    };
                    let value_type = self.check_expression(value);
                    if let Some((target_span, symbol)) = symbol {
                        self.bindings.push((target_span, symbol.id));
                        if !symbol.mutable {
                            self.diagnostics.push((
                                "BS0005".into(),
                                target_span,
                                format!("cannot assign to immutable `{}`", symbol.name),
                            ));
                        }
                        let compound = *operator != AssignmentOperator::Assign;
                        let supported = matches!(
                            operator,
                            AssignmentOperator::Assign
                                | AssignmentOperator::Add
                                | AssignmentOperator::Subtract
                                | AssignmentOperator::Multiply
                                | AssignmentOperator::Divide
                                | AssignmentOperator::Power
                                | AssignmentOperator::FloorDivide
                                | AssignmentOperator::Remainder
                        );
                        if !supported {
                            self.diagnostics.push((
                                "BS0016".into(),
                                expression.span(),
                                format!(
                                    "unsupported Bootstrap Semantic assignment operator `{}`",
                                    assignment_text(*operator)
                                ),
                            ));
                        } else if compound
                            && !Self::can_compound_assign(symbol.ty, value_type, operator)
                        {
                            self.diagnostics.push((
                                "BS0007".into(),
                                expression.span(),
                                "compound assignment requires numeric operands".into(),
                            ));
                        } else if !compound && !Self::same_type(symbol.ty, value_type) {
                            self.diagnostics.push((
                                "BS0010".into(),
                                value.span(),
                                "assigned value has incompatible type".into(),
                            ));
                        }
                        symbol.ty
                    } else {
                        let (span, name) = match target.as_ref() {
                            Expression::Name(name) => (name.span, name.text.as_str()),
                            _ => (target.span(), ""),
                        };
                        self.diagnostics.push((if name.is_empty() { "BS0016" } else { "BS0004" }.into(), span, if name.is_empty() { "Bootstrap Semantic assignment target must be a local variable or index expression".into() } else { format!("undefined name `{name}`") }));
                        0
                    }
                }
            }
            _ => {
                self.diagnostics.push((
                    "BS0016".into(),
                    expression.span(),
                    "unsupported Bootstrap Semantic expression kind".into(),
                ));
                0
            }
        };
        self.record_expression(expression, result)
    }

    fn check_block(&mut self, block: &'a Block, create_scope: bool) {
        if create_scope {
            self.enter_scope();
        }
        for statement in &block.statements {
            self.check_statement(statement);
        }
        if create_scope {
            self.leave_scope();
        }
    }

    fn check_statement(&mut self, statement: &'a Statement) {
        match statement {
            Statement::Block(block) => self.check_block(block, true),
            Statement::Variable(variable) => {
                let declared = variable.ty.as_ref().map(|ty| self.type_id(ty));
                let initializer = variable
                    .initializer
                    .as_ref()
                    .map(|expression| self.check_expression(expression));
                let variable_type = declared.or(initializer).unwrap_or(0);
                let mutable = matches!(
                    variable.binding,
                    BindingKind::Inferred | BindingKind::Mutable
                );
                self.declare(
                    &variable.name.text,
                    variable_type,
                    variable.name.span,
                    mutable,
                    2,
                );
                if let (Some(declared), Some(initializer)) = (declared, initializer) {
                    if !Self::same_type(declared, initializer) {
                        self.diagnostics.push((
                            "BS0010".into(),
                            variable.initializer.as_ref().unwrap().span(),
                            "initializer type does not match variable type".into(),
                        ));
                    }
                }
            }
            Statement::Expression(statement) => {
                self.check_expression(&statement.expression);
            }
            Statement::Return(statement) => {
                if self.current_generator {
                    if let Some(value) = &statement.value {
                        self.check_expression(value);
                        self.diagnostics.push((
                            "BS0018".into(),
                            statement.span,
                            "generator return cannot include a value".into(),
                        ));
                    }
                } else {
                    let value = statement
                        .value
                        .as_ref()
                        .map(|value| self.check_expression(value))
                        .unwrap_or(6);
                    if !Self::same_type(value, self.current_return) {
                        self.diagnostics.push((
                            "BS0013".into(),
                            statement.span,
                            "return type does not match function result".into(),
                        ));
                    }
                }
            }
            Statement::If(statement) => {
                let condition = self.check_expression(&statement.condition);
                if !Self::same_type(condition, 3) {
                    self.diagnostics.push((
                        "BS0011".into(),
                        statement.condition.span(),
                        "condition must have type bool".into(),
                    ));
                }
                self.check_block(&statement.then_branch, true);
                if let Some(else_branch) = &statement.else_branch {
                    self.check_statement(else_branch);
                }
            }
            Statement::When(statement) => {
                let condition = self.check_expression(&statement.condition);
                if !Self::same_type(condition, 3) {
                    self.diagnostics.push((
                        "BS0011".into(),
                        statement.condition.span(),
                        "condition must have type bool".into(),
                    ));
                }
                self.loop_depth += 1;
                self.check_block(&statement.body, true);
                self.loop_depth -= 1;
            }
            Statement::For(statement) | Statement::ParallelFor(statement) => {
                self.enter_scope();
                if let Some(initializer) = &statement.initializer {
                    self.check_statement(initializer);
                }
                if let Some(condition) = &statement.condition {
                    let ty = self.check_expression(condition);
                    if !Self::same_type(ty, 3) {
                        self.diagnostics.push((
                            "BS0011".into(),
                            condition.span(),
                            "condition must have type bool".into(),
                        ));
                    }
                }
                if let Some(increment) = &statement.increment {
                    self.check_expression(increment);
                }
                self.loop_depth += 1;
                self.check_block(&statement.body, false);
                self.loop_depth -= 1;
                self.leave_scope();
            }
            Statement::Yield(statement) => {
                let actual = self.check_expression(&statement.value);
                if let Some(expected) = self.current_yield {
                    if !Self::same_type(expected, actual) {
                        self.diagnostics.push((
                            "BS0010".into(),
                            statement.value.span(),
                            "yielded value has incompatible type".into(),
                        ));
                    }
                } else {
                    self.diagnostics.push((
                        "BS0017".into(),
                        statement.span,
                        "yield is only valid inside a generator".into(),
                    ));
                }
            }
            Statement::Break(span) => {
                if self.loop_depth == 0 {
                    self.diagnostics.push((
                        "BS0012".into(),
                        *span,
                        "break is only valid inside a loop".into(),
                    ));
                }
            }
            Statement::Continue(span) => {
                if self.loop_depth == 0 {
                    self.diagnostics.push((
                        "BS0020".into(),
                        *span,
                        "continue is only valid inside a loop".into(),
                    ));
                }
            }
            Statement::Throw(statement) => {
                self.check_expression(&statement.value);
            }
            Statement::Try(statement) => {
                self.check_block(&statement.body, true);
                for clause in &statement.catches {
                    self.enter_scope();
                    let catch_type = clause
                        .exception_type
                        .as_ref()
                        .map(|ty| self.type_id(ty))
                        .unwrap_or(0);
                    self.declare(&clause.name.text, catch_type, clause.span, false, 2);
                    self.check_block(&clause.body, false);
                    self.leave_scope();
                }
                if let Some(finalizer) = &statement.finalizer {
                    self.check_block(finalizer, true);
                }
            }
            _ => self.diagnostics.push((
                "BS0016".into(),
                statement_span(statement),
                "unsupported Bootstrap Semantic statement kind".into(),
            )),
        }
    }

    fn statement_returns(statement: &Statement) -> bool {
        match statement {
            Statement::Return(_) | Statement::Throw(_) => true,
            Statement::Block(block) => block.statements.iter().any(Self::statement_returns),
            Statement::If(statement) => statement.else_branch.as_ref().is_some_and(|else_branch| {
                statement
                    .then_branch
                    .statements
                    .iter()
                    .any(Self::statement_returns)
                    && Self::statement_returns(else_branch)
            }),
            _ => false,
        }
    }

    fn check_functions(&mut self) {
        for index in 0..self.functions.len() {
            let node = self.functions[index].node;
            let return_type = self.functions[index].symbol.ty;
            let parameter_types = self.functions[index].parameter_types.clone();
            self.current_generator = matches!(
                node.mode,
                FunctionMode::SyncGenerator | FunctionMode::AsyncGenerator
            );
            self.current_yield = if self.current_generator {
                node.return_type
                    .arguments
                    .first()
                    .map(|ty| self.type_id(ty))
            } else {
                None
            };
            if self.current_generator {
                let expected = match node.mode {
                    FunctionMode::SyncGenerator => "Iterable",
                    FunctionMode::AsyncGenerator => "Stream",
                    _ => unreachable!(),
                };
                if node.return_type.name.text != expected || node.return_type.arguments.len() != 1 {
                    self.diagnostics.push((
                        "BS0019".into(),
                        node.return_type.span,
                        format!("generator must return `{expected}<T>`"),
                    ));
                }
                self.current_return = 6;
            } else {
                self.current_return = return_type;
            }
            self.enter_scope();
            for (parameter_index, parameter) in node.parameters.iter().enumerate() {
                self.declare(
                    &parameter.name.text,
                    parameter_types[parameter_index],
                    parameter.span,
                    false,
                    1,
                );
            }
            self.check_block(&node.body, false);
            if !self.current_generator
                && return_type != 6
                && !node.body.statements.iter().any(Self::statement_returns)
            {
                self.diagnostics.push((
                    "BS0014".into(),
                    node.span,
                    "non-void function may complete without returning".into(),
                ));
            }
            self.leave_scope();
        }
    }

    fn check_methods(&mut self) {
        for declaration in &self.unit.declarations {
            let Declaration::Class(class) = declaration else {
                continue;
            };
            let owner = (8 + self
                .class_types
                .iter()
                .position(|name| name == &class.name.text)
                .unwrap()) as u8;
            for method in &class.methods {
                self.current_return = self.type_id(&method.function.return_type);
                self.enter_scope();
                self.declare("this", owner, method.function.span, false, 1);
                for parameter in &method.function.parameters {
                    let ty = self.type_id(&parameter.ty);
                    self.declare(&parameter.name.text, ty, parameter.span, false, 1);
                }
                self.check_block(&method.function.body, false);
                self.leave_scope();
            }
        }
    }

    fn check_main(&mut self) {
        let Some(main) = self.find_function("main") else {
            self.diagnostics.push((
                "BS0015".into(),
                self.unit.span,
                "program requires `int main()`".into(),
            ));
            return;
        };
        let parameter_count = self
            .function_index("main")
            .map(|index| self.functions[index].parameter_types.len())
            .unwrap_or(0);
        if main.ty != 1 || parameter_count != 0 {
            self.diagnostics.push((
                "BS0015".into(),
                main.span,
                "main must have signature `int main()`".into(),
            ));
        }
    }

    fn output(self) -> String {
        use std::fmt::Write;
        let mut output = String::new();
        for (id, kind, display) in [
            (0, 0, "<error>"),
            (1, 1, "int"),
            (2, 2, "double"),
            (3, 3, "bool"),
            (4, 4, "char"),
            (5, 5, "String"),
            (6, 6, "void"),
            (7, 7, "null"),
        ] {
            let _ = writeln!(output, "Y|{id}|{kind}|{display}");
        }
        for (index, name) in self.class_types.iter().enumerate() {
            let _ = writeln!(output, "Y|{}|8|{}", 8 + index, name);
        }
        for symbol in self.symbols {
            let _ = writeln!(
                output,
                "S|{}|{}|{}|{}|{}|{}|{}",
                symbol.id,
                symbol.kind,
                symbol.span.start,
                symbol.span.end,
                symbol.name,
                symbol.ty,
                u8::from(symbol.mutable)
            );
        }
        for (span, symbol) in self.bindings {
            let _ = writeln!(output, "B|{}|{}|{symbol}", span.start, span.end);
        }
        for (span, ty) in self.expression_types {
            let _ = writeln!(output, "E|{}|{}|{ty}", span.start, span.end);
        }
        for (code, span, message) in self.diagnostics {
            let _ = writeln!(
                output,
                "D|{code}|{}|{}|{}",
                span.start,
                span.end,
                escape(&message)
            );
        }
        output
    }
}

fn postfix_text(operator: PostfixOperator) -> &'static str {
    match operator {
        PostfixOperator::Increment => "++",
        PostfixOperator::Decrement => "--",
        PostfixOperator::NullAssert => "!",
    }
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

fn statement_span(statement: &Statement) -> Span {
    match statement {
        Statement::Block(v) => v.span,
        Statement::Variable(v) => v.span,
        Statement::Expression(v) => v.span,
        Statement::If(v) => v.span,
        Statement::When(v) => v.span,
        Statement::For(v) => v.span,
        Statement::ForEach(v) => v.span,
        Statement::Break(v) | Statement::Continue(v) => *v,
        Statement::Return(v) => v.span,
        Statement::Yield(v) => v.span,
        Statement::Throw(v) => v.span,
        Statement::Try(v) => v.span,
        Statement::Parallel(v) => v.span,
        Statement::ParallelFor(v) => v.span,
        Statement::Signal(v) => v.span,
    }
}

fn type_display(id: u8, classes: &[String]) -> String {
    match id {
        0 => "<error>".into(),
        1 => "int".into(),
        2 => "double".into(),
        3 => "bool".into(),
        4 => "char".into(),
        5 => "String".into(),
        6 => "void".into(),
        7 => "null".into(),
        other => classes
            .get((other - 8) as usize)
            .cloned()
            .unwrap_or_else(|| "<error>".into()),
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('|', "\\|")
}
