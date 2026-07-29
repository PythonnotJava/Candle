#[cfg(test)]
mod tests {
    use super::*;
    use candle_lambda::lift_lambdas;
    use candle_lexer::lex;
    use candle_parser::parse;
    use candle_semantic::check;
    use candle_source::FileId;

    fn run(source: &str) -> ExecutionResult {
        let lexed = lex(FileId(0), source);
        let parsed = parse(source, &lexed.tokens);
        let unit = parsed.unit.unwrap();
        assert!(lexed.diagnostics.is_empty());
        assert!(parsed.diagnostics.is_empty());
        let unit = lift_lambdas(&unit).unwrap();
        let semantic = check(&unit);
        assert!(
            semantic.diagnostics.is_empty(),
            "{:?}",
            semantic.diagnostics
        );
        execute(&unit).unwrap()
    }

    #[test]
    fn stack_sized_entry_point_executes_programs() {
        let source = "int main() { alias value = 42; return value; }";
        let lexed = lex(FileId(0), source);
        let parsed = parse(source, &lexed.tokens);
        let unit = parsed.unit.unwrap();
        let unit = lift_lambdas(&unit).unwrap();
        assert!(check(&unit).diagnostics.is_empty());
        let result = execute_with_stack(&unit).unwrap();
        assert_eq!(result.exit_code, 42);
    }

