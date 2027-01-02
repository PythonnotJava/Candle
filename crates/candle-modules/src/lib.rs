//! Loading a graph of Candle source modules.

#[cfg(feature = "native-cache")]
pub mod native_inputs;
#[cfg(feature = "native-cache")]
mod parse_cache;

use std::{
    collections::{HashMap, HashSet},
    env, fs,
    ffi::OsStr,
    path::{Path, PathBuf},
};

use candle_ast::{
    CompilationUnit, Declaration, ExportSelection, Expression, FormattedStringPart,
    ImportSelection, Statement,
};
use candle_diagnostics::Diagnostic;
use candle_lexer::lex;
use candle_parser::parse;
use candle_source::{FileId, SourceFile};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModuleId(pub String);

#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub id: ModuleId,
    pub path: PathBuf,
    pub source: SourceFile,
    pub unit: CompilationUnit,
    /// Resolved once by the loader, in the same order as unit.imports.
    pub dependencies: Vec<ModuleId>,
    /// True for the automatically loaded prelude modules. Their top-level
    /// declarations keep their written names and are visible everywhere, so a
    /// program can use `Array<double>`, `DType.Float`, `int.toString()` without
    /// importing anything.
    pub prelude: bool,
}

#[derive(Debug, Default)]
pub struct ModuleGraph {
    pub entry: Option<ModuleId>,
    pub modules: Vec<LoadedModule>,
    pub diagnostics: Vec<Diagnostic>,
}

impl ModuleGraph {
    /// Links all loaded modules while preserving module-private identities.
    /// Dependency declarations receive unique internal names; only explicitly
    /// imported exported names are rewritten into each importing module.
    pub fn linked_unit(&self) -> Result<CompilationUnit, String> {
        let entry = self.entry.as_ref().ok_or("module graph has no entry")?;
        let entry_module = self
            .modules
            .iter()
            .find(|module| &module.id == entry)
            .ok_or("entry module is missing")?;
        let mut declarations = Vec::new();
        let mut doc_scopes = HashMap::new();

        // Keep the defining symbol through re-exports. No path searches or
        // canonicalization during linking, even for a large import diamond.
        let entry_names: HashSet<_> = entry_module.unit.declarations.iter()
            .map(declaration_name).collect();
        let own: Vec<_> = self.modules.iter().map(|module| {
            module.unit.declarations.iter().filter_map(|decl| {
                if matches!(decl, Declaration::Extension(_)) {
                    return None;
                }
                let name = declaration_name(decl);
                let external = matches!(decl, Declaration::Function(f) if f.is_external);
                // An entry declaration shadows a prelude helper. Preserve
                // the latter's identity inside other prelude/library modules.
                let keep = &module.id == entry || (module.prelude && !entry_names.contains(name));
                let target = if keep || external {
                    name.to_owned()
                } else {
                    mangle(module.source.id(), name)
                };
                Some((name.to_owned(), target))
            }).collect::<HashMap<_, _>>()
        }).collect();
        let indices: HashMap<_, _> = self.modules.iter().enumerate()
            .map(|(i, m)| (&m.id, i)).collect();
        let dependencies = self.modules.iter().map(|module| {
            if module.dependencies.len() != module.unit.imports.len() {
                return Err(format!("incomplete dependencies for module {}", module.id.0));
            }
            module.dependencies.iter().map(|id| indices.get(id).copied()
                .ok_or_else(|| format!("missing dependency {}", id.0)))
                .collect::<Result<Vec<_>, _>>()
        }).collect::<Result<Vec<_>, _>>()?;
        let mut exports: Vec<_> = self.modules.iter().zip(&own).map(|(module, names)| {
            let mut table = names.clone();
            match module.unit.exports.as_ref().map(|e| &e.selection) {
                Some(ExportSelection::Only(list)) =>
                    table.retain(|name, _| list.iter().any(|n| &n.text == name)),
                Some(ExportSelection::Except(list)) =>
                    table.retain(|name, _| !list.iter().any(|n| &n.text == name)),
                _ => {}
            }
            table
        }).collect();

        // Only an explicit export list may forward imported names. Revisit
        // cyclic imports until no new bindings appear. Every step adds a
        // previously missing name, so a cycle without a definition terminates.
        loop {
            let mut changed = false;
            for (i, module) in self.modules.iter().enumerate() {
                let Some(ExportSelection::Only(names)) =
                    module.unit.exports.as_ref().map(|e| &e.selection) else { continue };
                for name in names {
                    if exports[i].contains_key(&name.text) {
                        continue;
                    }
                    for (import, &dep) in module.unit.imports.iter().zip(&dependencies[i]) {
                        if import.alias.is_none() && selected(&import.selection, &name.text) {
                            if let Some(target) = exports[dep].get(&name.text).cloned() {
                                exports[i].insert(name.text.clone(), target);
                                changed = true;
                                break;
                            }
                        }
                    }
                }
            }
            if !changed { break; }
        }

        let prelude: HashMap<_, _> = self.modules.iter().zip(&own)
            .filter(|(m, _)| m.prelude)
            .flat_map(|(_, names)| names.iter().map(|(k,v)| (k.clone(), v.clone())))
            .collect();
        for (i, module) in self.modules.iter().enumerate() {
            let own_names = &own[i];
            let mut visible = prelude.clone();
            visible.extend(own_names.clone());
            let mut aliases = HashMap::new();
            for (import, &dep) in module.unit.imports.iter().zip(&dependencies[i]) {
                let table = &exports[dep];
                if let ImportSelection::Only(requested) = &import.selection {
                    for name in requested {
                        if !table.contains_key(&name.text) {
                            return Err(format!(
                                "module `{}` does not export `{}`",
                                self.modules[dep].id.0, name.text
                            ));
                        }
                    }
                }
                if let Some(alias) = &import.alias {
                    aliases.insert(alias.text.clone(), table.clone());
                    continue;
                }
                for (name, target) in table {
                    if !selected(&import.selection, name) { continue; }
                    if let Some(old) = visible.get(name) {
                        // A direct import and a facade can refer to the same
                        // declaration. Distinct definitions still conflict.
                        if old != target {
                            return Err(format!(
                                "imported name `{name}` conflicts in module `{}`", module.id.0
                            ));
                        }
                    } else {
                        visible.insert(name.clone(), target.clone());
                    }
                }
            }

            for declaration in &module.unit.declarations {
                let mut declaration = declaration.clone();
                rewrite_declaration(&mut declaration, own_names, &visible, &aliases)?;
                declarations.push(declaration);
            }
            // Only retain name resolution tables for modules that can query
            // documentation. Local shadowing is resolved by the scoped binder.
            if module.source.text().contains("docOf") && !visible.contains_key("docOf") {
                for import in &module.unit.imports {
                    if let Some(alias) = &import.alias {
                        if let Some(table) = aliases.get_mut(&alias.text) {
                            table.retain(|name, _| selected(&import.selection, name));
                        }
                    }
                }
                doc_scopes.insert(module.source.id(), candle_bind::DocScope { visible, aliases });
            }
        }

        if std::env::var_os("CANDLE_DUMP_LINKED").is_some() {
            eprintln!("=== linked unit declarations ===");
            for declaration in &declarations {
                match declaration {
                    Declaration::Class(class) => {
                        eprintln!(
                            "class {} fields={} methods={}",
                            class.name.text,
                            class.fields.len(),
                            class.methods.len()
                        );
                        for field in &class.fields {
                            eprintln!("   field {} init={}", field.name.text, field.initializer.is_some());
                        }
                    }
                    Declaration::Function(function) => {
                        eprintln!("fn {}", function.name.text);
                    }
                    Declaration::Extension(extension) => {
                        eprintln!("extension {:?}", extension.target);
                    }
                    Declaration::TypeAlias(alias) => eprintln!("alias {}", alias.name.text),
                }
            }
        }
        let mut unit = CompilationUnit {
            imports: entry_module.unit.imports.clone(),
            exports: entry_module.unit.exports.clone(),
            declarations,
            documentation: self.modules.iter()
                .flat_map(|module| module.unit.documentation.iter().cloned()).collect(),
            span: entry_module.unit.span,
        };
        candle_bind::resolve_documentation(&mut unit, doc_scopes).map_err(|error| {
            if let Some(span) = error.span {
                if let Some(source) = self.source(span.file) {
                    if let Some((line, column)) = source.line_column(span.start) {
                        return format!("{}:{line}:{column}: {}", source.name(), error.message);
                    }
                }
            }
            error.message
        })?;
        Ok(unit)
    }

