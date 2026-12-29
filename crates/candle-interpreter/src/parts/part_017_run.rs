#[cfg(test)]
mod tests {
    use super::*;
    use candle_lambda::lift_lambdas;
    use candle_lexer::lex;
    use candle_parser::parse;
    use candle_semantic::check;
    use candle_source::FileId;

    fn parse_unit(source: &str) -> CompilationUnit {
        let lexed = lex(FileId(0), source);
        let parsed = parse(source, &lexed.tokens);
        let unit = parsed.unit.unwrap();
        assert!(lexed.diagnostics.is_empty());
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        lift_lambdas(&unit).unwrap()
    }

    fn run(source: &str) -> ExecutionResult {
        let unit = parse_unit(source);
        let semantic = check(&unit);
        assert!(
            semantic.diagnostics.is_empty(),
            "{:?}",
            semantic.diagnostics
        );
        execute(&unit).unwrap()
    }

    #[test]
    fn substring_checks_both_unicode_scalar_boundaries() {
        let result = run(r#"
void part(String text, int first, int last) {
    try { print("<" + text.substring(first, last) + ">"); }
    catch (RangeError e) { print(e.message); }
}
int main() {
    String s = "烛🕯a";
    part(s, 1, 3);
    part(s, 3, 3);
    part("", 0, 0);
    part(s, 0, 4);
    part(s, 4, 4);
    part(s, 2, 1);
    part(s, -1, 0);
    return 0;
}
"#);
        assert_eq!(result.output, format!("<🕯a>\n<>\n<>\n{}", "String range out of range\n".repeat(4)));
    }

    #[test]
    fn contains_works_on_list_fields_and_temporaries() {
        // This unit test exercises dynamic dispatch without the SDK prelude
        // or monomorphization. cli_regression also tests the full pipeline.
        let unit = parse_unit(r#"
class Menu { List<String> choices = ["tea", "coffee"]; }
int main() {
    Menu m = Menu();
    print(m.choices.contains("tea"));
    print(Menu().choices.contains("water"));
    return 0;
}
"#);
        assert_eq!(execute(&unit).unwrap().output, "true\nfalse\n");
    }

    #[test]
    fn field_add_dispatches_once_to_custom_methods_and_lists() {
        let unit = parse_unit(r#"
class Variables {
    int add(int kind, String name, int lower, int upper) {
        print(name);
        return kind + upper - lower;
    }
}
class Model {
    Variables variables = Variables();
    List<int> values = [];
    static List<int> shared = [];
    Model receiver() { print("receiver"); return this; }
    int arg() { print("argument"); return 3; }
}
int main() {
    Model m = Model();
    print(m.receiver().variables.add(m.arg(), "x", 2, 9));
    m.receiver().values.add(m.arg());
    print(m.values[0]);
    Model.shared.add(7);
    print(Model.shared[0]);
    return 0;
}
"#);
        assert_eq!(execute_with_stack(&unit).unwrap().output,
            "receiver\nargument\nx\n10\nreceiver\nargument\n3\n7\n");
    }

    #[test]
    fn per_run_argv_isolated_and_embedding_captures_console_output() {
        let unit = parse_unit(r#"
int main() {
    alias args = argv();
    stdout.write(args[0]);
    stdout.writeLine(args[1]);
    print(args[2]);
    return 0;
}
"#);
        let semantic = check(&unit);
        assert!(semantic.diagnostics.is_empty(), "{:?}", semantic.diagnostics);
        let before = std::env::args_os().collect::<Vec<_>>();
        std::thread::scope(|scope| {
            for label in ["a.candle", "other name", "中文😀"] {
                let unit = &unit;
                scope.spawn(move || {
                    let args = [label.to_owned(), String::new(), "--backend".to_owned()];
                    let result = execute_with_args(unit, &args).unwrap();
                    assert_eq!(result.exit_code, 0);
                    assert_eq!(result.output, format!("{label}\n--backend\n"));
                });
            }
        });
        assert_eq!(before, std::env::args_os().collect::<Vec<_>>());
    }

    #[test]
    fn explicit_object_base_accepts_default_and_user_constructors() {
        let result = run(r#"
class Item inherit Object { int value; Item(this.value); }
class Empty inherit Object {}
int main() { Empty e = Empty(); Item i = Item(42); return i.value; }
"#);
        assert_eq!(result.exit_code, 42);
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
    fn async_calls_and_ready_awaits_run_in_fifo_order() {
        let result = run(r#"
Future<int> ready() async { print(0); return 20; }
Future<int> observe(Future<int> future, int id) async {
    print(id);
    int value = await future;
    print(id + 10);
    return value + 1;
}
Future<int> main() async {
    Future<int> gate = ready();
    Future<int> a = observe(gate, 1);
    Future<int> b = observe(gate, 2);
    print(99);
    int result = await b;
    result += await a;
    return result;
}
"#);
        assert_eq!(result.exit_code, 42);
        assert_eq!(result.output, "99\n0\n1\n2\n11\n12\n");
    }

    #[test]
    fn async_main_drains_unawaited_tasks_and_preserves_partial_expressions() {
        let result = run(r#"
Future<int> task(int n) async { print(n); return n; }
int left() { print(20); return 20; }
Future<int> main() async {
    int answer = left() + await task(22);
    Future<int> pending = task(99);
    print(answer);
    return answer;
}
"#);
        assert_eq!(result.exit_code, 42);
        assert_eq!(result.output, "20\n22\n42\n99\n");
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
    fn iterator_reads_each_utf8_scalar_once() {
        let text = "a烛🕯é".repeat(512);
        // The test harness has no monomorphization pass for Iterator<T> or
        // List<T>. Feed these cursor tests straight into the interpreter.
        let unit = parse_unit(&format!(r#"
int main() {{
    String text = "{text}";
    Iterator<char> cursor = text.iterator();
    int sum = 0;
    when (cursor.moveNext()) {{
        sum += ord(cursor.current);
    }}
    print(cursor.moveNext());
    return sum;
}}
"#));
        let result = execute(&unit).unwrap();
        assert_eq!(result.exit_code, text.chars().map(|c| c as i64).sum::<i64>());
        assert_eq!(result.output, "false\n");
    }

    #[test]
    fn iterator_aliases_share_position_and_see_list_updates() {
        let unit = parse_unit(r#"
bool advance(Iterator<int> cursor) {
    return cursor.moveNext();
}
int main() {
    List<int> data = [1, 2];
    Iterator<int> first = data.iterator();
    Iterator<int> second = first;
    print(advance(second));
    print(first.current);
    data[1] = 42;
    print(first.moveNext());
    return second.current;
}
"#);
        let result = execute(&unit).unwrap();
        assert_eq!(result.exit_code, 42);
        assert_eq!(result.output, "true\n1\ntrue\n");
    }

    #[test]
    fn division_overflow_is_catchable_including_floor_and_remainder() {
        let result = run(r#"
int main() {
    int min = -9223372036854775807 - 1;
    try { print(min / -1); } catch (StateError e) { print(1); }
    try { print(min % -1); } catch (StateError e) { print(2); }
    try { print(min ~/ -1); } catch (StateError e) { print(3); }
    try { print(2 ** 63); } catch (StateError e) { print(4); }
    return -7 ~/ 2;
}
"#);
        assert_eq!(result.exit_code, -4);
        assert_eq!(result.output, "1\n2\n3\n4\n");
    }

    #[test]
    fn thrown_methods_and_constructors_restore_caller_scope() {
        let result = run(r#"
class Fail {
    Fail(bool fail) { if (fail) { throw "ctor"; } }
    void fail() { throw "method"; }
}
int main() {
    int n = 42;
    try { int n = 1; Fail(true); } catch (e) { print(n); }
    Fail obj = Fail(false);
    try { int n = 2; obj.fail(); } catch (e) { print(n); }
    return n;
}
"#);
        assert_eq!(result.exit_code, 42);
        assert_eq!(result.output, "42\n42\n");
    }

    #[test]
    fn operator_dispatch_table_covers_every_arithmetic_family() {
        // Each family returns a distinct value, so the test detects
        // accidental use of a direct operator during reflected/in-place calls.
        let mut class = String::from("class Num { int n; Num(this.n);");
        let mut body = String::from("int main(){ Num a = Num(0);");
        let mut expected = String::new();
        for (i, (symbol, method)) in [
            ("+", "add"), ("-", "sub"), ("*", "mul"), ("/", "div"),
            ("%", "mod"), ("**", "pow"), ("~/", "floordiv"),
            ("&", "and"), ("|", "or"), ("^", "xor"),
            ("<<", "lshift"), (">>", "rshift"), (">>>", "urshift"),
        ].iter().enumerate() {
            class.push_str(&format!(
                "@operator int __{method}__(int x) => {i};
                 @operator int __r{method}__(int x) => 100 + {i};
                 @operator Num __i{method}__(int x) => Num(200 + {i});"
            ));
            body.push_str(&format!(
                "print(a {symbol} 5); print(5 {symbol} a); a {symbol}= 5; print(a.n);"
            ));
            expected.push_str(&format!("{i}\n{}\n{}\n", i + 100, i + 200));
        }
        let unit = parse_unit(&format!("{class}}} {body} return 0; }}"));
        assert_eq!(execute_with_stack(&unit).unwrap().output, expected);
    }

    #[test]
    fn reflected_mixed_types_complements_and_plain_methods() {
        let unit = parse_unit(r#"
class A {
    @operator bool __eq__(A b) => true;
    @operator int __add__(int n) => 101;
    @operator bool __gt__(int n) => n == 3;
}
class B {
    @operator bool __ne__(B b) => false;
    @operator int __radd__(A other) => 22;
    @operator String __le__(int n) => "constraint";
}
class Plain inherit A { bool __eq__(A other) => true; }
int main() {
    A a = A(); B b = B(); Plain p = Plain();
    print(a + 1); print(a + b); print(3 < a); print(b <= 2); print(2 >= b);
    print(a != A()); print(b == B()); print(p == Plain());
    print(a == null); print(null != a);
    return 0;
}
"#);
        assert_eq!(execute_with_stack(&unit).unwrap().output,
            "101\n22\ntrue\nconstraint\nconstraint\nfalse\ntrue\nfalse\nfalse\ntrue\n");
    }

    #[test]
    fn incompatible_inplace_uses_matching_direct_then_reflected_operator() {
        let unit = parse_unit(r#"
class Other {
    int n;
    Other(this.n);
    @operator Number __radd__(Number v) => Number(v.n + 1000 + this.n);
}
class Third {
    @operator Number __radd__(Number v) => Number(v.n + 100);
}
class Number {
    int n;
    Number(this.n);
    @operator Number __iadd__(int k) => Number(this.n + 10 * k);
    @operator Number __add__(Other value) => Number(this.n + value.n);
}
int main() {
    Number a = Number(3);
    a += Other(5); print(a.n);
    a += 2; print(a.n);
    a += Third(); print(a.n);
    Number b = a + Other(5); print(b.n);
    Number c = b + Third(); print(c.n);
    return 0;
}
"#);
        assert_eq!(execute_with_stack(&unit).unwrap().output, "8\n28\n128\n133\n233\n");
    }

    #[test]
    fn plain_override_shadows_operator_but_remains_explicitly_callable() {
        let unit = parse_unit(r#"
class Base {
    @operator bool __eq__(Base other) => true;
    @operator int __add__(Right rhs) => 17;
}
class Plain inherit Base {
    @override bool __eq__(Base other) => true;
    @override int __add__(Right rhs) => 35;
}
class Inherited inherit Base {}
class Right {
    @operator int __radd__(Base lhs) => 42;
}
int main() {
    Plain p = Plain(); Plain q = Plain();
    Inherited a = Inherited(); Inherited b = Inherited();
    Right r = Right();
    print(p == q); print(p != q); print(p.__eq__(q)); print(p + r); print(p.__add__(r));
    print(a == b); print(a != b); print(a + r);
    return 0;
}
"#);
        assert_eq!(execute_with_stack(&unit).unwrap().output,
            "false\ntrue\ntrue\n42\n35\ntrue\nfalse\n17\n");
    }

    #[test]
    fn operator_binding_uses_declared_receiver_and_only_annotated_overrides() {
        let unit = parse_unit(r#"
class Base {
    @operator bool __eq__(Base other) => true;
    @operator int __neg__() => 1;
}
class Child inherit Base {
    @override bool __eq__(Base other) => false;
    @override int __neg__() => 2;
}
class Marked inherit Base {
    @override @operator bool __eq__(Base other) => false;
    @override @operator int __neg__() => 3;
}
bool compare(Base x) => x == Child();
Base getChild() => Child();
class Holder { Base element = Child(); }
int main() {
    Child c = Child(); Base b = Child(); Base v = Marked(); Holder h = Holder();
    print(c == Child()); print(b == Child()); print(c == b); print(c != b);
    print(compare(c)); print(getChild() == c); print(h.element == c);
    print(v == Child()); print(-b); print(-v); print(b.__eq__(c)); print(b.__neg__());
    return 0;
}
"#);
        assert_eq!(execute_with_stack(&unit).unwrap().output,
            "false\ntrue\ntrue\nfalse\ntrue\ntrue\ntrue\nfalse\n1\n3\nfalse\n2\n");
    }

    #[test]
    fn compound_dispatch_preserves_nullable_and_specialized_argument_types() {
        // The CLI runs monomorphization before the interpreter, yielding
        // these specialized names even for variables holding empty lists.
        let unit = parse_unit(r#"
class List__int {}
class List__String {}
class Num {
    int n;
    Num(this.n);
    @operator Num __iadd__(List__int xs) => Num(this.n + 100);
    @operator Num __add__(List__String xs) => Num(this.n + 1);
    @operator Num __isub__(int v) => Num(this.n - 10);
    @operator Num __sub__(int? v) => Num(this.n - 2);
}
int main() {
    Num a = Num(1); List__int xs = []; List__String ys = []; int? k = 2;
    a += ys; print(a.n);
    a += xs; print(a.n);
    a -= k; print(a.n);
    a -= 2; print(a.n);
    a += ["x"]; print(a.n);
    return 0;
}
"#);
        assert_eq!(execute_with_stack(&unit).unwrap().output, "2\n102\n100\n90\n91\n");
    }

    #[test]
    fn null_skips_equality_overloads_but_reaches_nullable_arithmetic() {
        let unit = parse_unit(r#"
class Num {
    int n;
    Num(this.n);
    @operator Num __add__(int? x) => Num(this.n + (x ?? 2));
    @operator Num __radd__(int? x) => Num(this.n + (x ?? 3));
    @operator bool __eq__(int? x) => true;
}
int main() {
    Num a = Num(1); int? x = null;
    print(a == x); print(x != a);
    Num b = a + x; print(b.n);
    Num c = x + a; print(c.n);
    a += x; print(a.n);
    return 0;
}
"#);
        assert_eq!(execute_with_stack(&unit).unwrap().output, "false\ntrue\n3\n4\n3\n");
    }

    #[test]
    fn mutation_places_evaluate_once_and_write_only_after_success() {
        let unit = parse_unit(r#"
class Count {
    int n;
    Count(this.n);
    @operator Count __add__(int x) => Count(this.n+x);
    @operator Count __inc__() => Count(this.n+1);
    @operator Count __dec__() => Count(this.n-1);
    @operator int __neg__() => -this.n;
    @operator int __pos__() => this.n;
    @operator bool __not__() => false;
    @operator int __invert__() => ~this.n;
    @operator Count __isub__(int x) { throw "no store"; }
}
class Box {
    Count value = Count(5);
    static int shared = 10;
    Box recv() { print("receiver"); return this; }
    int key() { print("key"); return 1; }
    int rhs() { print("rhs"); return 2; }
    @operator Count __get__(int i) { print("read"); return this.value; }
    @operator void __set__(int i, Count x) { print("write"); this.value = x; }
}
int main() {
    Box b = Box();
    b.recv()[b.key()] += b.rhs();
    print(b.value.n);
    Count before = b.value++;
    Count after = --b[1];
    print(before.n); print(after.n);
    try { b[1] -= 1; } catch(e) { print(e); }
    print(-after); print(+after); print(!after); print(~after);
    Box.shared **= 2; Box.shared ~/= 9; print(Box.shared);
    List<int> values = [2,3]; values[1] *= 4; print(values[1]++);
    Map<String,int> map = {"x": 3}; map["x"] += 4; print(++map["x"]);
    return 0;
}
"#);
        assert_eq!(execute_with_stack(&unit).unwrap().output,
            "receiver\nkey\nread\nrhs\nwrite\n7\nread\nwrite\n7\n7\nread\nno store\n-7\n7\nfalse\n-8\n11\n12\n8\n");
    }

    #[test]
    fn generated_protocol_method_calls_evaluate_receiver_first() {
        let unit = parse_unit(r#"
class Obj {
    @operator int __call__(int n) => n;
}
Obj get() { print(1); return Obj(); }
int arg() { print(2); return 3; }
int main() { print(get().__call__(arg())); return 0; }
"#);
        assert_eq!(execute_with_stack(&unit).unwrap().output, "1\n2\n3\n");
    }

    #[test]
    fn super_starts_above_the_declaring_class() {
        let result = run(r#"
class Base { int answer() => 41; }
class Middle inherit Base {
    @override
    int answer() => super.answer() + 1;
}
class Leaf inherit Middle {}
int main() { Leaf item = Leaf(); return item.answer(); }
"#);
        assert_eq!(result.exit_code, 42);
    }

    #[test]
    fn ordinary_methods_named_like_iterator_builtins_still_dispatch() {
        let result = run(r#"
class Cursor {
    bool moveNext() { return true; }
    int iterator() { return 42; }
    void close() { print("closed"); }
}
int main() {
    Cursor cursor = Cursor();
    print(cursor.moveNext());
    cursor.close();
    return cursor.iterator();
}
"#);
        assert_eq!(result.exit_code, 42);
        assert_eq!(result.output, "true\nclosed\n");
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

    #[test]
    fn parallel_primitives_run_in_order_and_apply_each_seed_once() {
        let result = run(r#"
int add(int a, int b) { return a + b; }
int main() {
    int bias = 10;
    print(stdParallelMaxWorkers());
    stdParallelForRange(-1, 2, 0, lambda (int i) { print(i + bias); });
    stdParallelForChunks(-2, 5, 3, lambda (int lo, int hi) { print(lo); print(hi); });
    print(stdParallelReduceInt(-1, 2, 2, lambda (int i) => i + bias, add, 17));
    print(stdParallelReduceDouble(0, 3, 0, lambda (int i) => 0.5 * i,
        lambda (double x, double y) => x + y, 13.0));
    return 0;
}
"#);
        assert_eq!(result.output, "1\n9\n10\n11\n-2\n1\n1\n4\n4\n5\n47\n14.5\n");
    }

    #[test]
    fn section_signals_release_waiters_before_the_tail_and_preserve_locals() {
        let result = run(r#"
int main() {
    parallel {
        delay(a, b) section { print(3); }
        delay(a) section { signal(b) { print(2); } }
        section {
            int local = 4;
            signal(a) { print(1); }
            print(local);
        }
    }
    try {
        parallel {
            section { signal(bad) { throw "failed"; } }
            delay(bad) section { print(99); }
        }
    } catch (e) { print(e); }
    return 0;
}
"#);
        assert_eq!(result.output, "1\n2\n3\n4\nfailed\n");
    }

    #[test]
    fn nested_parallel_regions_keep_outer_captures_and_scopes() {
        let result = run(r#"
int main() {
    int offset = 7;
    stdParallelForRange(1, 3, 1, lambda (int i) {
        print(stdParallelMaxWorkers());
        int total = stdParallelReduceInt(0, 3, 1, lambda (int j) => i + j,
            lambda (int a, int b) => a + b, offset);
        print(total);
        print(i);
    });
    print(offset);
    return 0;
}
"#);
        assert_eq!(result.output, "1\n13\n1\n1\n16\n2\n7\n");
    }

    #[test]
    fn parallel_empty_ranges_do_not_call_their_callbacks() {
        let result = run(r#"
int main() {
    stdParallelForRange(1, 1, 0, lambda (int i) { throw "body"; });
    stdParallelForChunks(2, 1, 1, lambda (int i, int j) { throw "chunk"; });
    print(stdParallelReduceInt(7, 7, 1, lambda (int i) => i,
        lambda (int x, int y) => x + y, 42));
    print(stdParallelReduceDouble(7, 6, 0, lambda (int i) => 1.0 * i,
        lambda (double x, double y) => x * y, 4.5));
    return 0;
}
"#);
        assert_eq!(result.output, "42\n4.5\n");
    }

    #[test]
    fn parallel_chunks_cover_the_signed_range_without_overflow() {
        let result = run(r#"
void bounds(int lo, int hi) { print(lo); print(hi); }
int main() {
    int hi = 9223372036854775807;
    int lo = -9223372036854775807 - 1;
    stdParallelForChunks(lo, hi, hi, bounds);
    stdParallelForRange(hi - 1, hi, 0, lambda (int i) { print(i); });
    return 0;
}
"#);
        let top = i64::MAX;
        let before = top - 1;
        let bottom = i64::MIN;
        assert_eq!(result.output, format!("{bottom}\n-1\n-1\n{before}\n{before}\n{top}\n{before}\n"));
    }

    #[test]
    fn parallel_invalid_grain_is_a_typed_error_even_for_empty_ranges() {
        let unit = parse_unit("int main() { return 0; }");
        let mut vm = Interpreter::new(&unit);
        for (name, grain) in [
            ("stdParallelForRange", -1),
            ("stdParallelForChunks", -1),
            ("stdParallelForChunks", 0),
            ("stdParallelReduceInt", -1),
            ("stdParallelReduceDouble", -1),
        ] {
            let mut args = vec![Value::Int(0), Value::Int(0), Value::Int(grain), Value::Null];
            if name.starts_with("stdParallelReduce") {
                args.extend([Value::Null, Value::Int(0)]);
            }
            assert_eq!(
                vm.call_function(name, args).unwrap_err(),
                RuntimeError::typed("RangeError", "Invalid parallel grain size")
            );
        }
    }

    #[test]
    fn parallel_callbacks_propagate_exceptions_and_stop_the_region() {
        let result = run(r#"
int main() {
    int stop = 2;
    try {
        stdParallelForRange(0, 4, 1, lambda (int i) {
            if (i == stop) { throw "body"; }
            print(i);
        });
    } catch (e) { print(e); }
    try {
        stdParallelReduceInt(0, 4, 0, lambda (int i) {
            if (i == stop) { throw "map"; }
            return i;
        }, lambda (int x, int y) => x + y, 1);
    } catch (e) { print(e); }
    try {
        stdParallelReduceDouble(0, 4, 0, lambda (int i) => 1.0 * i,
            lambda (double x, double y) {
                if (y > 1.0) { throw "combine"; }
                return x + y;
            }, 0.0);
    } catch (e) { print(e); }
    print(stop);
    return 0;
}
"#);
        assert_eq!(result.output, "0\n1\nbody\nmap\ncombine\n2\n");
    }

    mod panum {
        use super::*;

        fn array(values: &[f64], shape: &[i64]) -> Value {
            numeric_array(Rc::new(values.to_vec()), shape.into())
        }

        fn ints(values: &[i64]) -> Value {
            Value::list(values.iter().copied().map(Value::Int).collect())
        }

        fn range_error<T: std::fmt::Debug>(result: Result<T, RuntimeError>) {
            assert!(matches!(
                result.unwrap_err().value,
                Some(Value::TypedException { class, .. }) if class == "RangeError"
            ));
        }

        #[test]
        fn validates_shapes_buffers_and_indices() {
            let unit = parse_unit("int main() { return 0; }");
            let mut vm = Interpreter::new(&unit);
            for shape in [ints(&[-1]), ints(&[i64::MAX]), ints(&[i64::MAX, 4])] {
                range_error(vm.call_array_static("Array__double", "_allocate", &[shape, Value::Null]));
            }
            range_error(vm.call_array_static("Array__double", "_from_buffer", &[ints(&[0]), ints(&[2])]));
            let a = array(&[1., 2.], &[1, 2]);
            for index in [-1, 2, i64::MAX] {
                range_error(vm.call_array_method(&a, "_get_flat", vec![Value::Int(index)]));
                range_error(vm.call_array_method(
                    &a,
                    "_set_flat",
                    vec![Value::Int(index), Value::Double(0.)],
                ));
            }
            for name in ["_raw_add", "_raw_dot", "_blas_matmul"] {
                range_error(vm.call_array_method(&a, name, vec![array(&[1., 2.], &[2])]));
            }
            range_error(vm.call_array_method(&a, "_blas_matmul", vec![a.clone()]));
            range_error(vm.call_array_method(&array(&[1.], &[1]), "_raw_transpose", vec![]));
        }

        #[test]
        fn reshape_detaches_on_write_and_strided_views_obey_bounds() {
            let unit = parse_unit("int main() { return 0; }");
            let mut vm = Interpreter::new(&unit);
            let a = array(&[0., 1., 2., 3., 4., 5.], &[2, 3]);
            let alias = a.clone();
            let view = |shape: &[i64], strides: &[i64], offset| {
                vec![ints(shape), ints(strides), Value::Int(offset)]
            };
            let snapshot = vm
                .call_array_method(&a, "_view", view(&[6], &[], 0))
                .unwrap();
            let copy = vm.call_array_method(&a, "_raw_copy", vec![]).unwrap();
            let storage = |value: &Value| match value {
                Value::Array { data, .. } => data.borrow().clone(),
                _ => panic!("expected an array"),
            };
            assert!(Rc::ptr_eq(&storage(&a), &storage(&snapshot)));
            assert!(!Rc::ptr_eq(&storage(&a), &storage(&copy)));
            let slice = vm
                .call_array_method(&a, "_view", view(&[2, 2], &[3, -1], 2))
                .unwrap();
            assert_eq!(slice, array(&[2., 1., 5., 4.], &[2, 2]));
            for args in [
                view(&[5], &[], 0),
                view(&[6], &[], 1),
                view(&[2], &[1], 5),
                view(&[2], &[-1], 0),
                view(&[2, 3], &[1], 0),
                view(&[3], &[i64::MAX], 0),
            ] {
                range_error(vm.call_array_method(&a, "_view", args));
            }
            vm.call_array_method(&alias, "_set_flat", vec![Value::Int(0), Value::Double(9.)])
                .unwrap();
            assert_eq!(storage(&a)[0], 9.);
            assert_eq!(storage(&snapshot)[0], 0.);
            assert_eq!(storage(&copy)[0], 0.);
            assert!(Rc::ptr_eq(&storage(&alias), &storage(&a)));
        }

        #[test]
        fn bulk_math_preserves_shapes_and_handles_empty_axes() {
            let unit = parse_unit("int main() { return 0; }");
            let mut vm = Interpreter::new(&unit);
            let a = array(&[0.; 6], &[2, 3]);
            vm.call_array_method(&a, "_raw_iota", vec![Value::Double(1.), Value::Double(1.)])
                .unwrap();
            let b = vm.call_array_method(&a, "_raw_transpose", vec![]).unwrap();
            assert_eq!(b, array(&[1., 4., 2., 5., 3., 6.], &[3, 2]));
            assert_eq!(
                vm.call_array_method(&a, "_blas_matmul", vec![b]).unwrap(),
                array(&[14., 32., 32., 77.], &[2, 2])
            );
            assert_eq!(
                vm.call_array_method(&a, "_raw_dot", vec![a.clone()])
                    .unwrap(),
                Value::Double(91.)
            );
            assert_eq!(
                vm.call_array_method(&a, "_raw_variance", vec![Value::Double(3.5)])
                    .unwrap(),
                Value::Double(17.5)
            );
            vm.call_array_method(&a, "_raw_fill", vec![Value::Double(7.)])
                .unwrap();
            assert_eq!(a, array(&[7.; 6], &[2, 3]));
            let empty = array(&[], &[2, 0]);
            let transposed = vm
                .call_array_method(&empty, "_raw_transpose", vec![])
                .unwrap();
            assert_eq!(transposed, array(&[], &[0, 2]));
            assert_eq!(
                vm.call_array_method(&empty, "_blas_matmul", vec![transposed])
                    .unwrap(),
                array(&[0.; 4], &[2, 2])
            );
            for (name, expected) in [
                ("_raw_sum", 0.),
                ("_raw_min", f64::INFINITY),
                ("_raw_max", f64::NEG_INFINITY),
            ] {
                assert_eq!(
                    vm.call_array_method(&empty, name, vec![]).unwrap(),
                    Value::Double(expected)
                );
            }
        }

        #[test]
        fn sum_uses_the_native_block_and_lane_order() {
            let mut values = vec![0.0; 8192 + 3];
            values[0] = 1e16;
            values[1] = 1.0;
            values[8] = -1e16;
            values[8192..].copy_from_slice(&[1e16, -1e16, 2.0]);
            assert_eq!(array_sum(&values, |_, x| x), 3.0);
            assert_eq!(array_sum(&values, |index, _| index as f64), 8195.0 * 4097.0);
        }

        #[test]
        fn callbacks_capture_variables_propagate_errors_and_apply_initial_once() {
            let unit = parse_unit(
                r#"
    double Function(double) factory(double step) { return lambda (double x) => x + step; }
    double plus(double x, double y) { return x + y; }
    double fail(double x) { throw "boom"; }
    int main() { return 0; }
    "#,
            );
            let mut vm = Interpreter::new(&unit);
            let a = array(&[1., 2.], &[2]);
            let callback = vm
                .call_function("factory", vec![Value::Double(5.)])
                .unwrap();
            assert_eq!(
                vm.call_array_method(&a, "_parallel_map", vec![callback])
                    .unwrap(),
                array(&[6., 7.], &[2])
            );
            let error = vm
                .call_array_method(&a, "_parallel_map", vec![Value::Function("fail".into())])
                .unwrap_err();
            assert_eq!(error.value, Some(Value::String("boom".into())));
            for (input, expected) in [(a, 20.), (array(&[], &[0]), 17.)] {
                let args = vec![Value::Function("plus".into()), Value::Double(17.)];
                assert_eq!(
                    vm.call_array_method(&input, "_parallel_reduce", args)
                        .unwrap(),
                    Value::Double(expected)
                );
            }
        }
    }
}
