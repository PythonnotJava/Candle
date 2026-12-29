impl Checker {
    fn new() -> Self {
        let mut functions = HashMap::new();
        functions.insert(
            "print".into(),
            FunctionInfo {
                return_type: Type::Void,
                parameters: vec![Type::Error], // MVP builtin accepts one printable value.
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        functions.insert(
            "httpGet".into(),
            FunctionInfo {
                return_type: Type::Class("Future__String".into(), vec![]),
                parameters: vec![Type::String],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        functions.insert(
            "httpGetResponse".into(),
            FunctionInfo {
                return_type: Type::Class("Future__HttpResponse".into(), vec![]),
                parameters: vec![Type::String],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        functions.insert(
            "httpPost".into(),
            FunctionInfo {
                return_type: Type::Class("Future__HttpResponse".into(), vec![]),
                parameters: vec![Type::String, Type::String, Type::String],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        let mut classes = HashMap::new();
        for (name, parameters) in [
            ("Object", vec![]),
            ("Type", vec![]),
            ("Iterable", vec!["T"]),
            ("Iterator", vec!["T"]),
            ("Future", vec!["T"]),
            ("AsyncIterable", vec!["T"]),
            ("AsyncIterator", vec!["T"]),
            ("Stream", vec!["T"]),
            ("Collection", vec!["T"]),
            ("List", vec!["T"]),
            ("Set", vec!["T"]),
            ("Map", vec!["K", "V"]),
        ] {
            classes.insert(
                name.into(),
                ClassInfo {
                    is_final: false,
                    superclass: None,
                    interfaces: Vec::new(),
                    type_parameters: parameters.into_iter().map(str::to_owned).collect(),
                    fields: HashMap::new(),
                    methods: HashMap::new(),
                    constructors: Vec::new(),
                    constructor_visibilities: Vec::new(),
                    span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                },
            );
        }
        let builtin_span = Span::new(candle_source::FileId(u32::MAX), 0, 0);
        if let Some(iterable) = classes.get_mut("Iterable") {
            iterable.methods.insert(
                "iterator".into(),
                FunctionInfo {
                    return_type: Type::Class(
                        "Iterator".into(),
                        vec![Type::TypeParameter("T".into())],
                    ),
                    parameters: vec![],
                    span: builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
        }
        if let Some(iterator) = classes.get_mut("Iterator") {
            iterator.fields.insert(
                "current".into(),
                FieldInfo {
                    ty: Type::TypeParameter("T".into()),
                    mutable: false,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_getter: false,
                    span: builtin_span,
                },
            );
            for (name, return_type) in [("moveNext", Type::Bool), ("close", Type::Void)] {
                iterator.methods.insert(
                    name.into(),
                    FunctionInfo {
                        return_type,
                        parameters: vec![],
                        span: builtin_span,
                        builtin: true,
                        is_static: false,
                        visibility: Visibility::Public,
                        owner: None,
                        is_operator: false,
                    },
                );
            }
        }
        classes.insert(
            "Duration".into(),
            ClassInfo {
                is_final: true,
                superclass: Some("Object".into()),
                interfaces: vec![],
                type_parameters: vec![],
                fields: HashMap::from([(
                    "inMicroseconds".into(),
                    FieldInfo {
                        ty: Type::Int,
                        mutable: false,
                        is_static: false,
                        is_getter: false,
                        visibility: Visibility::Public,
                        owner: Some("Duration".into()),
                        span: builtin_span,
                    },
                )]),
                methods: HashMap::new(),
                constructors: vec![vec![
                    Type::Int,
                    Type::Int,
                    Type::Int,
                    Type::Int,
                    Type::Int,
                    Type::Int,
                ]],
                constructor_visibilities: vec![Visibility::Public],
                span: builtin_span,
            },
        );
        classes.insert(
            "AtomicInt".into(),
            ClassInfo {
                is_final: true,
                superclass: Some("Object".into()),
                interfaces: vec![],
                type_parameters: vec![],
                fields: HashMap::new(),
                methods: HashMap::new(),
                constructors: vec![vec![Type::Int]],
                constructor_visibilities: vec![Visibility::Public],
                span: builtin_span,
            },
        );
        if let Some(atomic) = classes.get_mut("AtomicInt") {
            for (name, return_type, parameters) in [
                ("load", Type::Int, vec![]),
                ("store", Type::Void, vec![Type::Int]),
                ("fetchAdd", Type::Int, vec![Type::Int]),
                ("add", Type::Void, vec![Type::Int]),
                ("subtract", Type::Void, vec![Type::Int]),
                ("compareAndSwap", Type::Bool, vec![Type::Int, Type::Int]),
            ] {
                atomic.methods.insert(
                    name.into(),
                    FunctionInfo {
                        return_type,
                        parameters,
                        span: builtin_span,
                        builtin: true,
                        is_static: false,
                        visibility: Visibility::Public,
                        owner: None,
                        is_operator: false,
                    },
                );
            }
        }
        if let Some(future) = classes.get_mut("Future") {
            future.methods.insert(
                "delayed".into(),
                FunctionInfo {
                    return_type: Type::Class("Future__int".into(), vec![]),
                    parameters: vec![Type::Class("Duration".into(), vec![])],
                    span: builtin_span,
                    builtin: true,
                    is_static: true,
                    visibility: Visibility::Public,
                    owner: Some("Future".into()),
                    is_operator: false,
                },
            );
        }
        for (name, parent) in [
            ("Exception", "Object"),
            ("Error", "Exception"),
            ("RangeError", "Error"),
            ("TypeAssertionError", "Error"),
            ("NullAssertionError", "Error"),
            ("UnimplementedError", "Error"),
            ("KeyError", "Error"),
            ("IntegerDivisionByZeroError", "Error"),
            ("StateError", "Error"),
            ("IOException", "Error"),
            ("FileNotFoundError", "IOException"),
            ("FileExistsError", "IOException"),
            ("PermissionError", "IOException"),
            ("InvalidEncodingError", "IOException"),
        ] {
            classes.insert(
                name.into(),
                ClassInfo {
                    is_final: false,
                    superclass: Some(parent.into()),
                    interfaces: vec![],
                    type_parameters: vec![],
                    fields: HashMap::new(),
                    methods: HashMap::new(),
                    constructors: vec![vec![Type::String]],
                    constructor_visibilities: vec![Visibility::Public],
                    span: builtin_span,
                },
            );
        }
        // Mirror the final message field of the built-in Exception layout.
        if let Some(exception) = classes.get_mut("Exception") {
            exception.fields.insert(
                "message".into(),
                FieldInfo {
                    ty: Type::String,
                    mutable: false,
                    is_static: false,
                    is_getter: false,
                    visibility: Visibility::Public,
                    owner: Some("Exception".into()),
                    span: builtin_span,
                },
            );
        }
        for name in ["FileMode", "FileContentType", "Encoding", "SeekOrigin"] {
            classes.insert(
                name.into(),
                ClassInfo {
                    is_final: true,
                    superclass: Some("Object".into()),
                    interfaces: vec![],
                    type_parameters: vec![],
                    fields: HashMap::new(),
                    methods: HashMap::new(),
                    constructors: vec![],
                    constructor_visibilities: vec![],
                    span: builtin_span,
                },
            );
        }
        for (name, parent) in [
            ("HttpException", "Exception"),
            ("HttpFormatException", "HttpException"),
        ] {
            classes.insert(
                name.into(),
                ClassInfo {
                    is_final: false,
                    superclass: Some(parent.into()),
                    interfaces: vec![],
                    type_parameters: vec![],
                    fields: HashMap::new(),
                    methods: HashMap::new(),
                    constructors: vec![vec![Type::String]],
                    constructor_visibilities: vec![Visibility::Public],
                    span: builtin_span,
                },
            );
        }
        classes.insert(
            "HttpMethod".into(),
            ClassInfo {
                is_final: true,
                superclass: Some("Object".into()),
                interfaces: vec![],
                type_parameters: vec![],
                fields: HashMap::new(),
                methods: HashMap::new(),
                constructors: vec![],
                constructor_visibilities: vec![],
                span: builtin_span,
            },
        );
        for name in ["HttpRequest", "HttpResponse", "HttpClient"] {
            classes.insert(
                name.into(),
                ClassInfo {
                    is_final: true,
                    superclass: Some("Object".into()),
                    interfaces: vec![],
                    type_parameters: vec![],
                    fields: HashMap::new(),
                    methods: HashMap::new(),
                    constructors: vec![],
                    constructor_visibilities: vec![],
                    span: builtin_span,
                },
            );
        }
        if let Some(response) = classes.get_mut("HttpResponse") {
            for (name, ty) in [("statusCode", Type::Int), ("body", Type::String)] {
                response.fields.insert(
                    name.into(),
                    FieldInfo {
                        ty,
                        mutable: false,
                        visibility: Visibility::Public,
                        is_static: false,
                        is_getter: false,
                        owner: Some("HttpResponse".into()),
                        span: builtin_span,
                    },
                );
            }
            response.methods.insert(
                "text".into(),
                FunctionInfo {
                    return_type: Type::String,
                    parameters: vec![],
                    span: builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: Some("HttpResponse".into()),
                    is_operator: false,
                },
            );
            response.methods.insert(
                "header".into(),
                FunctionInfo {
                    return_type: Type::Nullable(Box::new(Type::String)),
                    parameters: vec![Type::String],
                    span: builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: Some("HttpResponse".into()),
                    is_operator: false,
                },
            );
        }
        classes.insert(
            "File".into(),
            ClassInfo {
                is_final: true,
                superclass: Some("Object".into()),
                interfaces: vec![],
                type_parameters: vec![],
                fields: HashMap::new(),
                methods: HashMap::new(),
                constructors: vec![vec![
                    Type::String,
                    Type::Class("FileMode".into(), vec![]),
                    Type::Class("FileContentType".into(), vec![]),
                    Type::Class("Encoding".into(), vec![]),
                ]],
                constructor_visibilities: vec![Visibility::Public],
                span: builtin_span,
            },
        );
        if let Some(file) = classes.get_mut("File") {
            for (name, return_type, parameters) in [
                ("read", Type::String, vec![]),
                ("readLine", Type::Nullable(Box::new(Type::String)), vec![]),
                (
                    "readLines",
                    Type::Class("List__String".into(), vec![]),
                    vec![],
                ),
                ("readText", Type::String, vec![]),
                (
                    "readBytes",
                    Type::Class("List__int".into(), vec![]),
                    vec![Type::Int],
                ),
                ("write", Type::Void, vec![Type::String]),
                (
                    "writeBytes",
                    Type::Void,
                    vec![Type::Class("List__int".into(), vec![])],
                ),
                ("writeLine", Type::Void, vec![Type::String]),
                ("writeText", Type::Void, vec![Type::String]),
                ("appendText", Type::Void, vec![Type::String]),
                ("flush", Type::Void, vec![]),
                ("close", Type::Void, vec![]),
                ("tell", Type::Int, vec![]),
                (
                    "seek",
                    Type::Int,
                    vec![Type::Int, Type::Class("SeekOrigin".into(), vec![])],
                ),
                ("truncate", Type::Void, vec![Type::Int]),
                ("copy", Type::Void, vec![Type::String]),
                ("rename", Type::Void, vec![Type::String]),
                ("delete", Type::Void, vec![]),
            ] {
                file.methods.insert(
                    name.into(),
                    FunctionInfo {
                        return_type,
                        parameters,
                        span: builtin_span,
                        builtin: true,
                        is_static: false,
                        visibility: Visibility::Public,
                        owner: None,
                        is_operator: false,
                    },
                );
            }
            for (name, ty) in [
                ("exists", Type::Bool),
                ("closed", Type::Bool),
                ("readable", Type::Bool),
                ("writable", Type::Bool),
                ("seekable", Type::Bool),
                ("length", Type::Int),
                ("lastModified", Type::Int),
            ] {
                file.fields.insert(
                    name.into(),
                    FieldInfo {
                        ty,
                        mutable: false,
                        is_static: false,
                        is_getter: true,
                        visibility: Visibility::Public,
                        owner: None,
                        span: builtin_span,
                    },
                );
            }
        }
        for name in ["Stdout", "Stderr"] {
            classes.insert(
                name.into(),
                ClassInfo {
                    is_final: true,
                    superclass: Some("Object".into()),
                    interfaces: vec![],
                    type_parameters: vec![],
                    fields: HashMap::new(),
                    methods: HashMap::from([
                        (
                            "write".into(),
                            FunctionInfo {
                                return_type: Type::Void,
                                parameters: vec![Type::String],
                                span: builtin_span,
                                builtin: true,
                                is_static: false,
                                visibility: Visibility::Public,
                                owner: None,
                                is_operator: false,
                            },
                        ),
                        (
                            "writeLine".into(),
                            FunctionInfo {
                                return_type: Type::Void,
                                parameters: vec![Type::String],
                                span: builtin_span,
                                is_static: false,
                                visibility: Visibility::Public,
                                owner: None,
                                is_operator: false,
                                builtin: true,
                            },
                        ),
                    ]),
                    constructors: vec![],
                    constructor_visibilities: vec![],
                    span: builtin_span,
                },
            );
        }
        classes.insert(
            "Stdin".into(),
            ClassInfo {
                is_final: true,
                superclass: Some("Object".into()),
                interfaces: vec![],
                type_parameters: vec![],
                fields: HashMap::new(),
                methods: HashMap::from([(
                    "readLine".into(),
                    FunctionInfo {
                        return_type: Type::Nullable(Box::new(Type::String)),
                        parameters: vec![],
                        span: builtin_span,
                        builtin: true,
                        is_static: false,
                        visibility: Visibility::Public,
                        owner: None,
                        is_operator: false,
                    },
                )]),
                constructors: vec![],
                constructor_visibilities: vec![],
                span: builtin_span,
            },
        );
        if let Some(object) = classes.get_mut("Object") {
            object.fields.insert(
                "runtimeType".into(),
                FieldInfo {
                    ty: Type::Class("Type".into(), vec![]),
                    mutable: false,
                    is_static: false,
                    is_getter: true,
                    visibility: Visibility::Public,
                    owner: None,
                    span: builtin_span,
                },
            );
            object.fields.insert(
                "hashCode".into(),
                FieldInfo {
                    ty: Type::Int,
                    mutable: false,
                    is_static: false,
                    is_getter: true,
                    visibility: Visibility::Public,
                    owner: None,
                    span: builtin_span,
                },
            );
            object.methods.insert(
                "toString".into(),
                FunctionInfo {
                    return_type: Type::String,
                    parameters: vec![],
                    span: builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
        }
        classes.insert(
            "String".into(),
            ClassInfo {
                is_final: true,
                superclass: None,
                interfaces: Vec::new(),
                type_parameters: vec![],
                fields: HashMap::new(),
                methods: HashMap::new(),
                constructors: Vec::new(),
                constructor_visibilities: Vec::new(),
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
            },
        );
        if let Some(string_info) = classes.get_mut("String") {
            let builtin_span = Span::new(candle_source::FileId(u32::MAX), 0, 0);
            string_info.fields.insert(
                "length".into(),
                FieldInfo {
                    ty: Type::Int,
                    mutable: false,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_getter: false,
                    span: builtin_span,
                },
            );
            string_info.fields.insert(
                "isEmpty".into(),
                FieldInfo {
                    ty: Type::Bool,
                    mutable: false,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_getter: false,
                    span: builtin_span,
                },
            );
            string_info.methods.insert(
                "codePointAt".into(),
                FunctionInfo {
                    return_type: Type::Char,
                    parameters: vec![Type::Int],
                    span: builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
            string_info.methods.insert(
                "substring".into(),
                FunctionInfo {
                    return_type: Type::String,
                    parameters: vec![Type::Int, Type::Int],
                    span: builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
            string_info.methods.insert(
                "contains".into(),
                FunctionInfo {
                    return_type: Type::Bool,
                    parameters: vec![Type::String],
                    span: builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
            for name in ["startsWith", "endsWith"] {
                string_info.methods.insert(
                    name.into(),
                    FunctionInfo {
                        return_type: Type::Bool,
                        parameters: vec![Type::String],
                        span: builtin_span,
                        builtin: true,
                        is_static: false,
                        visibility: Visibility::Public,
                        owner: None,
                        is_operator: false,
                    },
                );
            }
            string_info.methods.insert(
                "iterator".into(),
                FunctionInfo {
                    return_type: Type::Class("Iterator__char".into(), vec![]),
                    parameters: vec![],
                    span: builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
        }
        if let Some(type_info) = classes.get_mut("Type") {
            let builtin_span = Span::new(candle_source::FileId(u32::MAX), 0, 0);
            type_info.fields.insert(
                "id".into(),
                FieldInfo {
                    ty: Type::Int,
                    mutable: false,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_getter: false,
                    span: builtin_span,
                },
            );
            type_info.fields.insert(
                "name".into(),
                FieldInfo {
                    ty: Type::String,
                    mutable: false,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_getter: false,
                    span: builtin_span,
                },
            );
            type_info.fields.insert(
                "parent".into(),
                FieldInfo {
                    ty: Type::Class("Type".into(), vec![]),
                    mutable: false,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_getter: false,
                    span: builtin_span,
                },
            );
        }
        for name in ["unimplemented"] {
            functions.insert(
                name.into(),
                FunctionInfo {
                    return_type: Type::Void,
                    parameters: vec![],
                    span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
        }
        // --- OS builtins: clock, sleep, environment, directories, argv, exit ---
        let os_builtin_span = Span::new(candle_source::FileId(u32::MAX), 0, 0);
        let mut os_builtin = |name: &str, return_type: Type, parameters: Vec<Type>| {
            functions.insert(
                name.into(),
                FunctionInfo {
                    return_type,
                    parameters,
                    span: os_builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
        };
        os_builtin("now", Type::Int, vec![]);
        os_builtin("sleep", Type::Void, vec![Type::Int]);
        os_builtin("getenv", Type::String, vec![Type::String]);
        os_builtin("mkdir", Type::Bool, vec![Type::String]);
        os_builtin("removePath", Type::Bool, vec![Type::String]);
        os_builtin(
            "listDir",
            Type::Class("List__String".into(), vec![]),
            vec![Type::String],
        );
        os_builtin(
            "argv",
            Type::Class("List__String".into(), vec![]),
            vec![],
        );
        os_builtin("exit", Type::Void, vec![Type::Int]);
        // --- math builtins (double). Names are prefixed so they never collide
        // with reflect methods like `double.sqrt()` in lib/core/math_ext.candle.
        for (name, parameters) in [
            ("mathSqrt", vec![Type::Double]),
            ("mathExp", vec![Type::Double]),
            ("mathLog", vec![Type::Double]),
            ("mathSin", vec![Type::Double]),
            ("mathCos", vec![Type::Double]),
            ("mathFloor", vec![Type::Double]),
            ("mathCeil", vec![Type::Double]),
            ("mathAbs", vec![Type::Double]),
            ("mathPow", vec![Type::Double, Type::Double]),
        ] {
            os_builtin(name, Type::Double, parameters);
        }
        functions.insert(
            "chr".into(),
            FunctionInfo {
                return_type: Type::Char,
                parameters: vec![Type::Int],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        functions.insert(
            "jsonGetInt".into(),
            FunctionInfo {
                return_type: Type::Int,
                parameters: vec![Type::String, Type::String],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        // ---- standard library primitives (candle-stdlib) ----
        // Same shared table CIR and codegen read; see
        // crates/candle-stdlib/src/primitives.rs.
        use candle_stdlib::primitives::Param;
        let callback = |return_type: Type, parameters: Vec<Type>| Type::Function {
            return_type: Box::new(return_type),
            parameters,
        };
        for entry in candle_stdlib::primitives::PRIMITIVES {
            let parameters = entry
                .params
                .iter()
                .map(|param| match param {
                    Param::Int => Type::Int,
                    Param::Double => Type::Double,
                    Param::Bool => Type::Bool,
                    Param::String => Type::String,
                    Param::StringList => Type::Class("List__String".into(), vec![]),
                    Param::DoubleList => Type::Class("List__double".into(), vec![]),
                    Param::IntList => Type::Class("List__int".into(), vec![]),
                    Param::Char => Type::Char,
                    Param::IntTask => callback(Type::Void, vec![Type::Int]),
                    Param::IntPairTask => callback(Type::Void, vec![Type::Int, Type::Int]),
                    Param::IntMapper => callback(Type::Int, vec![Type::Int]),
                    Param::IntReducer => callback(Type::Int, vec![Type::Int, Type::Int]),
                    Param::DoubleMapper => callback(Type::Double, vec![Type::Int]),
                    Param::DoubleReducer => {
                        callback(Type::Double, vec![Type::Double, Type::Double])
                    }
                    Param::Any => Type::String,
                })
                .collect::<Vec<_>>();
            let return_type = match entry.ret {
                candle_stdlib::primitives::Ret::Void => Type::Void,
                candle_stdlib::primitives::Ret::Int => Type::Int,
                candle_stdlib::primitives::Ret::Double => Type::Double,
                candle_stdlib::primitives::Ret::Bool => Type::Bool,
                candle_stdlib::primitives::Ret::String => Type::String,
                candle_stdlib::primitives::Ret::Char => Type::Char,
                candle_stdlib::primitives::Ret::StringList => {
                    Type::Class("List__String".into(), vec![])
                }
                candle_stdlib::primitives::Ret::IntList => {
                    Type::Class("List__int".into(), vec![])
                }
                candle_stdlib::primitives::Ret::DoubleList => {
                    Type::Class("List__double".into(), vec![])
                }
                candle_stdlib::primitives::Ret::HttpResponse => {
                    Type::Class("HttpResponse".into(), vec![])
                }
            };
            functions.insert(
                entry.name.into(),
                FunctionInfo {
                    return_type,
                    parameters,
                    span: os_builtin_span,
                    builtin: true,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
        }
        functions.insert(
            "jsonGetString".into(),
            FunctionInfo {
                return_type: Type::String,
                parameters: vec![Type::String, Type::String],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        functions.insert(
            "ord".into(),
            FunctionInfo {
                return_type: Type::Int,
                parameters: vec![Type::Char],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        functions.insert(
            "typeOf".into(),
            FunctionInfo {
                return_type: Type::Class("Type".into(), vec![]),
                parameters: vec![Type::Error],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        functions.insert(
            "isSubClass".into(),
            FunctionInfo {
                return_type: Type::Bool,
                parameters: vec![
                    Type::Class("Type".into(), vec![]),
                    Type::Class("Type".into(), vec![]),
                ],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        functions.insert(
            "identical".into(),
            FunctionInfo {
                return_type: Type::Bool,
                parameters: vec![Type::Error, Type::Error],
                span: Span::new(candle_source::FileId(u32::MAX), 0, 0),
                builtin: true,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            },
        );
        Self {
            protocols: protocols::Plans::default(),
            diagnostics: Vec::new(),
            functions,
            classes,
            extensions: HashMap::new(),
            deprecated_fields: HashMap::new(),
            deprecated_methods: HashMap::new(),
            deprecated_extension_fields: HashMap::new(),
            deprecated_extension_methods: HashMap::new(),
            scopes: Vec::new(),
            current_return_type: Type::Void,
            current_function_mode: FunctionMode::Sync,
            current_yield_type: None,
            current_class: None,
            type_parameters: Vec::new(),
            loop_depth: 0,
            parallel_depth: 0,
            section_depth: 0,
        }
    }

    fn check(mut self, unit: &CompilationUnit, executable: bool) -> (SemanticResult, protocols::Plans) {
        self.collect_classes(unit);
        self.validate_class_contracts(unit);
        self.collect_functions(unit);
        self.collect_extensions(unit);
        if executable || self.functions.contains_key("main") {
            self.check_entry_point(unit.span);
        }
        for declaration in &unit.declarations {
            match declaration {
                Declaration::Function(function) => self.check_function(function),
                Declaration::Class(class) => self.check_class(class),
                Declaration::TypeAlias(_) => {}
                Declaration::Extension(extension) => self.check_extension(extension),
            }
        }
        (
            SemanticResult {
                diagnostics: self.diagnostics,
                functions: self.functions,
                classes: self.classes,
            },
            self.protocols,
        )
    }

    }

