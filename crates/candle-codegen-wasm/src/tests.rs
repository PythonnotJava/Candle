use super::*;
use candle_cir::{BasicBlock, Local, Parameter};
use wasmparser::{Parser, Payload};

fn unit() -> Module {
    let f = Function {
        name: "twice".into(),
        return_type: T::Int,
        is_external: false,
        async_resume: false,
        generator_resume: false,
        generator_close: false,
        generator_dispatch: vec![],
        native_abi: Vec::new(),
        generator_reference_mask: 0,
        parameters: vec![Parameter {
            name: "n".into(),
            ty: T::Int,
            local: 0,
        }],
        locals: vec![Local {
            id: 0,
            name: "n".into(),
            ty: T::Int,
            mutable: false,
        }],
        value_types: vec![T::Int, T::Int],
        blocks: vec![BasicBlock {
            id: 0,
            instructions: vec![
                I::Load {
                    result: 0,
                    local: 0,
                },
                I::Binary {
                    result: 1,
                    operator: B::Add,
                    left: 0,
                    right: 0,
                },
            ],
            terminator: Term::Return(Some(1)),
        }],
    };
    Module {
        functions: vec![f],
        types: vec![],
        statics: vec![],
        static_initializers: vec![],
    }
}

#[test]
fn scalar_library_needs_no_host_or_gc() {
    let m = unit();
    let bytes = compile(&m, &["twice".into()], Target::Standalone, true).unwrap();
    assert!(bytes.len() < 256);
    for payload in Parser::new(0).parse_all(&bytes) {
        if let Payload::ImportSection(s) = payload.unwrap() {
            assert_eq!(s.count(), 0)
        }
    }
    assert_eq!(
        bytes,
        compile(&m, &["twice".into()], Target::Standalone, true).unwrap()
    );
}

#[test]
fn reject_invalid_host_abi() {
    let mut m = unit();
    for s in [
        "main",
        "__proto__",
        "absent",
        "memory",
        "x\"/>",
        "candle_string_drop",
    ] {
        assert!(compile(&m, &[s.into()], Target::Standalone, true).is_err());
    }
    m.functions[0].return_type = T::Object(42);
    assert!(compile(&m, &["twice".into()], Target::Browser, true).is_err());
}

#[test]
fn unknown_external_diagnosed_only_if_used() {
    let mut m = unit();
    let mut f = m.functions[0].clone();
    f.name = "desktop".into();
    f.blocks[0].instructions[1] = I::Call {
        result: Some(1),
        function: "native_symbol".into(),
        arguments: vec![0],
    };
    m.functions.push(f);
    compile(&m, &["twice".into()], Target::Standalone, true).unwrap();
    let err = compile(&m, &["desktop".into()], Target::Standalone, true).unwrap_err();
    assert!(err.contains("native_symbol"));
}

#[test]
fn discarded_results_and_mixed_worker_abis_validate() {
    let mut m = unit();
    let mut f = m.functions[0].clone();
    f.name = "main".into();
    f.parameters.clear();
    f.blocks[0].instructions.insert(
        1,
        I::Call {
            result: None,
            function: "twice".into(),
            arguments: vec![0],
        },
    );
    m.functions.push(f);
    for target in [Target::Standalone, Target::Browser, Target::Shared] {
        for release in [true, false] {
            let bytes = compile(&m, &[], target, release).unwrap();
            wasmparser::Validator::new().validate_all(&bytes).unwrap();
        }
    }
}
