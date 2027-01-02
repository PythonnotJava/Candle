use std::{env, fs, path::PathBuf};
fn main() {
    let cli = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../crates/candle-cli/src");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let fixed = cli.join("fixed.rs");
    println!("cargo:rerun-if-changed={}", fixed.display());
    let source = fs::read_to_string(fixed)
        .unwrap()
        .replace("//!", "//")
        .replace(
            "mod walk;",
            &format!("#[path={:?}] mod walk;", cli.join("fixed/walk.rs")),
        );
    fs::write(out.join("fixed.rs"), source).unwrap();

    // The CLI's catalog builder is private. Include its declaration validators
    // and schema builder in this crate, without importing its desktop runtime.
    let mcp = cli.join("mcp.rs");
    println!("cargo:rerun-if-changed={}", mcp.display());
    let sdk = fs::read_to_string(mcp).unwrap();
    let (_, builder) = sdk
        .split_once("struct Builder<'a>")
        .expect("SDK MCP builder changed");
    let (imports, _) = sdk
        .split_once("pub fn prepare(")
        .expect("SDK MCP imports changed");
    let imports = imports.replace("//!", "//").replace(
        "mod codec;",
        &format!("#[path={:?}] mod codec;", cli.join("mcp/codec.rs")),
    );
    fs::write(
        out.join("schema.rs"),
        format!("{imports}\nstruct Builder<'a>{builder}"),
    )
    .unwrap();
}
