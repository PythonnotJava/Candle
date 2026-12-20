use std::collections::HashMap;

use candle_ast::*;
mod parallel;

use parallel::{extract_parallel_tasks, parallel_plan_key, ParallelPlans};

use super::Parameter;
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LowerError {
    pub message: String,
}

#[derive(Debug, Clone)]
struct Signature {
    return_type: CirType,
    parameters: Vec<CirType>,
}

#[derive(Debug, Clone)]
struct ExtensionLayout<'a> {
    target: CirType,
    declaration: &'a ExtensionDeclaration,
    getters: HashMap<String, (String, CirType)>,
    methods: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct ClassLayout {
    id: u32,
    name: String,
    parent: Option<String>,
    interfaces: Vec<String>,
    element_type: Option<CirType>,
    key_type: Option<CirType>,
    value_type: Option<CirType>,
    fields: HashMap<String, (usize, CirType)>,
    static_fields: HashMap<String, (String, CirType, bool)>,
    own_fields: HashMap<String, (usize, CirType)>,
    own_field_count: usize,
    field_count: usize,
    reference_mask: u64,
    constructor: Vec<CirType>,
    constructor_names: Vec<String>,
    constructor_fields: Vec<Option<usize>>,
    super_arguments: Option<Vec<Expression>>,
    methods: HashMap<String, String>,
}

fn constructor_body_method(class: &ClassDeclaration) -> Option<MethodDeclaration> {
    let constructor = class.constructors.first()?;
    if constructor.body.statements.is_empty() {
        return None;
    }
    let parameters = constructor
        .parameters
        .iter()
        .map(|parameter| match parameter {
            ConstructorParameter::Value(parameter) => parameter.clone(),
            ConstructorParameter::Field { name, span } => {
                let field = class
                    .fields
                    .iter()
                    .find(|field| field.name.text == name.text)
                    .expect("constructor field exists");
                candle_ast::Parameter {
                    ty: field.ty.clone(),
                    name: name.clone(),
                    required: false,
                    named: false,
                    default_value: None,
                    span: *span,
                }
            }
        })
        .collect();
    Some(MethodDeclaration {
        annotations: vec![],
        visibility: constructor.visibility,
        is_static: false,
        function: FunctionDeclaration {
            is_closure: false,
            closure_capture_types: vec![],
            mode: FunctionMode::Sync,
            return_type: TypeRef {
                name: Name {
                    text: "void".into(),
                    span: constructor.span,
                },
                arguments: vec![],
                nullable: false,
                span: constructor.span,
            },
            name: Name {
                text: "__constructor_body".into(),
                span: constructor.span,
            },
            type_parameters: vec![],
            parameters,
            body: constructor.body.clone(),
            span: constructor.span,
        },
    })
}

