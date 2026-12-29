fn collect_nested_signals(statement: &Statement, top_level: bool, output: &mut Vec<Name>) {
    match statement {
        Statement::Signal(signal) => {
            if !top_level {
                output.push(signal.name.clone());
            }
            for child in &signal.body.statements {
                collect_nested_signals(child, false, output);
            }
        }
        Statement::Block(block) => {
            for child in &block.statements {
                collect_nested_signals(child, false, output);
            }
        }
        Statement::If(value) => {
            for child in &value.then_branch.statements {
                collect_nested_signals(child, false, output);
            }
            if let Some(other) = &value.else_branch {
                collect_nested_signals(other, false, output);
            }
        }
        Statement::When(value) => {
            for child in &value.body.statements {
                collect_nested_signals(child, false, output);
            }
        }
        Statement::For(value) | Statement::ParallelFor(value) => {
            for child in &value.body.statements {
                collect_nested_signals(child, false, output);
            }
        }
        Statement::Try(value) => {
            for child in &value.body.statements {
                collect_nested_signals(child, false, output);
            }
            for clause in &value.catches {
                for child in &clause.body.statements {
                    collect_nested_signals(child, false, output);
                }
            }
            if let Some(finalizer) = &value.finalizer {
                for child in &finalizer.statements {
                    collect_nested_signals(child, false, output);
                }
            }
        }
        Statement::Parallel(_) => {}
        _ => {}
    }
}

fn deprecation_info(annotations: &[Annotation]) -> Option<DeprecationInfo> {
    annotations
        .iter()
        .find(|annotation| annotation.name.text == "deprecated")
        .map(|annotation| DeprecationInfo {
            message: annotation
                .arguments
                .first()
                .and_then(|argument| match argument {
                    Expression::String { value, .. } => Some(value.clone()),
                    _ => None,
                }),
            span: annotation.span,
        })
}

fn common_literal_type(previous: Option<Type>, current: Type) -> Type {
    match previous {
        None => current,
        Some(previous) if previous == current => previous,
        Some(Type::Int) if current == Type::Double => Type::Double,
        Some(Type::Double) if current == Type::Int => Type::Double,
        Some(_) => Type::Class("Object".into(), vec![]),
    }
}

fn type_mangle_name(ty: &Type) -> String {
    match ty {
        Type::Int => "int".into(),
        Type::Double => "double".into(),
        Type::Bool => "bool".into(),
        Type::Char => "char".into(),
        Type::String => "String".into(),
        Type::Class(name, _) => name.clone(),
        Type::Nullable(inner) => format!("{}{}", candle_ast::NULLABLE_TYPE_PREFIX, type_mangle_name(inner)),
        _ => "Object".into(),
    }
}

fn prelude_mangled_type(name: &str) -> Type {
    if let Some(inner) = name.strip_prefix(candle_ast::NULLABLE_TYPE_PREFIX) {
        return Type::Nullable(Box::new(prelude_mangled_type(inner)));
    }
    match name {
        "int" => Type::Int,
        "double" => Type::Double,
        "bool" => Type::Bool,
        "char" => Type::Char,
        "String" => Type::String,
        "Object" => Type::Class("Object".to_owned(), vec![]),
        other => Type::Class(other.to_owned(), vec![]),
    }
}