    pub fn source(&self, file: FileId) -> Option<&SourceFile> {
        self.modules
            .iter()
            .find(|module| module.source.id() == file)
            .map(|module| &module.source)
    }
}

fn mangle(file: FileId, name: &str) -> String {
    format!("__candle_m{}_{}", file.0, name)
}

fn selected(selection: &ImportSelection, name: &str) -> bool {
    match selection {
        ImportSelection::All => true,
        ImportSelection::Only(names) => names.iter().any(|n| n.text == name),
        ImportSelection::Except(names) => !names.iter().any(|n| n.text == name),
    }
}

/// Rewrites type references the same way identifiers are rewritten.
///
/// `rewrite_expression` only touches *expressions*, so after a module's
/// declarations are mangled a class name mentioned in a *type* position
/// (`Widget box()`, `List<Widget> children`, `Widget? hit`) still spells the
/// original name and the semantic pass rejects it with "unknown type `Widget`".
/// Types have to be rewritten in lock step with them.
fn rewrite_type(
    ty: &mut candle_ast::TypeRef,
    visible: &HashMap<String, String>,
    aliases: &HashMap<String, HashMap<String, String>>,
) {
    if let Some(replacement) = visible.get(&ty.name.text) {
        ty.name.text = replacement.clone();
    } else if let Some(alias) = aliases.get(&ty.name.text) {
        // `import x as y` style aliases: `y.SomeType` is stored per module.
        if let Some(replacement) = alias.get(&ty.name.text) {
            ty.name.text = replacement.clone();
        }
    }
    for argument in &mut ty.arguments {
        rewrite_type(argument, visible, aliases);
    }
}

fn rewrite_declaration(
    declaration: &mut Declaration,
    own_names: &HashMap<String, String>,
    visible: &HashMap<String, String>,
    aliases: &HashMap<String, HashMap<String, String>>,
) -> Result<(), String> {
    match declaration {
        Declaration::Extension(extension) => {
            rewrite_type(&mut extension.target, visible, aliases);
            for method in &mut extension.methods {
                rewrite_function(&mut method.function, visible, aliases)?;
            }
            for field in &mut extension.fields {
                rewrite_type(&mut field.ty, visible, aliases);
                if let Some(value) = &mut field.initializer {
                    rewrite_expression(value, visible, aliases)?;
                }
            }
        }
        Declaration::TypeAlias(alias) => {
            rewrite_type(&mut alias.target, visible, aliases);
            alias.name.text = own_names
                .get(&alias.name.text)
                .cloned()
                .unwrap_or_else(|| alias.name.text.clone());
        }
        Declaration::Function(function) => {
            function.name.text = own_names
                .get(&function.name.text)
                .cloned()
                .unwrap_or_else(|| function.name.text.clone());
            rewrite_function(function, visible, aliases)?;
        }
        Declaration::Class(class) => {
            class.name.text = own_names
                .get(&class.name.text)
                .cloned()
                .unwrap_or_else(|| class.name.text.clone());
            if let Some(superclass) = &mut class.superclass {
                rewrite_type(superclass, visible, aliases);
            }
            for interface in &mut class.interfaces {
                rewrite_type(interface, visible, aliases);
            }
            for constructor in &mut class.constructors {
                for parameter in &mut constructor.parameters {
                    if let candle_ast::ConstructorParameter::Value(value) = parameter {
                        rewrite_parameter(value, visible, aliases)?;
                    }
                }
                if let Some(args) = &mut constructor.super_arguments {
                    for arg in args {
                        rewrite_expression(arg, visible, aliases)?;
                    }
                }
                rewrite_block(&mut constructor.body, visible, aliases)?;
            }
            for method in &mut class.methods {
                rewrite_function(&mut method.function, visible, aliases)?;
            }
            for field in &mut class.fields {
                rewrite_type(&mut field.ty, visible, aliases);
                if let Some(value) = &mut field.initializer {
                    rewrite_expression(value, visible, aliases)?;
                }
            }
        }
    }
    Ok(())
}

fn rewrite_parameter(
    parameter: &mut candle_ast::Parameter,
    visible: &HashMap<String, String>,
    aliases: &HashMap<String, HashMap<String, String>>,
) -> Result<(), String> {
    rewrite_type(&mut parameter.ty, visible, aliases);
    if let Some(default) = &mut parameter.default_value {
        rewrite_expression(default, visible, aliases)?;
    }
    Ok(())
}

fn rewrite_function(
    function: &mut candle_ast::FunctionDeclaration,
    visible: &HashMap<String, String>,
    aliases: &HashMap<String, HashMap<String, String>>,
) -> Result<(), String> {
    rewrite_type(&mut function.return_type, visible, aliases);
    for parameter in &mut function.parameters {
        rewrite_parameter(parameter, visible, aliases)?;
    }
    for capture in &mut function.closure_capture_types {
        rewrite_type(capture, visible, aliases);
    }
    rewrite_block(&mut function.body, visible, aliases)
}

fn rewrite_block(
    block: &mut candle_ast::Block,
    visible: &HashMap<String, String>,
    aliases: &HashMap<String, HashMap<String, String>>,
) -> Result<(), String> {
    for statement in &mut block.statements {
        rewrite_statement(statement, visible, aliases)?;
    }
    Ok(())
}