pub fn lower(unit: &CompilationUnit) -> Result<Module, LowerError> {
    let mut owned_unit = unit.clone();
    let parallel_plans = extract_parallel_tasks(&mut owned_unit)?;
    let unit = &owned_unit;
    let mut class_ids = HashMap::from([
        ("Type".to_owned(), 2u32),
        ("Object".to_owned(), 3u32),
        ("Exception".to_owned(), 20u32),
        ("Error".to_owned(), 21u32),
        ("RangeError".to_owned(), 22u32),
        ("TypeAssertionError".to_owned(), 23u32),
        ("NullAssertionError".to_owned(), 24u32),
        ("UnimplementedError".to_owned(), 25u32),
        ("KeyError".to_owned(), 26u32),
        ("IntegerDivisionByZeroError".to_owned(), 27u32),
        ("StateError".to_owned(), 28u32),
        ("File".to_owned(), 30u32),
        ("IOException".to_owned(), 29u32),
        ("FileNotFoundError".to_owned(), 31u32),
        ("FileExistsError".to_owned(), 34u32),
        ("PermissionError".to_owned(), 32u32),
        ("InvalidEncodingError".to_owned(), 33u32),
        ("HttpResponse".to_owned(), 38u32),
        ("HttpException".to_owned(), 39u32),
        ("HttpFormatException".to_owned(), 40u32),
        ("Duration".to_owned(), 41u32),
        ("AtomicInt".to_owned(), 42u32),
    ]);
    let mut next_class_id = 100u32;
    for declaration in &unit.declarations {
        if let Declaration::Class(class) = declaration {
            if !class_ids.contains_key(&class.name.text) {
                let id = next_class_id;
                next_class_id += 1;
                class_ids.insert(class.name.text.clone(), id);
            }
        }
    }
    let mut classes = HashMap::new();
    for declaration in &unit.declarations {
        let Declaration::Class(class) = declaration else {
            continue;
        };
        let id = class_ids[&class.name.text];
        let mut fields = HashMap::new();
        let mut static_fields = HashMap::new();
        let mut reference_mask = 0u64;
        for field in &class.fields {
            let ty = lower_type_with_classes(&field.ty, &class_ids)?;
            if field.is_static {
                static_fields.insert(
                    field.name.text.clone(),
                    (
                        format!("{}__static__{}", class.name.text, field.name.text),
                        ty,
                        field.is_getter,
                    ),
                );
                continue;
            }
            let index = fields.len();
            if is_reference_type(ty) && index < 64 {
                reference_mask |= 1u64 << index;
            }
            fields.insert(field.name.text.clone(), (index, ty));
        }
        let constructor = class
            .constructors
            .first()
            .map(|constructor| {
                constructor
                    .parameters
                    .iter()
                    .map(|parameter| match parameter {
                        ConstructorParameter::Value(parameter) => {
                            lower_type_with_classes(&parameter.ty, &class_ids)
                        }
                        ConstructorParameter::Field { name, .. } => {
                            fields.get(&name.text).map(|(_, ty)| *ty).ok_or_else(|| {
                                error(format!("unknown constructor field `{}`", name.text))
                            })
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        let constructor_names = class
            .constructors
            .first()
            .map(|constructor| {
                constructor
                    .parameters
                    .iter()
                    .map(|parameter| match parameter {
                        ConstructorParameter::Value(parameter) => parameter.name.text.clone(),
                        ConstructorParameter::Field { name, .. } => name.text.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let constructor_fields = class
            .constructors
            .first()
            .map(|constructor| {
                constructor
                    .parameters
                    .iter()
                    .map(|parameter| match parameter {
                        ConstructorParameter::Field { name, .. } => {
                            fields.get(&name.text).map(|(index, _)| *index)
                        }
                        ConstructorParameter::Value(_) => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let super_arguments = class
            .constructors
            .first()
            .and_then(|constructor| constructor.super_arguments.clone());
        let methods = class
            .methods
            .iter()
            .map(|method| {
                (
                    method.function.name.text.clone(),
                    format!("{}__{}", class.name.text, method.function.name.text),
                )
            })
            .collect();
        classes.insert(
            class.name.text.clone(),
            ClassLayout {
                id,
                name: class.name.text.clone(),
                parent: class.superclass.as_ref().map(|ty| ty.name.text.clone()),
                interfaces: class
                    .interfaces
                    .iter()
                    .map(|ty| ty.name.text.clone())
                    .collect(),
                element_type: prelude_element_type(&class.name.text, &class_ids),
                key_type: prelude_map_types(&class.name.text, &class_ids).map(|value| value.0),
                value_type: prelude_map_types(&class.name.text, &class_ids).map(|value| value.1),
                static_fields,
                own_fields: fields.clone(),
                own_field_count: fields.len(),
                fields,
                field_count: class.fields.iter().filter(|field| !field.is_static).count(),
                reference_mask,
                constructor,
                constructor_names,
                constructor_fields,
                super_arguments,
                methods,
            },
        );
    }

    if !classes.contains_key("Duration") {
        classes.insert(
            "Duration".into(),
            ClassLayout {
                id: 41,
                name: "Duration".into(),
                parent: None,
                interfaces: vec![],
                element_type: None,
                key_type: None,
                value_type: None,
                fields: HashMap::from([("inMicroseconds".into(), (0, CirType::Int))]),
                static_fields: HashMap::new(),
                own_fields: HashMap::from([("inMicroseconds".into(), (0, CirType::Int))]),
                own_field_count: 1,
                field_count: 1,
                reference_mask: 0,
                constructor: vec![CirType::Int; 6],
                constructor_names: vec![
                    "days".into(),
                    "hours".into(),
                    "minutes".into(),
                    "seconds".into(),
                    "milliseconds".into(),
                    "microseconds".into(),
                ],
                constructor_fields: vec![None; 6],
                super_arguments: None,
                methods: HashMap::new(),
            },
        );
    }
    if !classes.contains_key("HttpResponse") {
        classes.insert(
            "HttpResponse".into(),
            ClassLayout {
                id: 38,
                name: "HttpResponse".into(),
                parent: None,
                interfaces: vec![],
                element_type: None,
                key_type: None,
                value_type: None,
                fields: HashMap::new(),
                static_fields: HashMap::new(),
                own_fields: HashMap::new(),
                own_field_count: 0,
                field_count: 0,
                reference_mask: 0,
                constructor: vec![],
                constructor_names: vec![],
                constructor_fields: vec![],
                super_arguments: None,
                methods: HashMap::new(),
            },
        );
    }
    if !classes.contains_key("File") {
        classes.insert(
            "File".into(),
            ClassLayout {
                id: 30,
                name: "File".into(),
                parent: None,
                interfaces: vec![],
                element_type: None,
                key_type: None,
                value_type: None,
                fields: HashMap::from([
                    ("path".into(), (0, CirType::String)),
                    ("handle".into(), (1, CirType::Ptr)),
                ]),
                static_fields: HashMap::new(),
                own_fields: HashMap::from([
                    ("path".into(), (0, CirType::String)),
                    ("handle".into(), (1, CirType::Ptr)),
                ]),
                own_field_count: 2,
                field_count: 2,
                reference_mask: 3,
                constructor: vec![CirType::String, CirType::Int, CirType::Int, CirType::Int],
                constructor_names: vec![
                    "path".into(),
                    "mode".into(),
                    "contentType".into(),
                    "encoding".into(),
                ],
                constructor_fields: vec![Some(0), None, None, None],
                super_arguments: None,
                methods: HashMap::new(),
            },
        );
    }
    if !classes.contains_key("AtomicInt") {
        classes.insert(
            "AtomicInt".into(),
            ClassLayout {
                id: 42,
                name: "AtomicInt".into(),
                parent: None,
                interfaces: vec![],
                element_type: None,
                key_type: None,
                value_type: None,
                fields: HashMap::new(),
                static_fields: HashMap::new(),
                own_fields: HashMap::new(),
                own_field_count: 0,
                field_count: 0,
                reference_mask: 0,
                constructor: vec![CirType::Int],
                constructor_names: vec!["initialValue".into()],
                constructor_fields: vec![None],
                super_arguments: None,
                methods: HashMap::new(),
            },
        );
    }
    // Resolve final inherited field layouts from root to leaf.
    for _ in 0..classes.len() {
        let snapshot = classes.clone();
        for class in classes.values_mut() {
            let Some(parent_name) = class.parent.clone() else {
                continue;
            };
            let Some(parent) = snapshot.get(&parent_name) else {
                continue;
            };
            let own = class
                .own_fields
                .iter()
                .map(|(name, (index, ty))| (name.clone(), (*index, *ty)))
                .collect::<Vec<_>>();
            let own_count = class.own_field_count;
            class.fields = parent.fields.clone();
            class.reference_mask = parent.reference_mask;
            for (name, (index, ty)) in own {
                let final_index = parent.field_count + index;
                if is_reference_type(ty) && final_index < 64 {
                    class.reference_mask |= 1u64 << final_index;
                }
                class.fields.insert(name, (final_index, ty));
            }
            class.constructor_fields = class
                .constructor_names
                .iter()
                .map(|name| {
                    class
                        .own_fields
                        .get(name)
                        .map(|(index, _)| parent.field_count + *index)
                })
                .collect();
            class.field_count = parent.field_count + own_count;
            let mut methods = parent.methods.clone();
            methods.extend(class.methods.clone());
            class.methods = methods;
        }
    }

    let mut extensions = Vec::new();
    for (index, declaration) in unit
        .declarations
        .iter()
        .filter_map(|declaration| match declaration {
            Declaration::Extension(extension) => Some(extension),
            _ => None,
        })
        .enumerate()
    {
        let target = lower_type_with_classes(&declaration.target, &class_ids)?;
        let getters = declaration
            .fields
            .iter()
            .filter(|field| field.is_getter)
            .map(|field| {
                Ok((
                    field.name.text.clone(),
                    (
                        format!("__reflect_{index}__get__{}", field.name.text),
                        lower_type_with_classes(&field.ty, &class_ids)?,
                    ),
                ))
            })
            .collect::<Result<HashMap<_, _>, LowerError>>()?;
        let methods = declaration
            .methods
            .iter()
            .map(|method| {
                (
                    method.function.name.text.clone(),
                    format!("__reflect_{index}__{}", method.function.name.text),
                )
            })
            .collect();
        extensions.push(ExtensionLayout {
            target,
            declaration,
            getters,
            methods,
        });
    }

    let mut signatures = HashMap::new();
    for name in ["unimplemented"] {
        signatures.insert(
            name.into(),
            Signature {
                return_type: CirType::Void,
                parameters: vec![],
            },
        );
    }
    signatures.insert(
        "chr".into(),
        Signature {
            return_type: CirType::Char,
            parameters: vec![CirType::Int],
        },
    );
    // --- OS builtins (same set as the semantic table) ---
    for (name, return_type, parameters) in [
        ("now", CirType::Int, vec![]),
        ("sleep", CirType::Void, vec![CirType::Int]),
        ("getenv", CirType::String, vec![CirType::String]),
        ("mkdir", CirType::Bool, vec![CirType::String]),
        ("removePath", CirType::Bool, vec![CirType::String]),
        ("exit", CirType::Void, vec![CirType::Int]),
    ] {
        signatures.insert(
            name.into(),
            Signature {
                return_type,
                parameters,
            },
        );
    }
    // `listDir` / `argv` return a specialized `List<String>`.
    for (name, parameters) in [
        ("mathSqrt", vec![CirType::Double]),
        ("mathExp", vec![CirType::Double]),
        ("mathLog", vec![CirType::Double]),
        ("mathSin", vec![CirType::Double]),
        ("mathCos", vec![CirType::Double]),
        ("mathFloor", vec![CirType::Double]),
        ("mathCeil", vec![CirType::Double]),
        ("mathAbs", vec![CirType::Double]),
        ("mathPow", vec![CirType::Double, CirType::Double]),
    ] {
        signatures.insert(
            name.into(),
            Signature {
                return_type: CirType::Double,
                parameters,
            },
        );
    }
    for name in ["listDir", "argv"] {
        signatures.insert(
            name.into(),
            Signature {
                return_type: CirType::Ptr,
                parameters: if name == "listDir" {
                    vec![CirType::String]
                } else {
                    vec![]
                },
            },
        );
    }
    signatures.insert(
        "candle_rt_char_to_string".into(),
        Signature {
            return_type: CirType::String,
            parameters: vec![CirType::Char],
        },
    );
    signatures.insert(
        "ord".into(),
        Signature {
            return_type: CirType::Int,
            parameters: vec![CirType::Char],
        },
    );
    signatures.insert(
        "jsonGetInt".into(),
        Signature {
            return_type: CirType::Int,
            parameters: vec![CirType::String, CirType::String],
        },
    );
    signatures.insert(
        "jsonGetString".into(),
        Signature {
            return_type: CirType::String,
            parameters: vec![CirType::String, CirType::String],
        },
    );
    // Bootstrap compiler builtins (cross-module references)
    signatures.insert(
        "bootstrap_lexer".into(),
        Signature {
            return_type: CirType::Ptr,
            parameters: vec![CirType::String],
        },
    );
    signatures.insert(
        "bootstrap_parser".into(),
        Signature {
            return_type: CirType::Ptr,
            parameters: vec![CirType::String, CirType::Ptr],
        },
    );
    signatures.insert(
        "bootstrap_cir".into(),
        Signature {
            return_type: CirType::Ptr,
            parameters: vec![CirType::Ptr],
        },
    );
    signatures.insert(
        "typeOf".into(),
        Signature {
            return_type: CirType::Object(2),
            parameters: vec![CirType::Ptr],
        },
    );
    if let Some(future_response) = classes.get("Future__HttpResponse") {
        signatures.insert(
            "httpPost".into(),
            Signature {
                return_type: CirType::Object(future_response.id),
                parameters: vec![CirType::String, CirType::String, CirType::String],
            },
        );
    }
    if let Some(future_response) = classes.get("Future__HttpResponse") {
        signatures.insert(
            "httpGetResponse".into(),
            Signature {
                return_type: CirType::Object(future_response.id),
                parameters: vec![CirType::String],
            },
        );
    }
    if let Some(future_string) = classes.get("Future__String") {
        signatures.insert(
            "httpGet".into(),
            Signature {
                return_type: CirType::Object(future_string.id),
                parameters: vec![CirType::String],
            },
        );
    }
    signatures.insert(
        "isSubClass".into(),
        Signature {
            return_type: CirType::Bool,
            parameters: vec![CirType::Object(2), CirType::Object(2)],
        },
    );
    signatures.insert(
        "identical".into(),
        Signature {
            return_type: CirType::Bool,
            parameters: vec![CirType::Ptr, CirType::Ptr],
        },
    );
    for declaration in &unit.declarations {
        match declaration {
            Declaration::Function(function) => {
                signatures.insert(
                    function.name.text.clone(),
                    Signature {
                        return_type: lower_type_with_classes(&function.return_type, &class_ids)?,
                        parameters: (if !function.is_closure {
                            Vec::new()
                        } else {
                            vec![CirType::Ptr]
                        })
                        .into_iter()
                        .map(Ok)
                        .chain(
                            function.parameters.iter().map(|parameter| {
                                lower_type_with_classes(&parameter.ty, &class_ids)
                            }),
                        )
                        .collect::<Result<_, _>>()?,
                    },
                );
            }
            Declaration::TypeAlias(_) | Declaration::Extension(_) => {}
            Declaration::Class(class) => {
                let layout = &classes[&class.name.text];
                if let Some(method) = constructor_body_method(class) {
                    let mut parameters = vec![CirType::Object(layout.id)];
                    parameters.extend(
                        method
                            .function
                            .parameters
                            .iter()
                            .map(|parameter| lower_type_with_classes(&parameter.ty, &class_ids))
                            .collect::<Result<Vec<_>, _>>()?,
                    );
                    signatures.insert(
                        format!("{}____constructor_body", class.name.text),
                        Signature {
                            return_type: CirType::Void,
                            parameters,
                        },
                    );
                }
                for method in &class.methods {
                    let hidden = layout.methods[&method.function.name.text].clone();
                    let mut parameters = if method.is_static {
                        Vec::new()
                    } else {
                        vec![CirType::Object(layout.id)]
                    };
                    parameters.extend(
                        method
                            .function
                            .parameters
                            .iter()
                            .map(|parameter| lower_type_with_classes(&parameter.ty, &class_ids))
                            .collect::<Result<Vec<_>, _>>()?,
                    );
                    signatures.insert(
                        hidden,
                        Signature {
                            return_type: lower_type_with_classes(
                                &method.function.return_type,
                                &class_ids,
                            )?,
                            parameters,
                        },
                    );
                }
            }
        }
    }

    for extension in &extensions {
        for method in &extension.declaration.methods {
            let hidden = extension.methods[&method.function.name.text].clone();
            let mut parameters = vec![extension.target];
            parameters.extend(
                method
                    .function
                    .parameters
                    .iter()
                    .map(|parameter| lower_type_with_classes(&parameter.ty, &class_ids))
                    .collect::<Result<Vec<_>, _>>()?,
            );
            signatures.insert(
                hidden,
                Signature {
                    return_type: lower_type_with_classes(&method.function.return_type, &class_ids)?,
                    parameters,
                },
            );
        }
        for (name, (_, ty)) in &extension.getters {
            signatures.insert(
                extension.getters[name].0.clone(),
                Signature {
                    return_type: *ty,
                    parameters: vec![extension.target],
                },
            );
        }
    }

    let mut functions = Vec::new();
    let mut statics = Vec::new();
    let mut static_initializers = Vec::new();
    for declaration in &unit.declarations {
        match declaration {
            Declaration::Function(function) => {
                let builder = FunctionBuilder::new(
                    function,
                    &signatures,
                    &classes,
                    &class_ids,
                    &extensions,
                    &parallel_plans,
                    None,
                );
                if function.mode == FunctionMode::SyncGenerator {
                    functions.extend(builder.lower_sync_generator()?);
                } else if function.mode == FunctionMode::Async {
                    functions.extend(builder.lower_async()?);
                } else if function.mode == FunctionMode::AsyncGenerator {
                    functions.extend(builder.lower_async_generator()?);
                } else {
                    functions.push(builder.lower()?);
                }
            }
            Declaration::TypeAlias(_) => {}
            Declaration::Extension(extension) => {
                let layout = extensions
                    .iter()
                    .find(|layout| std::ptr::eq(layout.declaration, extension))
                    .ok_or_else(|| error("reflect layout missing"))?;
                for method in &extension.methods {
                    let builder = FunctionBuilder::new_extension_method(
                        method,
                        layout.methods[&method.function.name.text].clone(),
                        layout.target,
                        &signatures,
                        &classes,
                        &class_ids,
                        &extensions,
                        &parallel_plans,
                    );
                    if method.function.mode == FunctionMode::SyncGenerator {
                        functions.extend(builder.lower_sync_generator()?);
                    } else if method.function.mode == FunctionMode::Async {
                        functions.extend(builder.lower_async()?);
                    } else if method.function.mode == FunctionMode::AsyncGenerator {
                        functions.extend(builder.lower_async_generator()?);
                    } else if method.function.mode == FunctionMode::AsyncGenerator {
                        functions.extend(builder.lower_async_generator()?);
                    } else {
                        functions.push(builder.lower()?);
                    }
                }
                for field in extension.fields.iter().filter(|field| field.is_getter) {
                    let expression = field
                        .initializer
                        .as_ref()
                        .ok_or_else(|| error("reflect getter requires expression"))?;
                    let (name, ty) = layout.getters[&field.name.text].clone();
                    functions.push(
                        FunctionBuilder::new_extension_expression(
                            name,
                            ty,
                            expression,
                            layout.target,
                            &signatures,
                            &classes,
                            &class_ids,
                            &extensions,
                            &parallel_plans,
                        )
                        .lower_static_expression()?,
                    );
                }
            }
            Declaration::Class(class) => {
                let layout = &classes[&class.name.text];
                if let Some(method) = constructor_body_method(class) {
                    functions.push(
                        FunctionBuilder::new_method(
                            &method,
                            &class.name.text,
                            layout.id,
                            &signatures,
                            &classes,
                            &class_ids,
                            &extensions,
                            &parallel_plans,
                        )
                        .lower()?,
                    );
                }
                for method in &class.methods {
                    let builder = FunctionBuilder::new_method(
                        method,
                        &class.name.text,
                        layout.id,
                        &signatures,
                        &classes,
                        &class_ids,
                        &extensions,
                        &parallel_plans,
                    );
                    if method.function.mode == FunctionMode::SyncGenerator {
                        functions.extend(builder.lower_sync_generator()?);
                    } else if method.function.mode == FunctionMode::Async {
                        functions.extend(builder.lower_async()?);
                    } else {
                        functions.push(builder.lower()?);
                    }
                }
                for field in class.fields.iter().filter(|field| field.is_static) {
                    let (static_name, ty, is_getter) =
                        layout.static_fields[&field.name.text].clone();
                    if is_getter {
                        let initializer = field
                            .initializer
                            .as_ref()
                            .ok_or_else(|| error("static getter requires expression"))?;
                        functions.push(
                            FunctionBuilder::new_static_expression(
                                format!("{}__get__{}", class.name.text, field.name.text),
                                ty,
                                initializer,
                                &signatures,
                                &classes,
                                &class_ids,
                                &extensions,
                                &parallel_plans,
                                &class.name.text,
                            )
                            .lower_static_expression()?,
                        );
                    } else {
                        statics.push(StaticField {
                            name: static_name.clone(),
                            ty,
                        });
                        if let Some(initializer) = &field.initializer {
                            let function =
                                format!("{}__init__{}", class.name.text, field.name.text);
                            functions.push(
                                FunctionBuilder::new_static_expression(
                                    function.clone(),
                                    ty,
                                    initializer,
                                    &signatures,
                                    &classes,
                                    &class_ids,
                                    &extensions,
                                    &parallel_plans,
                                    &class.name.text,
                                )
                                .lower_static_initializer(static_name.clone())?,
                            );
                            static_initializers.push(StaticInitializer {
                                name: static_name,
                                function,
                            });
                        }
                    }
                }
            }
        }
    }
    let mut types = vec![
        TypeMetadata {
            id: 1,
            name: "String".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 2,
            name: "Type".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 3,
            name: "Object".into(),
            parent_id: 0,
        },
        TypeMetadata {
            id: 4,
            name: "int".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 5,
            name: "double".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 6,
            name: "bool".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 7,
            name: "char".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 20,
            name: "Exception".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 21,
            name: "Error".into(),
            parent_id: 20,
        },
        TypeMetadata {
            id: 22,
            name: "RangeError".into(),
            parent_id: 21,
        },
        TypeMetadata {
            id: 23,
            name: "TypeAssertionError".into(),
            parent_id: 21,
        },
        TypeMetadata {
            id: 24,
            name: "NullAssertionError".into(),
            parent_id: 21,
        },
        TypeMetadata {
            id: 25,
            name: "UnimplementedError".into(),
            parent_id: 21,
        },
        TypeMetadata {
            id: 26,
            name: "KeyError".into(),
            parent_id: 21,
        },
        TypeMetadata {
            id: 27,
            name: "IntegerDivisionByZeroError".into(),
            parent_id: 21,
        },
        TypeMetadata {
            id: 28,
            name: "StateError".into(),
            parent_id: 21,
        },
        TypeMetadata {
            id: 29,
            name: "IOException".into(),
            parent_id: 21,
        },
        TypeMetadata {
            id: 31,
            name: "FileNotFoundError".into(),
            parent_id: 29,
        },
        TypeMetadata {
            id: 34,
            name: "FileExistsError".into(),
            parent_id: 29,
        },
        TypeMetadata {
            id: 32,
            name: "PermissionError".into(),
            parent_id: 29,
        },
        TypeMetadata {
            id: 33,
            name: "InvalidEncodingError".into(),
            parent_id: 29,
        },
        TypeMetadata {
            id: 35,
            name: "FileMode".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 36,
            name: "FileContentType".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 37,
            name: "Encoding".into(),
            parent_id: 3,
        },
        TypeMetadata {
            id: 30,
            name: "File".into(),
            parent_id: 3,
        },
    ];
    for declaration in &unit.declarations {
        if let Declaration::Class(class) = declaration {
            if types.iter().any(|ty| ty.id == class_ids[&class.name.text]) {
                continue;
            }
            types.push(TypeMetadata {
                id: class_ids[&class.name.text],
                name: class.name.text.clone(),
                parent_id: class
                    .superclass
                    .as_ref()
                    .and_then(|value| class_ids.get(&value.name.text))
                    .copied()
                    .unwrap_or(3),
            });
        }
    }
    Ok(Module {
        functions,
        types,
        statics,
        static_initializers,
    })
}

#[derive(Debug, Clone)]
struct OpenBlock {
    id: BlockId,
    instructions: Vec<Instruction>,
    terminator: Option<Terminator>,
}

struct FunctionBuilder<'a> {
    source: &'a FunctionDeclaration,
    signatures: &'a HashMap<String, Signature>,
    classes: &'a HashMap<String, ClassLayout>,
    class_ids: &'a HashMap<String, u32>,
    extensions: &'a [ExtensionLayout<'a>],
    implicit_this: Option<(String, CirType)>,
    current_class: Option<String>,
    closure_env: Option<LocalId>,
    function_value_types: HashMap<String, TypeRef>,
    /// Concrete signature for inferred closure variables (for example an
    /// unannotated `final f = lambda ...`).
    function_value_signatures: HashMap<String, Signature>,
    locals: Vec<Local>,
    names: Vec<HashMap<String, LocalId>>,
    constants: Vec<HashMap<String, Expression>>,
    value_types: Vec<CirType>,
    blocks: Vec<OpenBlock>,
    current: BlockId,
    loop_exits: Vec<BlockId>,
    loop_continues: Vec<(BlockId, usize)>,
    /// Generator iterator owned by each active loop, if any. Used to emit
    /// deterministic close calls on break/return/throw paths.
    loop_generator_closers: Vec<Option<LocalId>>,
    exception_targets: Vec<(BlockId, LocalId, usize)>,
    active_finalizers: Vec<Block>,
    static_expression: Option<(String, CirType, &'a Expression)>,
    generator_resume: bool,
    async_resume: bool,
    async_owner: Option<LocalId>,
    /// Finalizer stacks keyed by the state published at each yield.
    generator_close_states: Vec<(BlockId, Vec<Block>)>,
    parallel_plans: &'a ParallelPlans,
    next_parallel_run_id: u32,
}

