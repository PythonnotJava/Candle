//! WebAssembly target selection, compilation and deployment for the Candle CLI.
pub(super) mod compute;
mod packages;
use super::{BuildOptions, BuildProfile, frontend_for_target, lower};
use candle_cir::CirType;
use candle_codegen_wasm::{Target as Output, compile_with_host, uses_workers};
pub(crate) use packages::{Packages, discover};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Native,
    Wasm,
    Web,
}

pub(super) fn build(options: &BuildOptions) -> Result<PathBuf, String> {
    let web = options.target == Target::Web;
    let mut packages = Packages::new();
    let (_, unit) = frontend_for_target(
        &options.input,
        false,
        options.exports.is_empty(),
        web.then_some(&mut packages),
        true,
    )?;
    let module = lower(&unit).map_err(|e| format!("CIR lowering failed: {}", e.message))?;
    let workers = compute::entries(&unit, &module, &options.exports);
    let mut exports = options.exports.clone();
    exports.extend(workers.iter().cloned());
    let live = candle_codegen_wasm::reachable(&module, &exports);
    let host: Vec<_> = module
        .functions
        .iter()
        .filter(|f| f.is_external && live.contains(&f.name) && packages.contains_key(&f.name))
        .collect();
    let has_main = module
        .functions
        .iter()
        .any(|f| f.name == "main" && !f.is_external);
    let count = if web {
        options.threads.unwrap_or_else(|| {
            if uses_workers(&module, &exports) {
                4
            } else {
                1
            }
        })
    } else {
        1
    };
    let target = options.output.clone().unwrap_or_else(|| {
        if web {
            PathBuf::from(if options.profile == BuildProfile::Release {
                "release/web"
            } else {
                "build/web"
            })
        } else {
            Path::new(&options.input).with_extension("wasm")
        }
    });
    if !web && target.extension().is_none_or(|e| e != "wasm") {
        return Err("use -o <file.wasm> for --target wasm".into());
    }
    if web && target.is_file() {
        return Err("use -o <directory> for --target web".into());
    }
    let release = options.profile == BuildProfile::Release;
    let generate = |mode| {
        compile_with_host(&module, &exports, mode, release, &host)
            .map_err(|e| format!("Candle Wasm code generation failed: {e}"))
    };
    if !web {
        let bytes = generate(Output::Standalone)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&target, bytes).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        return Ok(target);
    }
    // Finish both builds before replacing any file from a previous deployment.
    let plain = generate(Output::Browser)?;
    let shared = if count > 1 {
        Some(generate(Output::Shared)?)
    } else {
        None
    };
    let arities: BTreeMap<_, _> = module
        .functions
        .iter()
        .filter(|f| {
            options.exports.contains(&f.name)
                && f.return_type == CirType::Int
                && f.parameters.iter().all(|p| p.ty == CirType::Int)
        })
        .map(|f| (f.name.as_str(), f.parameters.len()))
        .collect();
    let strings: BTreeMap<_, _> = module
        .functions
        .iter()
        .filter(|f| {
            options.exports.contains(&f.name)
                && (f.return_type == CirType::String
                    || f.parameters.iter().any(|p| p.ty == CirType::String))
        })
        .map(|f| {
            (
                f.name.as_str(),
                (
                    f.parameters
                        .iter()
                        .map(|p| p.ty == CirType::String)
                        .collect::<Vec<_>>(),
                    f.return_type == CirType::String,
                ),
            )
        })
        .collect();
    let parallel: Vec<_> = workers
        .iter()
        .filter(|entry| count > 1 && candle_codegen_wasm::worker_uses_threads(&module, entry))
        .collect();
    let html = include_str!("web.html")
        .replace(
            "__HOST_SCRIPT__",
            if host.is_empty() {
                ""
            } else {
                r#"<script src="candle.packages.js"></script>"#
            },
        )
        .replace(
            "__HOST_INIT__",
            if host.is_empty() {
                ""
            } else {
                "Module.candleHost=window.candlePackageFactory(Module);"
            },
        )
        .replace(
            "__PARALLEL_WORKERS__",
            &serde_json::to_string(&parallel).map_err(|e| e.to_string())?,
        )
        .replace(
            "__CANDLE_DEVICES__",
            if candle_codegen_wasm::uses_web_devices(&module, &exports) {
                include_str!("../../../lib/web/devices.js")
            } else {
                ""
            },
        )
        .replace(
            "__CANDLE_WORKERS__",
            &serde_json::to_string(&workers).map_err(|e| e.to_string())?,
        )
        .replace(
            "__CANDLE_POOL__",
            if workers.is_empty() {
                ""
            } else {
                include_str!("../../../lib/web/scheduler.js")
            },
        )
        .replace(
            "__CANDLE_STRINGS__",
            &serde_json::to_string(&strings).map_err(|e| e.to_string())?,
        )
        .replace(
            "__CANDLE_INT_ARITY__",
            &serde_json::to_string(&arities).map_err(|e| e.to_string())?,
        )
        .replace(
            "__CANDLE_HAS_MAIN__",
            if has_main { "true" } else { "false" },
        )
        .replace("__CANDLE_THREADS__", &count.to_string())
        .replace(
            "__CANDLE_EXPORTS__",
            &serde_json::to_string(&options.exports).map_err(|e| e.to_string())?,
        );
    fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    let write = |file: &str, bytes: &[u8]| {
        fs::write(target.join(file), bytes).map_err(|e| format!("cannot write {file}: {e}"))
    };
    if !host.is_empty() {
        write(
            "candle.packages.js",
            packages::script(&packages, &host)?.as_bytes(),
        )?;
    }
    write("main.wasm", &plain)?;
    write(
        "main.js",
        packages::attach(
            candle_codegen_wasm::browser_script(&plain, false, release)?,
            &host,
        )?
        .as_bytes(),
    )?;
    if let Some(bytes) = shared {
        write("main.mt.wasm", &bytes)?;
        write(
            "main.mt.js",
            packages::attach(
                candle_codegen_wasm::browser_script(&bytes, true, release)?,
                &host,
            )?
            .as_bytes(),
        )?;
    }
    if candle_codegen_wasm::uses_compute(&module, &exports) {
        write("compute.js", include_bytes!("../../../lib/web/worker.js"))?;
    }
    write("index.html", html.as_bytes())?;
    Ok(target.join("index.html"))
}