fn rewrite_statement(
    statement: &mut Statement,
    visible: &HashMap<String, String>,
    aliases: &HashMap<String, HashMap<String, String>>,
) -> Result<(), String> {
    match statement {
        Statement::Block(block) => rewrite_block(block, visible, aliases)?,
        Statement::Variable(value) => {
            if let Some(ty) = &mut value.ty {
                rewrite_type(ty, visible, aliases);
            }
            if let Some(expression) = &mut value.initializer {
                rewrite_expression(expression, visible, aliases)?;
            }
        }
        Statement::Expression(value) => {
            rewrite_expression(&mut value.expression, visible, aliases)?
        }
        Statement::If(value) => {
            rewrite_expression(&mut value.condition, visible, aliases)?;
            rewrite_block(&mut value.then_branch, visible, aliases)?;
            if let Some(branch) = &mut value.else_branch {
                rewrite_statement(branch, visible, aliases)?;
            }
        }
        Statement::When(value) => {
            rewrite_expression(&mut value.condition, visible, aliases)?;
            rewrite_block(&mut value.body, visible, aliases)?;
        }
        Statement::For(value) => {
            if let Some(initializer) = &mut value.initializer {
                rewrite_statement(initializer, visible, aliases)?;
            }
            if let Some(condition) = &mut value.condition {
                rewrite_expression(condition, visible, aliases)?;
            }
            if let Some(increment) = &mut value.increment {
                rewrite_expression(increment, visible, aliases)?;
            }
            rewrite_block(&mut value.body, visible, aliases)?;
        }
        Statement::ForEach(value) => {
            rewrite_type(&mut value.variable_type, visible, aliases);
            rewrite_expression(&mut value.iterable, visible, aliases)?;
            rewrite_block(&mut value.body, visible, aliases)?;
        }
        Statement::Yield(value) => rewrite_expression(&mut value.value, visible, aliases)?,
        Statement::Return(value) => {
            if let Some(expression) = &mut value.value {
                rewrite_expression(expression, visible, aliases)?;
            }
        }
        Statement::Break(_) | Statement::Continue(_) => {}
        Statement::Throw(value) => rewrite_expression(&mut value.value, visible, aliases)?,
        Statement::Parallel(value) => {
            for section in &mut value.sections {
                rewrite_block(&mut section.body, visible, aliases)?;
            }
        }
        Statement::ParallelFor(value) => {
            if let Some(initializer) = &mut value.initializer {
                rewrite_statement(initializer, visible, aliases)?;
            }
            if let Some(condition) = &mut value.condition {
                rewrite_expression(condition, visible, aliases)?;
            }
            if let Some(increment) = &mut value.increment {
                rewrite_expression(increment, visible, aliases)?;
            }
            rewrite_block(&mut value.body, visible, aliases)?;
        }
        Statement::Signal(value) => rewrite_block(&mut value.body, visible, aliases)?,
        Statement::Try(value) => {
            rewrite_block(&mut value.body, visible, aliases)?;
            for clause in &mut value.catches {
                if let Some(ty) = &mut clause.exception_type {
                    rewrite_type(ty, visible, aliases);
                }
                rewrite_block(&mut clause.body, visible, aliases)?;
            }
            if let Some(block) = &mut value.finalizer {
                rewrite_block(block, visible, aliases)?;
            }
        }
    }
    Ok(())
}

fn rewrite_expression(
    expression: &mut Expression,
    visible: &HashMap<String, String>,
    aliases: &HashMap<String, HashMap<String, String>>,
) -> Result<(), String> {
    match expression {
        Expression::FormattedString { parts, .. } => {
            for part in parts {
                if let FormattedStringPart::Expression(value) = part {
                    rewrite_expression(value, visible, aliases)?;
                }
            }
        }
        Expression::Lambda {
            parameters, body, local_type, ..
        } => {
            if let Some(ty) = local_type {
                rewrite_type(ty, visible, aliases);
            }
            for parameter in parameters {
                rewrite_parameter(parameter, visible, aliases)?;
            }
            rewrite_block(body, visible, aliases)?
        }
        Expression::Closure { captures, .. } => {
            for capture in captures {
                rewrite_expression(capture, visible, aliases)?;
            }
        }
        Expression::CellNew { value, .. } | Expression::CellGet { cell: value, .. } => {
            rewrite_expression(value, visible, aliases)?
        }
        Expression::CellSet { cell, value, .. } => {
            rewrite_expression(cell, visible, aliases)?;
            rewrite_expression(value, visible, aliases)?;
        }
        Expression::ClosureSelf { .. } | Expression::ClosureCapture { .. } => {}
        Expression::NamedArgument { value, .. } => rewrite_expression(value, visible, aliases)?,
        Expression::TypeApply {
            callee: expression,
            arguments,
            ..
        } => {
            // `Map<int, List<Leaf>>()` / `Box<Leaf>(..)` — the type arguments
            // must be renamed in lock step with the class declaration itself.
            // Without this a generic class from an imported module kept its
            // original name ("Leaf") while the declaration side became
            // `__candle_m1_Leaf`, and the type checker saw two different
            // types (`Map__int__List__Leaf` vs `Map__int__List____candle_m1_Leaf`).
            for argument in arguments.iter_mut() {
                rewrite_type(argument, visible, aliases);
            }
            // The callee is a *generic* declaration from another module:
            // `id<Box>(a)` in an importing module is `TypeApply { callee: Name("id") }`.
            // The plain `Expression::Name` arm is a deliberate no-op (a bare name
            // in expression position is usually a local), so without renaming it
            // here the monomorphizer looked for `generic_functions["id"]` and
            // reported "`id` is not generic" — the declaration side had already
            // become `__candle_m1_id`.
            if let Expression::Name(name) = expression.as_ref() {
                if let Some(target) = visible.get(&name.text) {
                    let span = name.span;
                    *expression = Box::new(Expression::Name(candle_ast::Name {
                        text: target.clone(),
                        span,
                    }));
                }
            }
            rewrite_expression(expression, visible, aliases)?;
        }
        Expression::Group { expression, .. }
        | Expression::Const { expression, .. }
        | Expression::Await { expression, .. }
        | Expression::Unary {
            operand: expression,
            ..
        }
        | Expression::Postfix {
            operand: expression,
            ..
        } => rewrite_expression(expression, visible, aliases)?,
        Expression::Index { object, index, .. } | Expression::SafeIndex { object, index, .. } => {
            rewrite_expression(object, visible, aliases)?;
            rewrite_expression(index, visible, aliases)?;
        }
        Expression::TypeAssert {
            expression, target, ..
        } => {
            rewrite_type(target, visible, aliases);
            rewrite_expression(expression, visible, aliases)?
        }
        Expression::Binary { left, right, .. } | Expression::NullCoalesce { left, right, .. } => {
            rewrite_expression(left, visible, aliases)?;
            rewrite_expression(right, visible, aliases)?;
        }
        Expression::Conditional {
            condition,
            then_expression,
            else_expression,
            ..
        } => {
            rewrite_expression(condition, visible, aliases)?;
            rewrite_expression(then_expression, visible, aliases)?;
            rewrite_expression(else_expression, visible, aliases)?;
        }
        Expression::Assignment { target, value, .. } => {
            rewrite_expression(target, visible, aliases)?;
            rewrite_expression(value, visible, aliases)?;
        }
        Expression::Call {
            callee, arguments, ..
        } => {
            // Its argument is a declaration path, not an executable expression.
            // Renaming it here would lose locals shadowing an imported symbol.
            if matches!(callee.as_ref(), Expression::Name(n) if n.text == "docOf")
                && !visible.contains_key("docOf")
            {
                return Ok(());
            }
            for argument in arguments {
                rewrite_expression(argument, visible, aliases)?;
            }
            match callee.as_mut() {
                Expression::Name(name) => {
                    if let Some(target) = visible.get(&name.text) {
                        name.text = target.clone();
                    }
                }
                Expression::SafeMember { object, .. } => {
                    rewrite_expression(object, visible, aliases)?
                }
                Expression::Member { object, member, .. } => {
                    if let Expression::Name(alias) = object.as_ref() {
                        if let Some(module) = aliases.get(&alias.text) {
                            let target = module.get(&member.text).ok_or_else(|| {
                                format!("module `{}` does not export `{}`", alias.text, member.text)
                            })?;
                            let span = callee.span();
                            *callee = Box::new(Expression::Name(candle_ast::Name {
                                text: target.clone(),
                                span,
                            }));
                        } else {
                            // `Theme.useLight()` — a *static* method called on a
                            // class that came from an imported module. The class
                            // name has to be renamed here too; the plain
                            // `rewrite_expression(object)` below is a no-op for a
                            // bare `Name`, so without this the call still named
                            // `Theme` and failed with "undefined variable".
                            let renamed = visible
                                .get(&alias.text)
                                .map(|target| (target.clone(), alias.span));
                            if let Some((target, span)) = renamed {
                                *object = Box::new(Expression::Name(candle_ast::Name {
                                    text: target,
                                    span,
                                }));
                            }
                            rewrite_expression(object, visible, aliases)?;
                        }
                    } else {
                        rewrite_expression(object, visible, aliases)?;
                    }
                }
                other => rewrite_expression(other, visible, aliases)?,
            }
        }
        Expression::Member { object, member, .. } => {
            // `Kind.Box` / `Color.text` / `Space.Md`: the object is a bare name
            // that refers to a class in *this* or an imported module, so it has
            // to be renamed together with the class itself. (The generic
            // `Expression::Name` arm below is a no-op: a bare name in expression
            // position is usually a local, so renaming eagerly would break locals
            // that happen to share a name with a top-level declaration.)
            let renamed = match object.as_ref() {
                Expression::Name(name) => visible
                    .get(&name.text)
                    .map(|target| (target.clone(), name.span)),
                _ => None,
            };
            if let Some((target, span)) = renamed {
                *object = Box::new(Expression::Name(candle_ast::Name {
                    text: target,
                    span,
                }));
            }
            if let Expression::Name(alias) = object.as_ref() {
                if let Some(module) = aliases.get(&alias.text) {
                    let target = module.get(&member.text).ok_or_else(|| {
                        format!("module `{}` does not export `{}`", alias.text, member.text)
                    })?;
                    let span = expression.span();
                    *expression = Expression::Name(candle_ast::Name {
                        text: target.clone(),
                        span,
                    });
                } else {
                    rewrite_expression(object, visible, aliases)?;
                }
            } else {
                rewrite_expression(object, visible, aliases)?;
            }
        }
        Expression::SafeMember { object, .. } => rewrite_expression(object, visible, aliases)?,
        Expression::ListLiteral { elements, .. } => {
            for element in elements {
                rewrite_expression(element, visible, aliases)?;
            }
        }
        Expression::MapLiteral {
            entries,
            key_type,
            value_type,
            ..
        } => {
            for (key, value) in entries {
                rewrite_expression(key, visible, aliases)?;
                rewrite_expression(value, visible, aliases)?;
            }
            if let Some(key_type) = key_type {
                rewrite_type(key_type, visible, aliases);
            }
            if let Some(value_type) = value_type {
                rewrite_type(value_type, visible, aliases);
            }
        }
        Expression::Integer { .. }
        | Expression::Float { .. }
        | Expression::Bool { .. }
        | Expression::String { .. }
        | Expression::Character { .. }
        | Expression::Null { .. }
        | Expression::Name(_) => {}
    }
    Ok(())
}

