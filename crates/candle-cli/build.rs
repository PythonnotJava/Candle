use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // The installed archives match this compiler's target. Querying rustc on
    // the end user's machine would require a separate Rust installation.
    let target = env::var("TARGET").unwrap();
    println!("cargo:rustc-env=CANDLE_COMPILER_TARGET={target}");
    if !target.ends_with("windows-msvc") {
        return;
    }

    let version = env!("CARGO_PKG_VERSION");
    let numbers = format!(
        "{},{},{},0",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH")
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc = out.join("candlec.rc");
    let res = out.join("candlec.res");
    fs::write(
        &rc,
        format!(
            r#"1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "FileDescription", "Candle compiler"
            VALUE "FileVersion", "{version}"
            VALUE "OriginalFilename", "candlec.exe"
            VALUE "ProductName", "Candle"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
        ),
    )
    .unwrap();
    match Command::new("llvm-rc")
        .arg("/fo")
        .arg(&res)
        .arg(&rc)
        .status()
    {
        Ok(status) if status.success() => {
            println!("cargo:rustc-link-arg-bin=candlec={}", res.display());
        }
        _ => println!("cargo:warning=llvm-rc unavailable, skipping Windows version metadata"),
    }
}
