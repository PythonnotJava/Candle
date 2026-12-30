mod deps;
mod init;
mod manifest;
mod version;

use deps::Plan;
use manifest::Metadata;
use std::{
    env,
    path::{Path, PathBuf},
    process::{self, Command},
};

type Result<T> = std::result::Result<T, String>;

const USAGE: &str = "Candle project launcher

    candle init  [directory] [--description TEXT] [--dry-run]   Create SKILL.md
    candle deps  [file.candle] [--target native|web|wasm]
    candle check [file.candle] [--mcp]
    candle run   [file.candle] [candlec options] [-- args...]
    candle build [file.candle] [candlec options]
    candle --version

Default entry: main.candle, or metadata.mcp.entry with --mcp.
SKILL.md is optional when only local and SDK modules are used.
Only init creates a manifest. Use candle init --help for options.";

fn sdk_root() -> Result<PathBuf> {
    let root = if let Some(dir) = env::var_os("CANDLE_ROOT") {
        PathBuf::from(dir)
    } else {
        env::current_exe()
            .map_err(|e| e.to_string())?
            .parent()
            .and_then(Path::parent)
            .ok_or("cannot locate SDK")?
            .to_owned()
    };
    if !root.join("lib").is_dir() {
        return Err(format!(
            "cannot find SDK at {}; set CANDLE_ROOT",
            root.display()
        ));
    }
    Ok(root)
}

fn execute() -> Result<i32> {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_default();
    match command.as_str() {
        "init" | "deps" | "check" | "run" | "build" => {}
        "--version" | "-V" | "version" => {
            println!("candle {}", env!("CARGO_PKG_VERSION"));
            return Ok(0);
        }
        "" | "help" | "-h" | "--help" => {
            println!("{USAGE}");
            return Ok(0);
        }
        _ => return Err(USAGE.into()),
    }
    let sdk = sdk_root()?;
    let compiler = sdk
        .join("bin")
        .join(format!("candlec{}", env::consts::EXE_SUFFIX));
    if command == "init" {
        init::run(args, &sdk, &compiler)?;
        return Ok(0);
    }
    let sdk_path = sdk.canonicalize().map_err(|e| e.to_string())?;
    let roots = deps::library_roots(&sdk);
    let mut args: Vec<_> = args.collect();
    let explicit = args.first().is_some_and(|arg| !arg.starts_with('-'));
    let mut entry = if explicit {
        PathBuf::from(args.remove(0))
    } else {
        PathBuf::from("main.candle")
    };
    let parent = if explicit {
        entry
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        Path::new(".")
    };
    let start = parent
        .canonicalize()
        .map_err(|e| format!("{}: {e}", parent.display()))?;
    let root = deps::project_root(&start, &sdk_path, &roots);
    let manifest = Metadata::read(&root)?;
    let stop = args.iter().position(|s| s == "--").unwrap_or(args.len());
    let options = &args[..stop];

    if command == "deps" && !args.is_empty() && !(args.len() == 2 && args[0] == "--target") {
        return Err(USAGE.into());
    }
    let target = if matches!(command.as_str(), "deps" | "build") {
        match options
            .windows(2)
            .rfind(|pair| pair[0] == "--target")
            .map(|pair| pair[1].as_str())
        {
            None | Some("native") => env::consts::OS,
            Some("web") => "web",
            Some("wasm") => "wasm",
            _ => return Err("expected native, web or wasm".into()),
        }
    } else {
        env::consts::OS
    };
    let mut plan = Plan::new(roots);
    if let Some(m) = &manifest {
        let sdk_version = version::compiler_version(&compiler)?;
        plan.visit(&root, m, &sdk_version, target)?;
        if command == "deps" {
            println!("{}  SDK {sdk_version} ({})  {target}", m.package, m.sdk);
        }
        if let Some(mcp) = m
            .mcp
            .as_ref()
            .filter(|_| options.iter().any(|s| s == "--mcp"))
        {
            if !explicit {
                entry = root.join(&mcp.entry);
            }
            if command == "run"
                && !options.iter().any(|s| s == "--transport")
                && entry.canonicalize().ok() == root.join(&mcp.entry).canonicalize().ok()
            {
                if let Some(transport) = &mcp.transport {
                    args.splice(stop..stop, ["--transport".into(), transport.clone()]);
                }
            }
        }
    }
    plan.configure()?;
    let graph = if matches!(target, "web" | "wasm") {
        candle_modules::load_web_with_sdk(&entry, &sdk)
    } else {
        candle_modules::load_with_sdk(&entry, &sdk)
    }.map_err(|e| {
        if manifest.is_none() && e.contains("cannot resolve import") {
            format!("{e}\nFor third-party imports, declare metadata.dependencies in SKILL.md and install the package.")
        } else { e }
    })?;
    plan.audit(&graph, &root, &sdk_path.join("lib"), command == "deps")?;
    if command == "deps" {
        if plan.report.is_empty() {
            println!("No third-party dependencies.");
        }
        for line in plan.report {
            println!("{}", readable(&line));
        }
        return Ok(0);
    }
    drop(graph);
    let status = Command::new(&compiler)
        .arg(command)
        .arg(entry)
        .args(args)
        .env("CANDLE_ROOT", &sdk)
        .status()
        .map_err(|e| format!("{}: {e}", compiler.display()))?;
    Ok(status.code().unwrap_or(1))
}

// Windows canonicalizes local paths with a verbatim prefix, which is
// distracting in diagnostics and awkward when copying a dependency path.
pub fn readable(text: &str) -> String {
    if cfg!(windows) {
        text.replace(r"\\?\UNC\", r"\\").replace(r"\\?\", "")
    } else {
        text.to_owned()
    }
}

fn main() {
    match execute() {
        Ok(code) => process::exit(code),
        Err(error) => {
            eprintln!("candle: {}", readable(&error));
            process::exit(1);
        }
    }
}