fn declaration_name(declaration: &Declaration) -> &str {
    match declaration {
        Declaration::Function(function) => &function.name.text,
        Declaration::Class(class) => &class.name.text,
        Declaration::TypeAlias(alias) => &alias.name.text,
        Declaration::Extension(_) => "<extension>",
    }
}

/// Files under `lib/` that are compiled into every program without an
/// explicit `import`. Both named helpers and anonymous extensions are
/// supported. Other modules such as core.convert require an explicit import.
pub const PRELUDE_FILES: &[&str] = &[
    "core/tostring.candle",
    "core/bytes.candle",
    "core/utf8.candle",
    "core/string_ext.candle",
    "core/string_buffer.candle",
    "core/list_methods.candle",
    "core/math_ext.candle",
    "core/json_ext.candle",
    "core/http_ext.candle",
    "core/persist_ext.candle",
    "core/agent_ext.candle",
    "core/process_ext.candle",
    "core/regex_ext.candle",
    "core/time_ext.candle",
    "core/encode_ext.candle",
    "core/fs_ext.candle",
    "concurrent/parallel.candle",
    // Panum: the numeric array (`Array<T>`) is part of the standard library, so
    // its declaration ships in the prelude. Only `array_bootstrap.candle` is
    // loaded here; the fft/linalg/stats/random modules stay import-only.
    "panum/array_bootstrap.candle",
];

pub fn load(entry: impl AsRef<Path>) -> Result<ModuleGraph, String> {
    Loader::new(None, env::var_os("CANDLE_LIB").as_deref()).load(entry.as_ref())
}

/// Third-party packages come from CANDLE_LIB or, when unset, this SDK's pkgs/.
pub fn load_with_sdk(entry: impl AsRef<Path>, sdk: &Path) -> Result<ModuleGraph, String> {
    Loader::new(Some(sdk), env::var_os("CANDLE_LIB").as_deref()).load(entry.as_ref())
}

/// Native build only. Reuse syntax trees before resolving this build's imports.
/// Commands such as check, emit, and the browser playground never write caches.
#[cfg(feature = "native-cache")]
pub fn load_incremental(
    entry: &Path, sdk: &Path, dir: &Path, compiler_key: &str,
) -> Result<ModuleGraph, String> {
    let mut loader = Loader::new(Some(sdk), env::var_os("CANDLE_LIB").as_deref());
    loader.cache = parse_cache::ParseCache::new(dir, compiler_key);
    loader.load(entry)
}

/// Prefer sibling browser adapters for imports, preserving the requested entry.
pub fn load_web_with_sdk(entry: impl AsRef<Path>, sdk: &Path) -> Result<ModuleGraph, String> {
    let mut loader = Loader::new(Some(sdk), env::var_os("CANDLE_LIB").as_deref());
    loader.web = true;
    loader.load(entry.as_ref())
}

/// Load a browser project and its SDK from a closed, read-only file map.
/// Paths are relative to the virtual root, e.g. "project/main.candle" and
/// "sdk/lib/core/bytes.candle". Never fall back to the host filesystem.
pub fn load_web_sources(
    entry: &Path,
    files: &HashMap<PathBuf, String>,
) -> Result<ModuleGraph, String> {
    let mut loader = Loader::new(Some(Path::new("sdk")), None);
    loader.files = Files(Some(files));
    loader.web = true;
    loader.load(entry)
}

#[derive(Clone, Copy, Default)]
struct Files<'a>(Option<&'a HashMap<PathBuf, String>>);

