//! Loading a graph of Candle source modules.

use std::{
    collections::{HashMap, HashSet},
    fs,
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

        for module in &self.modules {
            let is_entry = &module.id == entry;
            let keep_name = is_entry || module.prelude;
            let own_names: HashMap<String, String> = module
                .unit
                .declarations
                .iter()
                .map(|declaration| {
                    let name = declaration_name(declaration).to_owned();
                    let linked = if keep_name {
                        name.clone()
                    } else {
                        mangle(module.source.id(), &name)
                    };
                    (name, linked)
                })
                .collect();
            let mut visible = own_names.clone();
            // Prelude names (Array, DType, Slice, ...) are in scope everywhere.
            if !module.prelude {
                for prelude in &self.modules {
                    if !prelude.prelude {
                        continue;
                    }
                    for declaration in &prelude.unit.declarations {
                        // `reflect` extensions are anonymous (`<extension>`), they
                        // are found by type, not by name, so they must not be
                        // injected into the name table (every file has one).
                        if matches!(declaration, Declaration::Extension(_)) {
                            continue;
                        }
                        let name = declaration_name(declaration).to_owned();
                        if visible.contains_key(&name) {
                            continue;
                        }
                        visible.insert(name.clone(), name);
                    }
                }
            }
            let mut aliases: HashMap<String, HashMap<String, String>> = HashMap::new();
            let parent = module.path.parent().unwrap_or(Path::new("."));

            for import in &module.unit.imports {
                let dependency_path = normalize(&resolve_import(
                    parent,
                    import.path.iter().map(|part| part.text.as_str()),
                )?)?;
                let dependency = self
                    .modules
                    .iter()
                    .find(|candidate| candidate.path == dependency_path)
                    .ok_or_else(|| {
                        format!(
                            "loaded dependency `{}` is missing",
                            dependency_path.display()
                        )
                    })?;
                let exported = exported_name_set(&dependency.unit);
                if let ImportSelection::Only(requested) = &import.selection {
                    for name in requested {
                        if !exported.contains(&name.text) {
                            return Err(format!(
                                "module `{}` does not export `{}`",
                                dependency.id.0, name.text
                            ));
                        }
                    }
                }
                let selected = select_imported_names(&exported, &import.selection);
                let linked: HashMap<String, String> = selected
                    .into_iter()
                    .map(|name| (name.clone(), mangle(dependency.source.id(), &name)))
                    .collect();
                if let Some(alias) = &import.alias {
                    aliases.insert(alias.text.clone(), linked);
                } else {
                    for (name, target) in linked {
                        if visible.insert(name.clone(), target).is_some() {
                            return Err(format!(
                                "imported name `{name}` conflicts in module `{}`",
                                module.id.0
                            ));
                        }
                    }
                }
            }

            for declaration in &module.unit.declarations {
                let mut declaration = declaration.clone();
                rewrite_declaration(&mut declaration, &own_names, &visible, &aliases)?;
                declarations.push(declaration);
            }
        }

        Ok(CompilationUnit {
            imports: entry_module.unit.imports.clone(),
            exports: entry_module.unit.exports.clone(),
            declarations,
            span: entry_module.unit.span,
        })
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

fn exported_name_set(unit: &CompilationUnit) -> HashSet<String> {
    let all: HashSet<String> = unit
        .declarations
        .iter()
        .map(|declaration| declaration_name(declaration).to_owned())
        .collect();
    match unit.exports.as_ref().map(|export| &export.selection) {
        None | Some(ExportSelection::All) => all,
        Some(ExportSelection::Only(names)) => names
            .iter()
            .filter_map(|name| all.contains(&name.text).then(|| name.text.clone()))
            .collect(),
        Some(ExportSelection::Except(names)) => {
            let excluded: HashSet<_> = names.iter().map(|name| name.text.as_str()).collect();
            all.into_iter()
                .filter(|name| !excluded.contains(name.as_str()))
                .collect()
        }
    }
}

fn select_imported_names(
    exported: &HashSet<String>,
    selection: &ImportSelection,
) -> HashSet<String> {
    match selection {
        ImportSelection::All => exported.clone(),
        ImportSelection::Only(names) => names
            .iter()
            .filter_map(|name| exported.contains(&name.text).then(|| name.text.clone()))
            .collect(),
        ImportSelection::Except(names) => {
            let excluded: HashSet<_> = names.iter().map(|name| name.text.as_str()).collect();
            exported
                .iter()
                .filter(|name| !excluded.contains(name.as_str()))
                .cloned()
                .collect()
        }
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
            for method in &mut extension.methods {
                rewrite_block(&mut method.function.body, visible, aliases)?;
            }
            for field in &mut extension.fields {
                if let Some(value) = &mut field.initializer {
                    rewrite_expression(value, visible, aliases)?;
                }
            }
        }
        Declaration::TypeAlias(alias) => {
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
            rewrite_block(&mut function.body, visible, aliases)?;
        }
        Declaration::Class(class) => {
            class.name.text = own_names
                .get(&class.name.text)
                .cloned()
                .unwrap_or_else(|| class.name.text.clone());
            for constructor in &mut class.constructors {
                rewrite_block(&mut constructor.body, visible, aliases)?;
            }
            for method in &mut class.methods {
                rewrite_block(&mut method.function.body, visible, aliases)?;
            }
            for field in &mut class.fields {
                if let Some(value) = &mut field.initializer {
                    rewrite_expression(value, visible, aliases)?;
                }
            }
        }
    }
    Ok(())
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
        Expression::Lambda { body, .. } => rewrite_block(body, visible, aliases)?,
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
            callee: expression, ..
        }
        | Expression::Group { expression, .. }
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
        Expression::TypeAssert { expression, .. } => {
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
        Expression::MapLiteral { entries, .. } => {
            for (key, value) in entries {
                rewrite_expression(key, visible, aliases)?;
                rewrite_expression(value, visible, aliases)?;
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
/// explicit `import`. They only contain `reflect` extensions (anonymous
/// declarations), so they never introduce names into the entry module scope:
/// module-private top-level functions stay mangled and unusable without
/// `import`, which is why `lib/core/convert.candle` and `lib/core/list_ext.candle`
/// are NOT prelude but must be imported explicitly.
pub const PRELUDE_FILES: &[&str] = &[
    "core/tostring.candle",
    "core/string_ext.candle",
    "core/list_methods.candle",
    "core/math_ext.candle",
    // Panum: the numeric array (`Array<T>`) is part of the standard library, so
    // its declaration ships in the prelude. Only `array_bootstrap.candle` is
    // loaded here; the fft/linalg/stats/random modules stay import-only.
    "panum/array_bootstrap.candle",
];

pub fn load(entry: impl AsRef<Path>) -> Result<ModuleGraph, String> {
    Loader::new().load(entry.as_ref())
}

/// Walk up from the entry file looking for a `lib/` directory that holds the
/// prelude sources. Returns the ones that actually exist; a missing prelude
/// (e.g. a program outside the repository) is not an error.
fn prelude_paths(entry: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut cursor = entry.parent().map(|path| path.to_path_buf());
    while let Some(directory) = cursor {
        let lib = directory.join("lib");
        if lib.join(PRELUDE_FILES[0]).exists() {
            for relative in PRELUDE_FILES {
                let candidate = lib.join(relative);
                if candidate.exists() {
                    if let Ok(normalized) = normalize(&candidate) {
                        found.push(normalized);
                    }
                }
            }
            break;
        }
        cursor = directory.parent().map(|path| path.to_path_buf());
    }
    found
}

struct Loader {
    modules: Vec<LoadedModule>,
    by_path: HashMap<PathBuf, ModuleId>,
    visiting: HashSet<PathBuf>,
    diagnostics: Vec<Diagnostic>,
    next_file: u32,
}

impl Loader {
    fn new() -> Self {
        Self {
            modules: Vec::new(),
            by_path: HashMap::new(),
            visiting: HashSet::new(),
            diagnostics: Vec::new(),
            next_file: 0,
        }
    }

    fn load(mut self, entry: &Path) -> Result<ModuleGraph, String> {
        let path = normalize(entry)?;
        let entry = self.load_module(&path)?;
        // Prelude modules are loaded after the entry so the entry keeps its
        // own un-mangled top-level names.
        for prelude in prelude_paths(&path) {
            if let Ok(id) = self.load_module(&prelude) {
                if let Some(module) = self.modules.iter_mut().find(|item| item.id == id) {
                    module.prelude = true;
                }
            }
        }
        Ok(ModuleGraph {
            entry: Some(entry),
            modules: self.modules,
            diagnostics: self.diagnostics,
        })
    }

    fn load_module(&mut self, path: &Path) -> Result<ModuleId, String> {
        let path = normalize(path)?;
        if let Some(id) = self.by_path.get(&path) {
            return Ok(id.clone());
        }
        if !self.visiting.insert(path.clone()) {
            return Err(format!(
                "cyclic module import involving `{}`",
                path.display()
            ));
        }
        let text = fs::read_to_string(&path)
            .map_err(|error| format!("cannot read module `{}`: {error}", path.display()))?;
        let file_id = FileId(self.next_file);
        self.next_file += 1;
        let source = SourceFile::new(file_id, path.to_string_lossy().into_owned(), text);
        let lexed = lex(source.id(), source.text());
        self.diagnostics.extend(lexed.diagnostics);
        let parsed = parse(source.text(), &lexed.tokens);
        self.diagnostics.extend(parsed.diagnostics);
        let Some(unit) = parsed.unit else {
            return Err(format!("module `{}` could not be parsed", path.display()));
        };
        let id = ModuleId(module_name(&path));

        // Reserve the path before loading dependencies so shared imports resolve once.
        self.by_path.insert(path.clone(), id.clone());
        let parent = path.parent().unwrap_or(Path::new("."));
        for import in &unit.imports {
            let dependency =
                resolve_import(parent, import.path.iter().map(|part| part.text.as_str()))?;
            self.load_module(&dependency)?;
            if import.alias.is_some() && !matches!(import.selection, ImportSelection::All) {
                self.diagnostics.push(Diagnostic::error(
                    "M0001",
                    import.span,
                    "an aliased module import cannot also use `export` or `except` selection in the first module implementation",
                ));
            }
        }
        self.visiting.remove(&path);
        self.modules.push(LoadedModule {
            id: id.clone(),
            path,
            source,
            unit,
            prelude: false,
        });
        Ok(id)
    }
}

fn resolve_import<'a>(
    base: &Path,
    parts: impl Iterator<Item = &'a str>,
) -> Result<PathBuf, String> {
    let parts: Vec<_> = parts.collect();
    if parts.is_empty() {
        return Err("empty import path".into());
    }
    let mut path = base.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        path.push(part);
    }
    path.push(format!("{}.candle", parts.last().unwrap()));
    Ok(path)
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
    fn module_ids_use_file_stems() {
        assert_eq!(module_name(Path::new("src/math.candle")), "math");
    }

    #[test]
    fn resolves_dotted_imports_relative_to_importer() {
        let path = resolve_import(Path::new("project/src"), ["utils", "math"].into_iter()).unwrap();
        assert_eq!(path, PathBuf::from("project/src/utils/math.candle"));
    }
}
