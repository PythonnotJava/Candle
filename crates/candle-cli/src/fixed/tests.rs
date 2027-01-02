use crate::{frontend, frontend_for_target, lower};
use std::fs;

fn with_source<T>(source: &str, test: impl FnOnce(&str) -> T) -> T {
    let file = std::env::temp_dir().join(format!(
        "candle-fixed-{}-{:?}.candle",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::write(&file, source).unwrap();
    let result = test(file.to_str().unwrap());
    fs::remove_file(file).unwrap();
    result
}

#[test]
fn rejects_out_of_range_and_implicit_narrowing() {
    for (statement, error) in [
        ("Int8 a=128;", "outside Int8 range"),
        ("Uint16 a=-1;", "outside Uint16 range"),
        ("Int8 a=-129;", "outside Int8 range"),
        ("int n=127; Int8 a=n;", "narrowing"),
        ("Int16 n=127; Int8 a=n;", "narrowing"),
        ("List<Uint8> values=[-1];", "outside Uint8 range"),
    ] {
        with_source(
            &format!("import typed_data; int main(){{{statement} return 0;}}"),
            |path| {
                let message = frontend(path, false).unwrap_err();
                assert!(message.contains(error), "{statement}: {message}");
            },
        );
    }
}

#[test]
fn ordinary_classes_keep_their_identity() {
    with_source(
        "final class Int8 { int x; Int8(this.x); } int main(){Int8 n=Int8(251);return n.x;}",
        |path| {
            let (_, unit) = frontend(path, false).unwrap();
            lower(&unit).unwrap();
        },
    );
}

#[test]
fn wasm_has_32_bit_pointer_aliases() {
    with_source(
        "import typed_data; int main(){UintPtr n=4294967296; return 0;}",
        |path| {
            if cfg!(target_pointer_width = "64") {
                frontend(path, false).unwrap();
            }
            assert!(frontend_for_target(path, false, true, None, true)
                .unwrap_err()
                .contains("outside Uint32 range"));
        },
    );
}

#[test]
fn native_externals_have_host_widths() {
    with_source("import typed_data; ellipsis Float32 scale(Int8 x, Uint16 y, Float32 z); int main(){ print(scale(1,2,3.0));return 0;}",|path|{
        let (_,unit)=frontend(path,false).unwrap();
        let m=lower(&unit).unwrap();
        let f=m.functions.iter().find(|f|f.name=="scale").unwrap();
        assert_eq!(f.native_abi,[11,1,4,11]);
        let ir=candle_codegen_llvm::emit_llvm(&m,"fixed").unwrap();
        assert!(ir.contains("declare float @scale(i8"));
        assert!(ir.contains("fptrunc double"));
    });
}