fn eval_const_binary(
    left: ConstValue,
    operator: BinaryOperator,
    right: ConstValue,
) -> Result<ConstValue, &'static str> {
    use BinaryOperator::*;
    match (left, operator, right) {
        (ConstValue::String(a), Add, ConstValue::String(b)) => Ok(ConstValue::String(a + &b)),
        (ConstValue::Int(a), Add, ConstValue::Int(b)) => a
            .checked_add(b)
            .map(ConstValue::Int)
            .ok_or("integer constant overflow"),
        (ConstValue::Int(a), Subtract, ConstValue::Int(b)) => a
            .checked_sub(b)
            .map(ConstValue::Int)
            .ok_or("integer constant overflow"),
        (ConstValue::Int(a), Multiply, ConstValue::Int(b)) => a
            .checked_mul(b)
            .map(ConstValue::Int)
            .ok_or("integer constant overflow"),
        (ConstValue::Int(_), Divide | Remainder, ConstValue::Int(0)) => {
            Err("division by zero in constant expression")
        }
        (ConstValue::Int(a), Divide, ConstValue::Int(b)) => a
            .checked_div(b)
            .map(ConstValue::Int)
            .ok_or("integer constant overflow"),
        (ConstValue::Int(a), Remainder, ConstValue::Int(b)) => a
            .checked_rem(b)
            .map(ConstValue::Int)
            .ok_or("integer constant overflow"),
        (ConstValue::Double(a), Add, ConstValue::Double(b)) => Ok(ConstValue::Double(a + b)),
        (ConstValue::Double(a), Subtract, ConstValue::Double(b)) => Ok(ConstValue::Double(a - b)),
        (ConstValue::Double(a), Multiply, ConstValue::Double(b)) => Ok(ConstValue::Double(a * b)),
        (ConstValue::Double(a), Divide, ConstValue::Double(b)) => Ok(ConstValue::Double(a / b)),
        (ConstValue::Double(a), Remainder, ConstValue::Double(b)) => Ok(ConstValue::Double(a % b)),
        (ConstValue::Int(_), Power | FloorDivide, ConstValue::Int(0)) => {
            Err("division by zero in constant expression")
        }
        (ConstValue::Int(a), Power, ConstValue::Int(b)) if (0..=u32::MAX as i64).contains(&b) => a
            .checked_pow(b as u32)
            .map(ConstValue::Int)
            .ok_or("integer constant overflow"),
        (ConstValue::Int(_), Power, ConstValue::Int(_)) => Err("integer constant overflow"),
        (ConstValue::Int(a), FloorDivide, ConstValue::Int(b)) => {
            let quotient = a.checked_div(b).ok_or("integer constant overflow")?;
            let rounded = if (a % b != 0) && ((a < 0) != (b < 0)) {
                quotient.checked_sub(1).ok_or("integer constant overflow")?
            } else {
                quotient
            };
            Ok(ConstValue::Int(rounded))
        }
        (ConstValue::Double(a), Power, ConstValue::Double(b)) => Ok(ConstValue::Double(a.powf(b))),
        (ConstValue::Double(a), FloorDivide, ConstValue::Double(b)) => {
            Ok(ConstValue::Double((a / b).floor()))
        }
        (ConstValue::Int(a), op, ConstValue::Double(b)) => {
            eval_const_binary(ConstValue::Double(a as f64), op, ConstValue::Double(b))
        }
        (ConstValue::Double(a), op, ConstValue::Int(b)) => {
            eval_const_binary(ConstValue::Double(a), op, ConstValue::Double(b as f64))
        }
        (a, Equal, b) => Ok(ConstValue::Bool(a == b)),
        (a, NotEqual, b) => Ok(ConstValue::Bool(a != b)),
        (ConstValue::Int(a), Less, ConstValue::Int(b)) => Ok(ConstValue::Bool(a < b)),
        (ConstValue::Int(a), LessEqual, ConstValue::Int(b)) => Ok(ConstValue::Bool(a <= b)),
        (ConstValue::Int(a), Greater, ConstValue::Int(b)) => Ok(ConstValue::Bool(a > b)),
        (ConstValue::Int(a), GreaterEqual, ConstValue::Int(b)) => Ok(ConstValue::Bool(a >= b)),
        (ConstValue::Double(a), Less, ConstValue::Double(b)) => Ok(ConstValue::Bool(a < b)),
        (ConstValue::Double(a), LessEqual, ConstValue::Double(b)) => Ok(ConstValue::Bool(a <= b)),
        (ConstValue::Double(a), Greater, ConstValue::Double(b)) => Ok(ConstValue::Bool(a > b)),
        (ConstValue::Double(a), GreaterEqual, ConstValue::Double(b)) => {
            Ok(ConstValue::Bool(a >= b))
        }
        _ => Err("unsupported binary constant expression"),
    }
}

fn substitute_type(ty: &Type, parameters: &[String], arguments: &[Type]) -> Type {
    match ty {
        Type::TypeParameter(name) => parameters
            .iter()
            .position(|p| p == name)
            .and_then(|i| arguments.get(i))
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        Type::Nullable(inner) => {
            Type::Nullable(Box::new(substitute_type(inner, parameters, arguments)))
        }
        Type::Class(name, nested) => Type::Class(
            name.clone(),
            nested
                .iter()
                .map(|v| substitute_type(v, parameters, arguments))
                .collect(),
        ),
        _ => ty.clone(),
    }
}

