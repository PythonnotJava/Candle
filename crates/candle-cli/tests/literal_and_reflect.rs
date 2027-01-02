use candle_source::FileId;

#[test]
fn missing_exponent_produces_one_diagnostic() {
    for literal in ["1e", "1e+", "1E-", "2.5e+", "2e_"] {
        let source = format!("double x() {{ return {literal}; }}");
        let lexed = candle_lexer::lex(FileId(0), &source);
        assert_eq!(lexed.diagnostics.len(), 1);
        assert_eq!(lexed.diagnostics[0].code, Some("L0003"));
        let parsed = candle_parser::parse(&source, &lexed.tokens);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    }
}

#[test]
fn specialized_reflect_defaults_use_the_receivers_signature() {
    let source = r#"
        class List<T> {}
        reflect List<int> {
            int value(int a=3, int b=4) { return a+b; }
            int again() { return this.value(b:1); }
        }
        reflect List<String> {
            int value(int other=9) { return other; }
        }
        int main() {
            List<int> first = [];
            List<String> second = [];
            return first.value() + first.value(b:2) + second.value() + first.again();
        }
    "#;
    let lexed = candle_lexer::lex(FileId(0), source);
    assert!(lexed.diagnostics.is_empty());
    let parsed = candle_parser::parse(source, &lexed.tokens);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let unit = candle_generics::monomorphize(&parsed.unit.unwrap()).unwrap();
    let mut bound = candle_bind::bind_calls(&unit).unwrap();
    let checked = candle_semantic::check_module_and_lower(&mut bound, false);
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    assert_eq!(
        candle_interpreter::execute_with_stack(&bound)
            .unwrap()
            .exit_code,
        25
    );
}
