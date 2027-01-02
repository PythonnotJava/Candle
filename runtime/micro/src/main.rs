//! Standalone Candle Micro front end and platform driver.
#![allow(dead_code)]
#[path = "../../../tools/candle/src/deps.rs"]
mod deps;
#[path = "../../../tools/candle/src/manifest.rs"]
mod manifest;
mod mcp;
#[path = "../../../tools/candle/src/version.rs"]
mod version;
mod fixed {
    include!(concat!(env!("OUT_DIR"), "/fixed.rs"));
}
use candle_diagnostics::Severity;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};
type Result<T> = std::result::Result<T, String>;
fn readable(s: &str) -> String {
    s.replace(r"\\?\", "")
}

fn compile(_root: &Path, args: &[String]) -> Result<()> {
    if args.len() != 6 {
        return Err("internal frontend parameters: file sysroot triple output sdk-version".into());
    }
    let file = PathBuf::from(&args[0])
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let sys = PathBuf::from(&args[1])
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let roots = deps::library_roots(&sys);
    let project = deps::project_root(file.parent().unwrap(), &sys, &roots);
    let mut plan = deps::Plan::new(roots);
    if let Some(spec) = manifest::Metadata::read(&project)? {
        plan.visit(
            &project,
            &spec,
            &semver::Version::parse(&args[4]).map_err(|e| e.to_string())?,
            "embedded",
        )?;
    }
    plan.configure()?;
    let graph = candle_modules::load_with_sdk(&file, &sys)?;
    let diag = |d: &candle_diagnostics::Diagnostic| {
        if let Some(src) = graph.source(d.primary.span.file) {
            let (l, c) = src.line_column(d.primary.span.start).unwrap_or_default();
            eprintln!(
                "{}:{l}:{c}: {:?}[{}] {}",
                readable(src.name()),
                d.severity,
                d.code.unwrap_or(""),
                d.message
            );
        }
    };
    for d in &graph.diagnostics {
        diag(d);
    }
    if !graph.diagnostics.is_empty() {
        return Err("module loading failed".into());
    }
    plan.audit(&graph, &project, &sys.join("lib"), false)?;
    let mut packages = std::collections::BTreeSet::new();
    packages.insert(project.clone());
    for imp in plan.imports(&graph, &project, &sys.join("lib"))? {
        packages.insert(imp.dir);
    }
    let unit = graph.linked_unit()?;
    let mut unit = candle_types::expand_aliases(&unit).map_err(|e| e.message)?;
    let catalog = mcp::attach(&graph, &mut unit, args[5] == "mcp")?;
    let plan = fixed::Plan::new(&graph, &unit, true);
    let unit = plan.specialize(&unit)?;
    let unit = plan.lift(&unit)?;
    let mut unit = plan.specialize(&unit)?;
    plan.lower(&graph, &mut unit)?;
    let mut unit = candle_bind::bind_calls(&unit).map_err(|e| e.message)?;
    let sem = candle_semantic::check_module_and_lower(&mut unit, true);
    for d in &sem.diagnostics {
        diag(d);
    }
    if sem
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error)
    {
        return Err("semantic errors".into());
    }
    let mut module = candle_cir::lower(&unit).map_err(|e| e.message)?;
    candle_cir::prune_native(&mut module);
    let target = if args[2] == "host" {
        None
    } else {
        Some(args[2].as_str())
    };
    let ir = candle_codegen_llvm::emit_native_llvm(&module, "micro", true, None, target)
        .map_err(|e| e.message)?;
    // The desktop entry would otherwise collide with a framework's main.
    let ir = ir.replace("define i32 @main()", "define i32 @candle_micro_entry()");
    if !ir.contains("define i32 @candle_micro_entry()") {
        return Err("No firmware entry point".into());
    }
    fs::write(
        Path::new(&args[3]).with_extension("tools.json"),
        serde_json::to_vec_pretty(&catalog).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    fs::write(&args[3], ir).map_err(|e| e.to_string())?;
    fs::write(
        Path::new(&args[3]).with_extension("packages.json"),
        serde_json::to_vec(&packages).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn run() -> Result<ExitCode> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    // Installed at runtime/micro/bin or SDK/bin, also support cargo run.
    let root = env::var_os("CANDLE_MICRO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            exe.ancestors()
                .skip(2)
                .take(2)
                .flat_map(|base| [base.to_owned(), base.join("runtime/micro")])
                .find(|dir| dir.join("driver.py").is_file() && dir.join("boards").is_dir())
        })
        .ok_or("Candle Micro runtime not found. Set CANDLE_MICRO_HOME to runtime/micro.")?;
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("__emit") {
        compile(&root, &args[1..])?;
        return Ok(ExitCode::SUCCESS);
    }
    let py = root.join(if cfg!(windows) {
        ".local/venv/Scripts/python.exe"
    } else {
        ".local/venv/bin/python"
    });
    let mut cmd = Command::new(if py.is_file() {
        py
    } else {
        PathBuf::from("python")
    });
    let code = cmd
        .arg(root.join("driver.py"))
        .args(args)
        .env("CANDLEM_BIN", exe)
        .env("PYTHONUTF8", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .status()
        .map_err(|e| e.to_string())?;
    Ok(ExitCode::from(code.code().unwrap_or(1) as u8))
}
fn main() -> ExitCode {
    run().unwrap_or_else(|e| {
        eprintln!("candlem: {}", readable(&e));
        ExitCode::FAILURE
    })
}