fn block_definitely_returns(block: &Block) -> bool {
    block.statements.iter().any(statement_definitely_returns)
}

fn statement_definitely_returns(statement: &Statement) -> bool {
    match statement {
        Statement::Return(_) | Statement::Throw(_) => true,
        // `unimplemented()` is the library-level "not implemented yet" marker:
        // it always raises, so a function may end with it instead of a return.
        Statement::Expression(statement) => {
            matches!(
                &statement.expression,
                Expression::Call { callee, arguments, .. }
                    if arguments.is_empty()
                        && matches!(callee.as_ref(), Expression::Name(name) if name.text == "unimplemented")
            )
        }
        Statement::Block(block) => block_definitely_returns(block),
        Statement::If(statement) => {
            block_definitely_returns(&statement.then_branch)
                && statement
                    .else_branch
                    .as_deref()
                    .is_some_and(statement_definitely_returns)
        }
        Statement::Try(statement) => {
            // Without a catch, an exception propagates after the finalizer.
            // It cannot introduce a path that falls through the function.
            let protected = block_definitely_returns(&statement.body)
                && statement
                    .catches
                    .iter()
                    .all(|clause| block_definitely_returns(&clause.body));
            statement
                .finalizer
                .as_ref()
                .is_some_and(block_definitely_returns)
                || protected
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_lexer::lex;
    use candle_parser::parse;
    use candle_source::FileId;

    fn diagnostics(source: &str) -> Vec<Diagnostic> {
        let lexed = lex(FileId(0), source);
        let parsed = parse(source, &lexed.tokens);
        assert!(lexed.diagnostics.is_empty());
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        check(parsed.unit.as_ref().unwrap()).diagnostics
    }

    #[test]
    fn parallel_primitives_reject_non_functions_and_mismatched_callback_types() {
        let errors = diagnostics(
            r#"
void invalid(void Function(int) task, int Function(int) map, double Function(int) scale,
             int Function(int, int) combine, double Function(double, double) merge) {
    stdParallelForRange(0, 1, 1, null);
    stdParallelForRange(0, 1, 1, 42);
    stdParallelForChunks(0, 1, 1, task);
    stdParallelReduceInt(0, 1, 1, scale, merge, 0);
    stdParallelReduceDouble(0, 1, 1, map, combine, 0.0);
}
int main() { return 0; }
"#,
        );
        assert_eq!(errors.len(), 7, "{errors:?}");
        assert!(errors.iter().all(|error| error.code == Some("S0043")));
    }

    #[test]
    fn accepts_factorial_program() {
        let source = "int factorial(int value) { if (value <= 1) { return 1; } return value * factorial(value - 1); } int main() { alias result = factorial(5); print(result); return 0; }";
        assert!(diagnostics(source).is_empty());
    }

    #[test]
    fn reports_names_types_and_immutable_assignment() {
        let source = "int main() { final value = 1; value = true; missing = 2; return false; }";
        let codes: Vec<_> = diagnostics(source)
            .into_iter()
            .filter_map(|value| value.code)
            .collect();
        assert!(codes.contains(&"S0026"));
        assert!(codes.contains(&"S0025"));
        assert!(codes.contains(&"S0043"));
    }

    #[test]
    fn validates_control_flow_and_calls() {
        let source = "int add(int a, int b) { return a + b; } int main() { if (1) { break; } continue; add(1); return 0; }";
        let codes: Vec<_> = diagnostics(source)
            .into_iter()
            .filter_map(|value| value.code)
            .collect();
        assert!(codes.contains(&"S0040"));
        assert!(codes.contains(&"S0010"));
        assert!(codes.contains(&"S0110"));
        assert!(codes.contains(&"S0032"));
    }

    #[test]
    fn validates_continue_scope_for_parallel_control_flow() {
        let accepted = diagnostics(
            "int main() { parallel for (int i = 0; i < 3; i++) { if (i == 1) { continue; } } return 0; }",
        );
        assert!(accepted.is_empty(), "{accepted:?}");

        let rejected = diagnostics("int main() { parallel { section { continue; } } return 0; }");
        assert!(rejected.iter().any(|value| value.code == Some("S0110")));
    }

    #[test]
    fn rejects_continue_escaping_parallel_section_to_outer_loop() {
        let values = diagnostics(
            r#"
int main() {
    for (int i = 0; i < 3; i++) {
        parallel { section { continue; } }
    }
    return 0;
}
"#,
        );
        assert!(values.iter().any(|value| value.code == Some("S0110")));
    }

    #[test]
    fn requires_valid_main_and_complete_returns() {
        let source =
            "int helper(bool value) { if (value) { return 1; } } void main(int arg) { return; }";
        let codes: Vec<_> = diagnostics(source)
            .into_iter()
            .filter_map(|value| value.code)
            .collect();
        assert!(codes.contains(&"S0002"));
        assert!(codes.contains(&"S0004"));
    }

    #[test]
    fn rejects_non_boolean_truthiness() {
        let source = r#"
int main() {
    if (0) { return 1; }
    when (null) { break; }
    if ("") { return 2; }
    return 0;
}
"#;
        let lexed = candle_lexer::lex(candle_source::FileId(0), source);
        let parsed = candle_parser::parse(source, &lexed.tokens);
        let result = check(&parsed.unit.unwrap());
        let strict_bool_errors = result
            .diagnostics
            .iter()
            .filter(|value| value.code == Some("S0040"))
            .count();
        assert_eq!(strict_bool_errors, 3);
    }
    #[test]
    fn enforces_private_members_and_constructors() {
        let source = r#"
class Vault {
    private int secret;
    private Vault(this.secret);
    private int reveal() => this.secret;
}
int main() {
    Vault value = Vault(42);
    print(value.secret);
    print(value.reveal());
    return 0;
}
"#;
        let codes: Vec<_> = diagnostics(source)
            .into_iter()
            .filter_map(|value| value.code)
            .collect();
        assert!(codes.contains(&"S0085"));
        assert!(codes.contains(&"S0086"));
    }

    #[test]
    fn allows_private_access_inside_declaring_class() {
        let source = r#"
class Vault {
    private int secret;
    public Vault(this.secret);
    private int doubleSecret() => this.secret * 2;
    public int reveal() => this.doubleSecret();
}
int main() { print(Vault(21).reveal()); return 0; }
"#;
        assert!(diagnostics(source).is_empty());
    }
    #[test]
    fn validates_compile_time_constants() {
        let valid = r#"int main() { const int base = 20; const int answer = base * 2 + 2; const String name = "Can" + "dle"; print(answer); print(name); return 0; }"#;
        assert!(diagnostics(valid).is_empty());
        let invalid = "int value() => 42; int main() { const int result = value(); return 0; }";
        assert!(
            diagnostics(invalid)
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0087"))
        );
    }
    #[test]
    fn validates_const_constructor_expressions() {
        let valid = r#"
final class ConstSpan {
    final int seconds;
    ConstSpan(this.seconds);
}
int main() {
    final spanValue = const ConstSpan(1);
    return 0;
}
"#;
        let valid_diagnostics = diagnostics(valid);
        assert!(valid_diagnostics.is_empty(), "{valid_diagnostics:?}");

        let mutable = r#"
class MutableBox { int value; MutableBox(this.value); }
int main() { final value = const MutableBox(1); return 0; }
"#;
        assert!(
            diagnostics(mutable)
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0087"))
        );

        let runtime_argument = r#"
final class ConstSpan { final int seconds; ConstSpan(this.seconds); }
int runtimeValue() => 1;
int main() { final spanValue = const ConstSpan(runtimeValue()); return 0; }
"#;
        assert!(
            diagnostics(runtime_argument)
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0087"))
        );
    }

    #[test]
    fn validates_reflect_members_and_ambiguity() {
        let valid = r#"
reflect String { int doubled() => this.length * 2; bool hasContent => !this.isEmpty; }
int main() { String value = "x"; print(value.doubled()); print(value.hasContent); return 0; }
"#;
        assert!(diagnostics(valid).is_empty());
        let ambiguous = r#"
reflect int { int square() => this * this; }
reflect int { int square() => this; }
int main() { return 0; }
"#;
        assert!(
            diagnostics(ambiguous)
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0089"))
        );
        let stored = r#"
reflect int { int invalid = 1; }
int main() { return 0; }
"#;
        assert!(
            diagnostics(stored)
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0088"))
        );
    }
    #[test]
    fn warns_on_deprecated_member_use_without_failing() {
        let source = r#"
class Api { @deprecated("use current") int old; int current; Api(this.old, this.current); @deprecated int legacy() => this.current; }
reflect String { @deprecated("use length") int oldLength => this.length; }
int main() { Api api = Api(1, 2); print(api.old); print(api.legacy()); print("x".oldLength); return 0; }
"#;
        let values = diagnostics(source);
        assert_eq!(
            values
                .iter()
                .filter(|diagnostic| diagnostic.code == Some("W0001"))
                .count(),
            3
        );
        assert!(
            values
                .iter()
                .filter(|diagnostic| diagnostic.code == Some("W0001"))
                .all(|diagnostic| diagnostic.severity == candle_diagnostics::Severity::Warning)
        );
        assert!(
            !values
                .iter()
                .any(|diagnostic| diagnostic.severity == candle_diagnostics::Severity::Error)
        );
    }
    #[test]
    fn validates_operator_annotations_and_binding() {
        let valid = r#"
class Value { int number; Value(this.number); @operator Value __add__(Value other) => Value(this.number + other.number); @operator bool __eq__(Value other) => this.number == other.number; }
int main() { Value result = Value(20) + Value(22); print(result == Value(42)); return 0; }
"#;
        assert!(diagnostics(valid).is_empty());
        let invalid = r#"
class Bad { @operator static int __add__(int a) => a; @operator int unknown(int a) => a; @operator void __eq__(Bad other) {} }
int main() { return 0; }
"#;
        let values = diagnostics(invalid);
        assert!(
            values
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0090"))
        );
        assert!(
            values
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0091"))
        );
        assert!(
            values
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0092"))
        );
    }
    #[test]
    fn missing_operator_on_cyclic_class_reports_the_cycle() {
        let source = "class A inherit B {} class B inherit A {} int main() { A a = A(); print(a + 1); return 0; }";
        assert!(diagnostics(source).iter().any(|d| d.code == Some("S0078")));
    }

    #[test]
    fn rejects_invalid_magic_signatures_and_stores() {
        for (source, code) in [
            ("class Bad { @operator int __neg__(int a) => a; }", "S0091"),
            (
                "class Bad { @operator int __len__() => 0; @operator int __bool__() => 1; }",
                "S0092",
            ),
            (
                "class Bad { @operator String __format__(int a) => \"x\"; }",
                "S0091",
            ),
            (
                "class Bad { @operator int __set__(int i, int v) => v; }",
                "S0093",
            ),
            (
                "class Bad { @operator int __get__(int i) => i; @operator void __set__(int i, String v) {} } void f(Bad b) { b[0] += 1; }",
                "S0063",
            ),
            (
                "class Bad { @operator int __iadd__(int i) => i; } void f(Bad b) { b += 1; }",
                "S0043",
            ),
        ] {
            let errors = diagnostics(&format!("{source} int main() {{ return 0; }}"));
            assert!(
                errors.iter().any(|d| d.code == Some(code)),
                "{source}: {errors:?}"
            );
        }
    }

    #[test]
    fn symbolic_comparisons_require_explicit_boolean_conditions() {
        let class = "class Rule { @operator Rule __ge__(int n) => this; }";
        let valid =
            format!("{class} int main() {{ Rule r = Rule() >= 1; Rule s = 1 <= r; return 0; }}");
        assert!(diagnostics(&valid).is_empty());
        let invalid =
            format!("{class} int main() {{ if (Rule() >= 1) {{ return 1; }} return 0; }}");
        assert!(
            diagnostics(&invalid)
                .iter()
                .any(|d| d.code == Some("S0040"))
        );
    }

    #[test]
    fn nullable_symbolic_equality_needs_unwrapping_but_keeps_null_checks() {
        let class = "class Rule { @operator Rule __eq__(Rule other) => this; }";
        let valid =
            format!("{class} bool f(Rule? a) {{ return null == a; }} int main() {{ return 0; }}");
        assert!(diagnostics(&valid).is_empty());
        let invalid = format!(
            "{class} bool f(Rule? a, Rule? b) {{ return a == b; }} int main() {{ return 0; }}"
        );
        assert!(
            diagnostics(&invalid)
                .iter()
                .any(|d| d.code == Some("S0092"))
        );
    }

    #[test]
    fn format_specifier_is_text_and_does_not_bind_to_a_global_function() {
        let source = r#"
class Number {
    @operator String __format__(String spec) => spec;
}
int format() => 1;
int main() {
    Number x = Number();
    String message = f"{true ? x : Number():#.2f}";
    return format();
}
"#;
        let mut unit = parse(source, &lex(FileId(0), source).tokens).unit.unwrap();
        let result = check_and_lower(&mut unit);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert!(check(&unit).diagnostics.is_empty());
    }

    #[test]
    fn operator_protocols_lower_once_and_keep_explicit_user_functions() {
        let source = r#"
class F {
    @operator int __call__(int x) => x;
    @operator int __len__() => 2;
}
int len(F f) => 9;
int main() { F f = F(); return f(len(f) + f.length); }
"#;
        let mut unit = parse(source, &lex(FileId(0), source).tokens).unit.unwrap();
        let result = check_and_lower(&mut unit);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        let once = unit.clone();
        assert!(check_and_lower(&mut unit).diagnostics.is_empty());
        assert_eq!(unit, once);
        let Declaration::Function(main) = unit.declarations.last().unwrap() else {
            panic!()
        };
        let Statement::Return(ret) = main.body.statements.last().unwrap() else {
            panic!()
        };
        let Some(Expression::Call {
            callee, arguments, ..
        }) = &ret.value
        else {
            panic!()
        };
        assert!(
            matches!(&**callee, Expression::Member { member, .. } if member.text == "__call__")
        );
        let Expression::Binary { left, right, .. } = &arguments[0] else {
            panic!()
        };
        assert!(matches!(&**left, Expression::Call { callee, .. }
            if matches!(&**callee, Expression::Name(name) if name.text == "len")));
        assert!(matches!(&**right, Expression::Call { callee, .. }
            if matches!(&**callee, Expression::Member { member, .. } if member.text == "__len__")));
    }

    #[test]
    fn validates_parallel_signal_dependencies() {
        let valid = r#"
int main() { parallel { delay(ready) section { print("consumer"); } section { signal(ready) { print("producer"); } } } return 0; }
"#;
        assert!(diagnostics(valid).is_empty());
        let missing =
            r#"int main() { parallel { delay(missing) section { print("x"); } } return 0; }"#;
        assert!(
            diagnostics(missing)
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0096"))
        );
        let duplicate = r#"int main() { parallel { section { signal(done) {} } section { signal(done) {} } } return 0; }"#;
        assert!(
            diagnostics(duplicate)
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0095"))
        );
        let escaping = r#"int main() { parallel { section { return 1; } } return 0; }"#;
        assert!(
            diagnostics(escaping)
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0097"))
        );
    }
    #[test]
    fn validates_async_and_generator_semantics() {
        let valid = r#"
ellipsis Future<int> fetch();
Iterable<int> values() sync* { yield 1; yield 2; }
Stream<int> events() async* { yield await fetch(); }
Future<int> main() async {
    int result = await fetch();
    for (int value in values()) { print(value); }
    await for (int value in events()) { print(value); }
    return result;
}
"#;
        assert!(diagnostics(valid).is_empty(), "{:?}", diagnostics(valid));

        let invalid = r#"
int awaitOutside(Future<int> value) { return await value; }
int awaitNonFuture() async { return await 1; }
int yieldOutside() { yield 1; return 0; }
int wrongAsync() async { return 1; }
Stream<int> wrongSync() sync* { yield 1; }
Iterable<int> wrongStream() async* { yield 1; }
Iterable<int> wrongYield() sync* { yield "text"; }
Iterable<int> returnValue() sync* { return 1; }
void badFor(Stream<int> stream, Iterable<int> iterable) async {
    for (int value in stream) { print(value); }
    await for (int value in iterable) { print(value); }
}
int main() { return 0; }
"#;
        let codes: Vec<_> = diagnostics(invalid)
            .into_iter()
            .filter_map(|diagnostic| diagnostic.code)
            .collect();
        for expected in [
            "S0101", "S0102", "S0103", "S0105", "S0106", "S0108", "S0109", "S0110", "S0043",
        ] {
            assert!(codes.contains(&expected), "missing {expected}: {codes:?}");
        }
    }

    #[test]
    fn rejects_await_for_outside_async_context() {
        let source = r#"
ellipsis Stream<int> events();
void consume() { await for (int value in events()) { print(value); } }
int main() { return 0; }
"#;
        assert!(
            diagnostics(source)
                .iter()
                .any(|diagnostic| diagnostic.code == Some("S0107"))
        );
    }
}