impl Files<'_> {
    fn contains(self, path: &Path) -> bool {
        self.0.map_or_else(|| path.is_file(), |map| map.contains_key(path))
    }

    fn resolve(self, path: &Path) -> Result<PathBuf, String> {
        if self.0.is_none() {
            return normalize(path);
        }
        self.contains(path).then(|| path.to_owned())
            .ok_or_else(|| format!("missing module {}", path.display()))
    }

    fn read(self, path: &Path) -> Result<String, String> {
        if let Some(map) = self.0 {
            return map.get(path).cloned().ok_or_else(|| format!("missing module {}", path.display()));
        }
        fs::read_to_string(path)
            .map_err(|error| format!("cannot read module {}: {error}", path.display()))
    }
}

/// Use the same SDK as explicit standard imports, even when the entry file
/// lives under another checkout. Standalone loaders can discover a local SDK.
fn prelude_paths(entry: &Path, sdk: Option<&Path>, files: Files<'_>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for directory in sdk.into_iter().chain(entry.ancestors().skip(1)) {
        let lib = directory.join("lib");
        if files.contains(&lib.join(PRELUDE_FILES[0])) {
            for relative in PRELUDE_FILES {
                let candidate = lib.join(relative);
                if files.contains(&candidate) {
                    if let Ok(normalized) = files.resolve(&candidate) {
                        found.push(normalized);
                    }
                }
            }
            break;
        }
    }
    found
}

struct Loader<'a> {
    #[cfg(feature = "native-cache")]
    cache: Option<parse_cache::ParseCache>,
    files: Files<'a>,
    web: bool,
    sdk: Option<PathBuf>,
    package_roots: Vec<PathBuf>,
    modules: Vec<LoadedModule>,
    by_path: HashMap<PathBuf, ModuleId>,
    ids: HashSet<ModuleId>,
    diagnostics: Vec<Diagnostic>,
    next_file: u32,
}

impl Loader<'_> {
    fn new(sdk: Option<&Path>, candle_lib: Option<&OsStr>) -> Self {
        // All imports, including transitive dependencies, use the same roots.
        // An explicitly configured but missing directory must not select a
        // different package from the SDK or a project ancestor.
        let mut package_roots: Vec<_> = candle_lib
            .into_iter()
            .flat_map(env::split_paths)
            .filter(|path| !path.as_os_str().is_empty())
            .collect();
        if package_roots.is_empty() {
            if let Some(sdk) = sdk {
                package_roots.push(sdk.join("pkgs"));
            }
        }
        Self {
            #[cfg(feature = "native-cache")]
            cache: None,
            files: Files::default(),
            web: false,
            sdk: sdk.map(Path::to_path_buf),
            package_roots,
            modules: Vec::new(),
            by_path: HashMap::new(),
            ids: HashSet::new(),
            diagnostics: Vec::new(),
            next_file: 0,
        }
    }

    fn load(mut self, entry: &Path) -> Result<ModuleGraph, String> {
        let path = self.files.resolve(entry)?;
        let entry = self.load_module(&path)?;
        // Prelude modules are loaded after the entry so the entry keeps its
        // own un-mangled top-level names.
        for prelude in prelude_paths(&path, self.sdk.as_deref(), self.files) {
            match self.load_module(&prelude) {
                Ok(id) => {
                    if let Some(module) = self.modules.iter_mut().find(|item| item.id == id) {
                        module.prelude = true;
                    }
                }
                // A prelude file that cannot be loaded is a real problem: the
                // names it defines would silently disappear from every program.
                Err(error) => {
                    eprintln!(
                        "candle: prelude `{}` was not loaded: {error}",
                        prelude.display()
                    );
                }
            }
        }
        // Array is in the prelude. Load concrete storage for fixed number
        // arguments even when only typed_data is imported. A user module
        // may bind its type via an alias or generic parameter in another file.
        if let Some(lib) = self.modules.iter()
            .find(|m| m.path.ends_with("lib/typed_data/fixed.candle"))
            .and_then(|m| m.path.parent()?.parent()).map(Path::to_owned)
        {
            let needs_storage = self.modules.iter().any(|m| {
                !m.prelude && !m.path.ends_with("typed_data/fixed.candle")
                    && !m.path.ends_with("typed_data/typed_data.candle")
                    && m.source.text().split(|c:char| !c.is_alphanumeric() && c!='_')
                    .any(|w|matches!(w, "Int8"|"Uint8"|"Int16"|"Uint16"|"Int32"|"Uint32"|"Int64"|"Uint64"|
                        "IntPtr"|"UintPtr"|"Float16"|"BFloat16"|"Float32"|"Float64"))
            });
            if needs_storage {
                self.load_module(&lib.join("typed_data/packed.candle"))?;
                if self.modules.iter().any(|m| !m.prelude && m.source.text().contains("Array")) {
                    self.load_module(&lib.join("panum/packed.candle"))?;
                }
            }
        }
        if self.files.0.is_none() && std::env::var_os("CANDLE_TRACE_PRELUDE").is_some() {
            for module in &self.modules {
                if module.prelude {
                    eprintln!(
                        "candle: prelude module `{}` ({} declarations) {}",
                        module.id.0,
                        module.unit.declarations.len(),
                        module.path.display()
                    );
                }
            }
        }
        Ok(ModuleGraph {
            entry: Some(entry),
            modules: self.modules,
            diagnostics: self.diagnostics,
        })
    }

    fn parse_unit(&mut self, source: &SourceFile) -> Result<CompilationUnit, String> {
        #[cfg(feature = "native-cache")]
        if let Some(cache) = self.cache.as_mut() {
            if let Some(unit) = cache.get(source) {
                return Ok(unit);
            }
        }
        let lexed = lex(source.id(), source.text());
        let parsed = parse(source.text(), &lexed.tokens);
        #[cfg(feature = "native-cache")]
        if lexed.diagnostics.is_empty() && parsed.diagnostics.is_empty() {
            if let (Some(cache), Some(unit)) = (self.cache.as_ref(), parsed.unit.as_ref()) {
                cache.store(source, unit);
            }
        }
        self.diagnostics.extend(lexed.diagnostics);
        self.diagnostics.extend(parsed.diagnostics);
        parsed.unit.ok_or_else(|| format!("module `{}` could not be parsed", source.name()))
    }

    fn load_module(&mut self, path: &Path) -> Result<ModuleId, String> {
        if let Some(id) = self.by_path.get(path) {
            return Ok(id.clone());
        }
        let path = self.files.resolve(path)?;
        if let Some(id) = self.by_path.get(&path) {
            return Ok(id.clone());
        }
        let text = self.files.read(&path)?;
        let file_id = FileId(self.next_file);
        self.next_file += 1;
        let source = SourceFile::new(file_id, path.to_string_lossy().into_owned(), text);
        let unit = self.parse_unit(&source)?;
        // A file stem is a display name, not a unique identity. In
        // particular an entry named main may import another main.candle.
        let mut id = ModuleId(module_name(&path));
        while !self.ids.insert(id.clone()) {
            id.0.push_str(&format!("#{}", file_id.0));
        }
        let mut dependencies = Vec::with_capacity(unit.imports.len());

        // Reserve the path before loading dependencies so shared imports resolve once.
        self.by_path.insert(path.clone(), id.clone());
        let parent = path.parent().unwrap_or(Path::new("."));
        for import in &unit.imports {
            let dependency = resolve_import(
                parent,
                import.path.iter().map(|part| part.text.as_str()),
                &self.package_roots,
                self.sdk.as_deref(),
                self.files,
            )?;
            let dependency = if self.web {
                let adapter = dependency.with_extension("web.candle");
                if self.files.contains(&adapter) {
                    adapter
                } else {
                    dependency
                }
            } else {
                dependency
            };
            dependencies.push(self.load_module(&dependency)?);
            if import.alias.is_some() && !matches!(import.selection, ImportSelection::All) {
                self.diagnostics.push(Diagnostic::error(
                    "M0001",
                    import.span,
                    "an aliased module import cannot also use `export` or `except` selection in the first module implementation",
                ));
            }
        }
        self.modules.push(LoadedModule {
            id: id.clone(),
            path,
            source,
            unit,
            dependencies,
            prelude: false,
        });
        Ok(id)
    }
}