    #[test]
    fn executes_async_await_and_propagates_failures() {
        let result = run(r#"
Future<int> failAsync() async { throw "boom"; }
Future<int> main() async {
    try { return await failAsync(); }
    catch (error) { return 42; }
}
"#);
        assert_eq!(result.exit_code, 42);
    }

    #[test]
    fn executes_async_generator_await_for_and_cancellation_finally() {
        let result = run(r#"
Future<int> twenty() async { return 20; }
Stream<int> values() async* {
    try {
        yield await twenty();
        yield 99;
    } final { print("cleanup"); }
}
Future<int> main() async {
    int result = 0;
    await for (int value in values()) {
        result += value;
        break;
    }
    return result + 22;
}
"#);
        assert_eq!(result.exit_code, 42);
        assert_eq!(result.output, "cleanup\n");
    }

    #[test]
    fn executes_await_for_continue_and_completes_stream_finally() {
        let result = run(r#"
Stream<int> values() async* {
    try { yield 1; yield 2; yield 3; }
    final { print("cleanup"); }
}
Future<int> main() async {
    int sum = 0;
    await for (int value in values()) {
        if (value == 2) { continue; }
        sum += value;
    }
    return sum - 4;
}
"#);
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.output, "cleanup\n");
    }

    #[test]
    fn file_close_updates_closed_state() {
        let path =
            std::env::temp_dir().join(format!("candle_file_close_{}.txt", std::process::id()));
        let source = format!(
            r#"
int main() {{
    File file = File("{}", FileMode.WriteOnly, FileContentType.text, Encoding.utf8);
    file.close();
    print(file.closed);
    file.delete();
    return 0;
}}
"#,
            path.to_string_lossy().replace(char::from(92), "/")
        );
        let result = run(&source);
        assert_eq!(result.output, "true\n");
    }

    #[test]
    fn executes_recursive_factorial() {
        let result = run(
            "int factorial(int value) { if (value <= 1) { return 1; } return value * factorial(value - 1); } int main() { print(factorial(5)); return 0; }",
        );
        assert_eq!(result.output, "120\n");
        assert_eq!(result.exit_code, 0);
    }

    #[test]
    fn executes_loops_and_assignments() {
        let result = run(
            "int main() { int sum = 0; for (alias i = 0; i < 5; i++) { sum += i; } when (sum < 12) { sum++; } print(sum); return sum; }",
        );
        assert_eq!(result.output, "12\n");
        assert_eq!(result.exit_code, 12);
    }

    #[test]
    fn executes_continue_across_loop_forms_and_generators() {
        let result = run(r#"
Iterable<int> values() sync* {
    for (int i = 0; i < 5; i++) { if (i == 2) { continue; } yield i; }
}
int main() {
    int total = 0;
    int i = 0;
    when (i < 5) { i++; if (i == 2) { continue; } total += i; }
    for (int j = 0; j < 5; j++) { if (j == 2) { continue; } total += j; }
    for (int value in values()) { total += value; }
    int outerFinal = 0;
    int k = 0;
    try { when (k < 3) { k++; if (k < 3) { continue; } } } final { outerFinal++; }
    int innerFinal = 0;
    for (int n = 0; n < 3; n++) {
        try { if (n < 2) { continue; } total += 10; } final { innerFinal++; }
    }
    return total + outerFinal + innerFinal + k - 46;
}
"#);
        assert_eq!(result.exit_code, 0);
    }

    #[test]
    fn executes_parallel_for_continue_with_nearest_target_and_finally() {
        let result = run(r#"
int main() {
    int total = 0;
    int cleaned = 0;
    parallel for (int outer = 0; outer < 3; outer++) {
        try {
            for (int inner = 0; inner < 3; inner++) {
                if (inner == 1) { continue; }
                total += 1;
            }
            if (outer == 1) { continue; }
            total += 10;
        } final { cleaned++; }
    }
    return total + cleaned - 29;
}
"#);
        assert_eq!(result.exit_code, 0);
    }

    #[test]
    fn short_circuits_boolean_operators() {
        let result = run(
            "int main() { int value = 0; if (false && ++value > 0) { value = 99; } if (true || ++value > 0) { print(value); } return value; }",
        );
        assert_eq!(result.output, "0\n");
        assert_eq!(result.exit_code, 0);
    }

    #[test]
    fn executes_class_construction_fields_and_method() {
        let result = run(
            "class Point { final int x; final int y; Point(this.x, this.y); int sum() { return this.x + this.y; } } int main() { alias point = Point(20, 22); print(point.sum()); return 0; }",
        );
        assert_eq!(result.output, "42\n");
        assert_eq!(result.exit_code, 0);
    }

    #[test]
    fn executes_sync_generators_and_for_in() {
        let result = run(r#"
Iterable<int> values(int count) sync* {
    int offset = 10;
    for (int i = 0; i < count; i++) {
        yield offset + i;
    }
}
int main() {
    int sum = 0;
    for (int value in values(4)) {
        print(value);
        sum += value;
    }
    return sum;
}
"#);
        assert_eq!(result.output, "10\n11\n12\n13\n");
        assert_eq!(result.exit_code, 46);
    }

    #[test]
    fn generator_finalizer_runs_on_completion_return_and_break() {
        let completed = run(r#"
Iterable<int> values() sync* {
    try {
        yield 1;
        yield 2;
    } final {
        print("complete-final");
    }
}
int main() {
    for (int value in values()) { print(value); }
    return 0;
}
"#);
        assert_eq!(completed.output, "1\n2\ncomplete-final\n");

        let returned = run(r#"
Iterable<int> values() sync* {
    try {
        yield 1;
        return;
    } final {
        print("return-final");
    }
}
int main() {
    for (int value in values()) { print(value); }
    return 0;
}
"#);
        assert_eq!(returned.output, "1\nreturn-final\n");

        let broken = run(r#"
Iterable<int> values() sync* {
    try {
        yield 1;
        yield 2;
    } final {
        print("break-final");
    }
}
int main() {
    for (int value in values()) {
        print(value);
        break;
    }
    return 0;
}
"#);
        assert_eq!(broken.output, "1\nbreak-final\n");
    }

    #[test]
    fn generator_finalizer_runs_when_generator_throws() {
        let result = run(r#"
Iterable<int> values() sync* {
    try {
        yield 1;
        throw "boom";
    } final {
        print("throw-final");
    }
}
int main() {
    try {
        for (int value in values()) { print(value); }
    } catch (e) {
        print(e);
    }
    return 0;
}
"#);
        assert_eq!(result.output, "1\nthrow-final\nboom\n");
    }

    #[test]
    fn generator_close_is_idempotent_and_runs_finalizer() {
        let result = run(r#"
Iterable<int> values() sync* {
    try {
        yield 1;
        yield 2;
    } final {
        print("closed");
    }
}
int main() {
    Iterator<int> iterator = values().iterator();
    if (iterator.moveNext()) { print(iterator.current); }
    iterator.close();
    iterator.close();
    return 0;
}
"#);
        assert_eq!(result.output, "1\nclosed\n");
    }

    #[test]
    fn generator_catch_can_yield_and_finally_runs() {
        let result = run(r#"
Iterable<int> values() sync* {
    try {
        yield 1;
        throw "boom";
    } catch (String error) {
        print(error);
        yield 2;
    } final {
        print("closed");
    }
}
int main() {
    int sum = 0;
    for (int value in values()) {
        print(value);
        sum += value;
    }
    return sum;
}
"#);
        assert_eq!(result.output, "1\nboom\n2\nclosed\n");
        assert_eq!(result.exit_code, 3);
    }

    #[test]
    fn generator_unmatched_catch_runs_finally_and_propagates() {
        let result = run(r#"
Iterable<int> values() sync* {
    try {
        yield 1;
        throw 7;
    } catch (String error) {
        yield 2;
    } final {
        print("closed");
    }
}
int main() {
    try {
        for (int value in values()) {
            print(value);
        }
    } catch (error) {
        print(error);
    }
    return 0;
}
"#);
        assert_eq!(result.output, "1\nclosed\n7\n");
    }

    #[test]
    fn closing_generator_suspended_in_catch_runs_finally() {
        let result = run(r#"
Iterable<int> values() sync* {
    try {
        throw "boom";
    } catch (String error) {
        yield 2;
        print("should-not-run");
    } final {
        print("closed");
    }
}
int main() {
    for (int value in values()) {
        print(value);
        break;
    }
    return 0;
}
"#);
        assert_eq!(result.output, "2\nclosed\n");
    }

    #[test]
    fn executes_for_in_inside_sync_generators() {
        let result = run(r#"
Iterable<int> source() sync* {
    yield 2;
    yield 4;
    yield 6;
}
Iterable<int> doubled() sync* {
    for (int value in source()) {
        yield value * 2;
    }
}
int main() {
    int sum = 0;
    for (int value in doubled()) {
        print(value);
        sum += value;
    }
    return sum;
}
"#);
        assert_eq!(result.output, "4\n8\n12\n");
        assert_eq!(result.exit_code, 24);
    }

    #[test]
    fn executes_sync_generator_instance_methods() {
        let result = run(r#"
class Counter {
    final int start;
    Counter(this.start);

    Iterable<int> values(int count) sync* {
        for (int i = 0; i < count; i++) {
            yield this.start + i;
        }
    }
}
int main() {
    alias counter = Counter(40);
    int sum = 0;
    for (int value in counter.values(3)) {
        print(value);
        sum += value;
    }
    return sum;
}
"#);
        assert_eq!(result.output, "40\n41\n42\n");
        assert_eq!(result.exit_code, 123);
    }

    #[test]
    fn executes_sync_generator_lambdas_with_captures() {
        let result = run(r#"
int main() {
    int offset = 40;
    final makeValues = lambda (int count) sync* {
        for (int i = 0; i < count; i++) {
            yield offset + i;
        }
    };
    int sum = 0;
    for (int value in makeValues(3)) {
        print(value);
        sum += value;
    }
    return sum;
}
"#);
        assert_eq!(result.output, "40\n41\n42\n");
        assert_eq!(result.exit_code, 123);
    }

    #[test]
    fn sync_generator_is_lazy_and_preserves_state() {
        let result = run(r#"
Iterable<int> values() sync* {
    print("start");
    int value = 1;
    yield value;
    value += 4;
    yield value;
    print("end");
}
int main() {
    alias unused = values();
    for (int value in values()) {
        print(value);
        if (value == 1) { break; }
    }
    return 0;
}
"#);
        assert_eq!(result.output, "start\n1\n");
    }
}
