// Build script for candle crate
// 用于配置链接到 candle-runtime

use std::env;
use std::path::PathBuf;

fn main() {
    // 获取项目根目录
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    let root_dir = PathBuf::from(&manifest_dir).parent().unwrap().to_path_buf();

    // 添加库搜索路径
    let target_dir = root_dir.join("target").join("release");
    println!("cargo:rustc-link-search=native={}", target_dir.display());

    // 链接 candle-runtime 静态库
    println!("cargo:rustc-link-lib=static=candle_runtime");

    // Windows 系统库
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rustc-link-lib=dylib=ws2_32");
        println!("cargo:rustc-link-lib=dylib=ntdll");
        println!("cargo:rustc-link-lib=dylib=userenv");
        println!("cargo:rustc-link-lib=dylib=bcrypt");
    }

    // Linux 系统库
    #[cfg(target_os = "linux")]
    {
        println!("cargo:rustc-link-lib=dylib=pthread");
        println!("cargo:rustc-link-lib=dylib=dl");
        println!("cargo:rustc-link-lib=dylib=m");
    }

    // macOS 系统库
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rustc-link-lib=dylib=System");
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
    }

    // 告诉 cargo 如果运行时库改变则重新构建
    println!("cargo:rerun-if-changed=../target/release/libcandle_runtime.a");
    println!("cargo:rerun-if-changed=../crates/candle-runtime/src");
}