/// Resolve relative files, SDK-owned modules, packages and legacy standard
/// modules in that order. Only packages have a per-package lib/ folder.
fn resolve_import<'a>(
    base: &Path,
    parts: impl Iterator<Item = &'a str>,
    package_roots: &[PathBuf],
    sdk: Option<&Path>,
    files: Files<'_>,
) -> Result<PathBuf, String> {
    let parts: Vec<_> = parts.collect();
    let package = parts.first().ok_or("empty import path")?;
    let filename = format!("{}.candle", parts.last().unwrap());
    let mut local = base.to_path_buf();
    local.extend(&parts[..parts.len() - 1]);
    local.push(&filename);
    if files.contains(&local) {
        return Ok(local);
    }

    // import foo -> foo/lib/foo.candle
    // import foo.bar.baz -> foo/lib/bar/baz.candle
    let mut member = PathBuf::new();
    if parts.len() > 2 {
        member.extend(&parts[1..parts.len() - 1]);
    }
    member.push(&filename);
    // A public library entry point in the SDK owns its submodules too.
    // Stale CANDLE_LIB copies must not replace individual parts of the library.
    if let Some(root) = sdk {
        let directory = root.join("lib").join(package);
        if files.contains(&directory.join(format!("{package}.candle"))) {
            let file = directory.join(&member);
            if files.contains(&file) {
                return Ok(file);
            }
            return Err(format!("cannot resolve SDK module `{}` at {}", parts.join("."), file.display()));
        }
    }
    for root in package_roots {
        let file = root.join(package).join("lib").join(&member);
        if files.contains(&file) {
            return Ok(file);
        }
    }

    let local_std = base
        .ancestors()
        .map(|p| p.join("lib"))
        .find(|p| files.contains(&p.join(PRELUDE_FILES[0])));
    for lib in sdk.map(|root| root.join("lib")).into_iter().chain(local_std) {
        let file = lib.join(package).join(&member);
        if files.contains(&file) {
            return Ok(file);
        }
    }

    let roots = package_roots
        .iter()
        .map(|root| root.join(package).join("lib").join(&member).display().to_string())
        .collect::<Vec<_>>();
    Err(format!(
        "cannot resolve import `{}` from `{}` (local: {}; third-party paths via CANDLE_LIB or SDK/pkgs: {})",
        parts.join("."),
        base.display(),
        local.display(),
        roots.join(", ")
    ))
}

fn normalize(path: &Path) -> Result<PathBuf, String> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(path)
    };
    absolute
        .canonicalize()
        .map_err(|error| format!("cannot resolve `{}`: {error}", absolute.display()))
}

