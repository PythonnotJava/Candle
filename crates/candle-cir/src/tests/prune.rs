use super::*;

fn survivors(source: &str) -> Module {
    let mut module = lower_source(source);
    prune_native(&mut module);
    // The second run must preserve traversal order, sparse type IDs and edges.
    let once = format!("{module:?}");
    prune_native(&mut module);
    assert_eq!(once, format!("{module:?}"));
    module
}

fn names(module: &Module) -> Vec<&str> {
    module.functions.iter().map(|f| f.name.as_str()).collect()
}

#[test]
fn keeps_runtime_metadata_for_caught_types_and_allocations() {
    let module = survivors(
        r#"
class Problem inherit Exception {
    Problem(String message) : super(message);
}
class Unrelated {}
int main() {
    List<int> list = [1, 2, 3];
    try { throw Problem("boom"); }
    catch (Problem error) { return list[0]; }
    return 1;
}
"#,
    );
    let ops = module
        .functions
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions);
    let mut caught = false;
    let mut list = false;
    for op in ops {
        match op {
            Instruction::ExceptionMatches { expected_type, .. } => {
                assert!(
                    module
                        .types
                        .iter()
                        .any(|t| t.id == *expected_type && t.name == "Problem")
                );
                caught = true;
            }
            Instruction::ListNew { type_id, .. } => {
                assert!(module.types.iter().any(|t| t.id == *type_id));
                list = true;
            }
            _ => {}
        }
    }
    assert!(caught && list);
    assert!(!module.types.iter().any(|t| t.name == "Unrelated"));
}

#[test]
fn reachable_functions_externals_and_cycles() {
    let module = survivors(
        r#"
ellipsis int grandeur_unused();
ellipsis int nativeCallback(int Function(int) fn);
int forgotten() { return deadCycle(); }
int deadCycle() { return forgotten() + grandeur_unused(); }
int recurse(int n) { if (n == 0) { return 5; } return recurse(n-1); }
int passThrough(int n) { return recurse(n); }
int main() { return nativeCallback(passThrough); }
"#,
    );
    assert_eq!(
        names(&module),
        ["nativeCallback", "recurse", "passThrough", "main"]
    );
    assert!(module.functions[0].is_external);
}

#[test]
fn ordered_startup_keeps_effects_and_read_constants() {
    let module = survivors(
        r#"
int observe(int n) { print(n); return n; }
class Config {
    static int level = 2;
    static int dead = 12;
    static int first = observe(Config.level);
    static int last = observe(3);
}
int main() { return 0; }
"#,
    );
    assert_eq!(
        module
            .statics
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Config__static__level",
            "Config__static__first",
            "Config__static__last"
        ]
    );
    assert_eq!(
        module
            .static_initializers
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Config__static__level",
            "Config__static__first",
            "Config__static__last"
        ]
    );
    assert!(names(&module).contains(&"observe"));
    assert!(!names(&module).contains(&"Config__init__dead"));
    for init in &module.static_initializers {
        assert!(names(&module).contains(&init.function.as_str()));
    }
}

#[test]
fn keeps_dispatch_targets_and_parent_chains_without_renumbering() {
    let mut module = lower_source(
        r#"
class Dead { int number() => 0; }
class Root {}
class Base inherit Root { int number() => 1; int unused() => 3; }
class Leaf inherit Base { @override int number() => 2; }
int read(Base b) { return b.number(); }
int main() { return read(Leaf()); }
"#,
    );
    let ids = |m: &Module| {
        m.types
            .iter()
            .filter(|t| matches!(t.name.as_str(), "Leaf" | "Base" | "Root"))
            .map(|t| (t.id, t.parent_id))
            .collect::<Vec<_>>()
    };
    let original = ids(&module);
    assert_eq!(original.len(), 3);
    assert!(module.types.iter().any(|t| t.name == "Dead"));
    prune_native(&mut module);
    assert_eq!(original, ids(&module));
    assert!(!module.types.iter().any(|t| t.name == "Dead"));
    assert!(module.types.iter().any(|t| t.name == "HttpException"));
    assert!(names(&module).contains(&"Base__number"));
    assert!(names(&module).contains(&"Leaf__number"));
    assert!(!names(&module).contains(&"Base__unused"));
    assert!(!names(&module).contains(&"Dead__number"));
}

#[test]
fn retains_lifted_tasks_closures_and_dependencies() {
    let module = survivors(
        r#"
int helper(int n) { return n+1; }
void work(int n) {
    int Function(int) fn = lambda(int i) { int value = helper(n+i); return value; };
    print(fn(n));
}
int main() {
    parallel { section { work(1); } section { work(2); } }
    parallel for (int i = 0; i < 8; i++) { work(i); }
    return 0;
}
"#,
    );
    let names = names(&module);
    assert_eq!(
        names
            .iter()
            .filter(|n| n.starts_with("__parallel_task_"))
            .count(),
        2
    );
    assert!(names.iter().any(|n| n.starts_with("__parallel_for_task_")));
    assert!(names.iter().any(|n| n.starts_with("__candle_lambda_")));
    assert!(names.contains(&"helper"));
    assert!(names.contains(&"work"));
}

#[test]
fn retains_async_resume_and_both_generator_entry_points() {
    let module = survivors(
        r#"
Future<int> ignored() async { return 0; }
Future<int> next() async { return 11; }
Iterable<int> source() sync* { yield 22; }
Stream<int> events() async* { yield await next(); }
Future<int> main() async {
    int total = 0;
    for (int n in source()) { total += n; }
    await for (int n in events()) { total += n; }
    return total;
}
"#,
    );
    let names = names(&module);
    for expected in [
        "main",
        "main__resume",
        "next",
        "next__resume",
        "source",
        "source__move_next",
        "source__close",
        "events",
        "events__stream_resume",
        "events__stream_close",
    ] {
        assert!(names.contains(&expected), "{expected} absent in {names:?}");
    }
    assert!(!names.iter().any(|name| name.starts_with("ignored")));
}