fn module_name(path: &Path) -> String {
    path.file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("module")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_web_projects_resolve_siblings_adapters_and_sdk_without_disk_fallback() {
        let entry = Path::new("project/main.candle");
        let mut files = HashMap::from([
            (entry.to_owned(), "import helper; import util; int main() {return 0;}".to_owned()),
            (PathBuf::from("project/helper.candle"), "int a() => 1;".into()),
            (PathBuf::from("project/helper.web.candle"), "int a() => 2;".into()),
            (PathBuf::from("sdk/lib/util/util.candle"), "int b() => 3;".into()),
            (PathBuf::from("sdk/lib/core/tostring.candle"), String::new()),
        ]);
        let graph = load_web_sources(entry, &files).unwrap();
        assert!(graph.diagnostics.is_empty());
        assert_eq!(graph.modules.len(), 4);
        assert!(graph.modules.iter().any(|m| m.path.ends_with("helper.web.candle")));
        assert!(graph.modules.iter().any(|m| m.prelude));
        files.remove(Path::new("project/helper.candle"));
        assert!(load_web_sources(entry, &files).is_err());
        assert!(load_web_sources(Path::new("Cargo.toml"), &files).is_err());
    }

    #[test]
    fn module_ids_use_file_stems() {
        assert_eq!(module_name(Path::new("src/math.candle")), "math");
    }

    #[test]
    fn prelude_and_panum_imports_share_the_selected_sdk() {
        let root = env::temp_dir().join(format!("candle-nested-sdk-{}", std::process::id()));
        let sdk = root.join("active");
        let entry = root.join("app/main.candle");
        for dir in [&root, &sdk] {
            for file in [PRELUDE_FILES[0], "panum/array_bootstrap.candle", "panum/panum.candle"] {
                let path = dir.join("lib").join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
        }
        let imported = resolve_import(
            entry.parent().unwrap(), ["panum", "array_bootstrap"].into_iter(), &[], Some(&sdk), Files::default(),
        ).unwrap();
        let imported = normalize(&imported).unwrap();
        assert!(prelude_paths(&entry, Some(&sdk), Files::default()).contains(&imported));
        assert!(!prelude_paths(&entry, None, Files::default()).contains(&imported));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sdk_owns_standard_modules_even_with_stale_packages() {
        let root = env::temp_dir().join(format!("candle-std-imports-{}", std::process::id()));
        let sdk = root.join("sdk");
        let packages = root.join("stale");
        for name in ["typed_data", "wasm", "zlib", "csv", "toml", "yaml", "html", "xml", "zip"] {
            for member in [name, "native"] {
                let file = format!("{member}.candle");
                let standard = sdk.join("lib").join(name).join(&file);
                let stale = packages.join(name).join("lib").join(&file);
                for candidate in [&standard, &stale] {
                    fs::create_dir_all(candidate.parent().unwrap()).unwrap();
                    fs::write(candidate, "").unwrap();
                }
                let parts = std::iter::once(name).chain((name != member).then_some(member));
                let result = resolve_import(&root, parts, std::slice::from_ref(&packages), Some(&sdk), Files::default());
                assert_eq!(result.unwrap(), standard);
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn package_roots_are_exclusive_and_ordered() {
        let root = env::temp_dir().join(format!("candle-import-roots-{}", std::process::id()));
        let sdk = root.join("sdk");
        let project = root.join("project");
        let first = root.join("first path");
        let second = root.join("second");
        for dir in [sdk.join("pkgs"), project.join("pkgs"), first.clone(), second.clone()] {
            fs::create_dir_all(dir.join("demo/lib/sub")).unwrap();
            fs::write(dir.join("demo/lib/sub/item.candle"), "class Item {}").unwrap();
        }
        let main = project.join("main.candle");
        fs::write(&main, "import demo.sub.item; int main() { return 0; }").unwrap();
        let target = |value: Option<&OsStr>| {
            let graph = Loader::new(Some(&sdk), value).load(&main).unwrap();
            graph.modules.iter().find(|m| m.id.0 == "item").unwrap().path.clone()
        };
        let sdk_file = sdk.join("pkgs/demo/lib/sub/item.candle").canonicalize().unwrap();
        assert_eq!(target(None), sdk_file);
        assert_eq!(target(Some(OsStr::new(""))), sdk_file);
        let paths = env::join_paths([&first, &second]).unwrap();
        assert_eq!(target(Some(&paths)), first.join("demo/lib/sub/item.candle").canonicalize().unwrap());
        fs::remove_file(first.join("demo/lib/sub/item.candle")).unwrap();
        assert_eq!(target(Some(&paths)), second.join("demo/lib/sub/item.candle").canonicalize().unwrap());
        let err = Loader::new(Some(&sdk), Some(first.as_os_str())).load(&main).unwrap_err();
        assert!(err.contains("CANDLE_LIB") && err.contains("demo.sub.item"));
        fs::create_dir_all(project.join("demo/sub")).unwrap();
        let local = project.join("demo/sub/item.candle");
        fs::write(&local, "class LocalItem {}").unwrap();
        assert_eq!(target(Some(&paths)), local.canonicalize().unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn package_dependencies_require_lib_and_use_the_same_roots() {
        let root = env::temp_dir().join(format!("candle-lib-layout-{}", std::process::id()));
        let sdk = root.join("sdk");
        let custom = root.join("custom");
        for dir in ["sdk/pkgs/b/lib", "sdk/lib/net", "custom/a/lib", "custom/b/candle"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(sdk.join("pkgs/b/lib/b.candle"), "class FromSdk {}").unwrap();
        fs::write(sdk.join("lib/net/http.candle"), "class Standard {}").unwrap();
        fs::write(custom.join("a/lib/a.candle"), "import net.http; import b;").unwrap();
        fs::write(custom.join("b/candle/b.candle"), "class Legacy {}").unwrap();
        fs::write(custom.join("b/b.candle"), "class Flat {}").unwrap();
        let main = root.join("main.candle");
        fs::write(&main, "import a; int main() { return 0; }").unwrap();
        let resolve = || Loader::new(Some(&sdk), Some(custom.as_os_str())).load(&main);
        assert!(resolve().unwrap_err().contains("import `b`"));
        fs::create_dir_all(custom.join("b/lib")).unwrap();
        fs::write(custom.join("b/lib/b.candle"), "class Dependency {}").unwrap();
        let graph = resolve().unwrap();
        assert!(graph.modules.iter().any(|m| m.path.ends_with("custom/b/lib/b.candle")));
        assert!(graph.modules.iter().any(|m| m.path.ends_with("sdk/lib/net/http.candle")));
        fs::remove_dir_all(root).unwrap();
    }

    /// Regression: a type argument inside an *expression* (`Map<int, List<Leaf>>()`)
    /// must be renamed in lock step with the class declaration it names.
    ///
    /// Before the fix `rewrite_expression` walked `Expression::TypeApply` as if it
    /// were a plain wrapper (only recursing into the callee), so the type
    /// arguments kept the un-mangled `Leaf` while the declaration side became
    /// `__candle_mN_Leaf`. The type checker then reported two different types:
    /// `expected Map__int__List____candle_m1_Leaf, found Map__int__List__Leaf`.
    #[test]
    fn generic_type_arguments_in_expressions_are_renamed() {
        let scratch = std::env::temp_dir().join("candle-modules-typeapply-test");
        let _ = fs::remove_dir_all(&scratch);
        fs::create_dir_all(&scratch).unwrap();
        fs::write(scratch.join("leaf.candle"), "class Leaf {\n    int v = 0;\n}\n").unwrap();
        fs::write(
            scratch.join("main.candle"),
            "import leaf;\n\nint main() {\n    Map<int, List<Leaf>> table = Map<int, List<Leaf>>();\n    return 0;\n}\n",
        )
        .unwrap();

        let graph = load(scratch.join("main.candle")).unwrap();
        let linked = graph.linked_unit().unwrap();
        let leaf_name = linked
            .declarations
            .iter()
            .find_map(|declaration| match declaration {
                Declaration::Class(class) if class.name.text.contains("Leaf") => {
                    Some(class.name.text.clone())
                }
                _ => None,
            })
            .expect("the imported class survives linking");
        assert_ne!(leaf_name, "Leaf", "an imported class must be module-mangled");

        let debug = format!("{linked:?}");
        // `Map<int, List<Leaf>>()` appears as two TypeApply applications; both
        // must carry the mangled class name, never the bare `Leaf`.
        assert!(
            !debug.contains("Name {\n                        text: \"Leaf\","),
            "a TypeApply type argument kept its un-mangled name"
        );
        assert!(
            debug.matches(&format!("text: \"{leaf_name}\"")).count() >= 2,
            "expected the mangled name in both the declaration type and the expression"
        );
        let _ = fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_package_without_lib_cannot_supply_modules_from_its_root() {
        let scratch = env::temp_dir().join(format!("candle-flat-test-{}", std::process::id()));
        let module_dir = scratch.join("pkgs/mini");
        fs::create_dir_all(&module_dir).unwrap();
        fs::write(module_dir.join("util.candle"), "// util").unwrap();
        let result = resolve_import(&scratch, ["mini", "util"].into_iter(), &[scratch.join("pkgs")], None, Files::default());
        assert!(result.unwrap_err().contains("mini.util"));
        let _ = fs::remove_dir_all(&scratch);
    }

    fn link_files(files: &[(&str, &str)]) -> Result<CompilationUnit, String> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ID: AtomicUsize = AtomicUsize::new(0);
        let temp = std::env::temp_dir().join(format!(
            "candle-link-{}-{}", std::process::id(), ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&temp).unwrap();
        for (path, contents) in files {
            let dest = temp.join(path);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::write(dest, contents).unwrap();
        }
        let graph = load(temp.join("main.candle")).unwrap();
        fs::remove_dir_all(&temp).unwrap();
        assert!(graph.diagnostics.is_empty(), "{:?}", graph.diagnostics);
        graph.linked_unit()
    }

    #[test]
    fn doc_queries_follow_imports_reexports_and_local_shadowing() {
        let unit = link_files(&[
            ("lib.candle", "/// imported\nint run() => 1;\n/// type\nclass Box<T> {\n/// field\nT value;\n}"),
            ("api.candle", "import lib; export {run, Box};"),
            ("main.candle", r#"import api; import lib alias other;
                int main() {
                    print(docOf(run));
                    print(docOf(other.Box));
                    print(docOf(Box.value));
                    print(docOf(other.Box.value));
                    /// local
                    int run = 2;
                    print(docOf(run));
                    print(docOf(other.run));
                    return 0;
                }"#),
        ]).unwrap();
        let Declaration::Function(main) = unit.declarations.last().unwrap() else { panic!() };
        let mut strings = vec![];
        for statement in &main.body.statements {
            let Statement::Expression(stmt) = statement else { continue };
            let Expression::Call { arguments, .. } = &stmt.expression else { panic!() };
            let [Expression::String { value, .. }] = arguments.as_slice() else { panic!() };
            strings.push(value.as_str());
        }
        assert_eq!(strings, ["imported", "type", "field", "field", "local", "imported"]);
    }

    #[test]
    fn doc_queries_precede_generic_specialization_and_lambda_lifting() {
        let unit = link_files(&[("main.candle", r#"
            /// identity
            T id<T>(T x) => x;
            class Base {
                /// declared
                int value() => 0;
            }
            class Derived inherit Base {}
            reflect Base {
                /// extension
                int value() => 1;
            }
            int main() {
                /// local function
                /// @param x fallback
                String show(
                    /// immediate
                    int x
                ) => docOf(x);
                print(docOf(id));
                print(docOf(Base.value));
                print(docOf(Derived.value));
                print(docOf(show).description);
                print(docOf(show).param("x"));
                return 0;
            }
        "#)]).unwrap();
        let Declaration::Function(main) = unit.declarations.last().unwrap() else { panic!() };
        let Statement::Variable(var) = &main.body.statements[0] else { panic!() };
        let Some(Expression::Lambda { body, .. }) = &var.initializer else { panic!() };
        let Statement::Return(ret) = &body.statements[0] else { panic!() };
        assert!(matches!(&ret.value, Some(Expression::String { value, .. }) if value == "immediate"));
        let expected = ["identity", "declared", "declared", "local function", "immediate"];
        for (i, expected) in expected.iter().enumerate() {
            let Statement::Expression(stmt) = &main.body.statements[i + 1] else { panic!() };
            let Expression::Call { arguments, .. } = &stmt.expression else { panic!() };
            assert!(matches!(&arguments[..], [Expression::String { value, .. }] if value == expected));
        }
    }

    #[test]
    fn doc_queries_respect_visibility_and_never_execute_calls() {
        for (query, message) in [
            ("docOf()", "exactly one"),
            ("docOf(f, f)", "exactly one"),
            ("docOf(f())", "declaration name"),
            ("docOf(1 + 2)", "declaration name"),
            ("docOf(absent)", "unknown declaration"),
            ("docOf(C.noSuchField)", "unknown member"),
            ("docOf(C.secret)", "private member"),
            ("docOf(f).param(f())", "string literal"),
            ("docOf(hidden)", "unknown declaration"),
            ("docOf(lib.hidden)", "does not export"),
        ] {
            let source = format!("import other alias lib; int f() => 0; class C {{ private int secret; }} int main() {{ print({query}); return 0; }}");
            let err = link_files(&[
                ("other.candle", "export {g}; int g() => 0; int hidden() => 0;"),
                ("main.candle", &source),
            ]).unwrap_err();
            assert!(err.contains(message), "{query}: {err}");
        }
    }

    #[test]
    fn explicit_reexports_preserve_identity_across_diamonds_and_repeated_stems() {
        let unit = link_files(&[
            ("sub/main.candle", "class Item {} class Hidden {}"),
            ("middle.candle", "import sub.main except Hidden; export { Item };"),
            ("api.candle", "import middle; export { Item };"),
            ("main.candle", "import api export Item; import sub.main; int main() { Item x = Item(); return 0; }"),
        ]).unwrap();
        let Declaration::Class(item) = &unit.declarations[0] else { panic!() };
        assert_ne!(item.name.text, "Item");
        let Declaration::Function(main) = unit.declarations.last().unwrap() else { panic!() };
        assert_eq!(main.name.text, "main");
        let Statement::Variable(x) = &main.body.statements[0] else { panic!() };
        assert_eq!(x.ty.as_ref().unwrap().name.text, item.name.text);
    }

    #[test]
    fn reexports_respect_selection_and_do_not_hide_conflicts() {
        for import in ["import leaf except A;", "import leaf alias lib;"] {
            let facade = format!("{import} export {{A}};");
            assert!(link_files(&[
                ("leaf.candle", "class A {}"),
                ("api.candle", &facade),
                ("main.candle", "import api export A; int main() { return 0; }")
            ]).unwrap_err().contains("does not export"));
        }
        assert!(link_files(&[
            ("one.candle", "class A {}"),
            ("two.candle", "class A {}"),
            ("main.candle", "import one; import two; int main() { return 0; }")
        ]).unwrap_err().contains("conflicts"));
    }

    #[test]
    fn cyclic_reexports_and_alias_targets_resolve_to_original_type() {
        let unit = link_files(&[
            ("main.candle", "import left export Item; int main() { return 0; }"),
            ("left.candle", "import right; export {Item};"),
            ("right.candle", "import left; import leaf; typedef Other = Item; export {Item};"),
            ("leaf.candle", "class Item {}")
        ]).unwrap();
        let Declaration::Class(item) = &unit.declarations[0] else { panic!() };
        let Declaration::TypeAlias(alias) = &unit.declarations[1] else { panic!() };
        assert_eq!(alias.target.name.text, item.name.text);
    }

    #[test]
    fn standalone_project_uses_sdk_prelude_and_packages() {
        let root = std::env::temp_dir().join(format!("candle-sdk-fallback-{}", std::process::id()));
        let sdk = root.join("sdk");
        let project = root.join("example");
        for path in ["lib/core", "lib/net", "pkgs/demo_sdk/lib"] {
            fs::create_dir_all(sdk.join(path)).unwrap();
        }
        fs::create_dir_all(&project).unwrap();
        fs::write(sdk.join("lib").join(PRELUDE_FILES[0]), "class RootFromSDK {}").unwrap();
        fs::write(sdk.join("lib/net/test_sdk.candle"), "class TestNetwork {}").unwrap();
        fs::write(sdk.join("pkgs/demo_sdk/lib/demo_sdk.candle"), "class TestPackage {}").unwrap();
        let main = project.join("main.candle");
        fs::write(&main, "import net.test_sdk; import demo_sdk; int main() { return 0; }").unwrap();
        let graph = Loader::new(Some(&sdk), None).load(&main).unwrap();
        assert_eq!(graph.modules.len(), 4);
        assert_eq!(graph.modules.iter().filter(|m| m.prelude).count(), 1);
        assert!(graph.diagnostics.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nearby_pkgs_does_not_shadow_the_standard_library() {
        let files = [
            ("main.candle", "import panum.extra; int main() { return 0; }"),
            ("lib/core/tostring.candle", "class Prelude {}"),
            ("lib/panum/extra.candle", "class OptionalModule {}"),
            ("pkgs/panum/lib/extra.candle", "class LocalPackage {}"),
        ];
        let standard = link_files(&files[..3]).unwrap();
        let local = link_files(&files).unwrap();
        assert!(format!("{standard:?}").contains("OptionalModule"));
        assert!(format!("{local:?}").contains("OptionalModule"));
    }

    #[test]
    fn entry_can_shadow_prelude_without_rebinding_the_prelude() {
        let unit = link_files(&[
            ("main.candle", "class Config {} int main() { return 0; }"),
            ("lib/core/tostring.candle", "class Config {} Config make() => Config();")
        ]).unwrap();
        let Declaration::Class(own) = &unit.declarations[0] else { panic!() };
        let Declaration::Class(helper) = &unit.declarations[2] else { panic!() };
        let Declaration::Function(make) = &unit.declarations[3] else { panic!() };
        assert_eq!(own.name.text, "Config");
        assert_ne!(helper.name.text, own.name.text);
        assert_eq!(make.return_type.name.text, helper.name.text);
    }
}
