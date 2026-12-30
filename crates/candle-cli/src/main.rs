mod ast_dump;
mod cir_dump;
mod devtools;
mod mcp;
mod native_cache;
mod semantic_dump;
mod web;

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use candle_bind::bind_calls;
use candle_cir::{format_module, lower};
use candle_codegen_llvm::{ProbeMode, emit_executable_llvm, emit_llvm};
use candle_diagnostics::Severity;
use candle_generics::monomorphize;
use candle_interpreter::execute_program;
use candle_lambda::lift_lambdas;
use candle_lexer::lex;
use candle_modules::load_with_sdk as load_modules;
use candle_parser::parse;
use candle_semantic::check_module_and_lower;
use candle_source::{FileId, SourceFile};
use candle_toolchain::{BuildProfile, NativeToolchain};
use candle_types::expand_aliases;

/// Prefer the SDK that owns bin/candlec. An unrelated Cargo workspace in
/// the caller's directory must not supply the compiler's runtime.
fn installed_root() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let bin = exe.parent()?;
    let root = bin.parent()?;
    (bin.file_name()? == "bin" && root.join("lib/core/tostring.candle").is_file())
        .then(|| root.to_owned())
}

fn is_workspace_root(directory: &Path) -> bool {
    directory.join("Cargo.toml").is_file()
        && directory.join("crates/candle-runtime/Cargo.toml").is_file()
}

fn workspace_root() -> PathBuf {
    if let Some(root) = env::var_os("CANDLE_ROOT").map(PathBuf::from) {
        if is_workspace_root(&root) {
            return root;
        }
    }
    if let Some(root) = installed_root() {
        return root;
    }
    for start in [env::current_dir(), env::current_exe()].into_iter().flatten() {
        if let Some(root) = start.ancestors().find(|path| is_workspace_root(path)) {
            return root.to_owned();
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn native_toolchain() -> Result<NativeToolchain, String> {
    let root = workspace_root();
    if let Some(sdk) = installed_root() {
        if sdk == root || fs::canonicalize(&sdk).is_ok_and(|path| root.canonicalize().ok() == Some(path)) {
            return NativeToolchain::from_sdk(sdk, env!("CANDLE_COMPILER_TARGET"));
        }
    }
    NativeToolchain::discover(root)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(message) => {
            eprintln!("candlec: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<i32, String> {
    let mut args = env::args_os().skip(1).map(|v| v.to_string_lossy().into_owned());
    let Some(command) = args.next() else {
        print_help();
        return Ok(0);
    };

    match command.as_str() {
        "build" => build_command(args.collect()),
        "profile" => devtools::profile(args.collect()),
        "devtools" => devtools::viewer(args.collect()),
        "run" => run_command(args.collect()),
        "check" => {
            let path = args.next().ok_or("usage: candlec check <file.candle> [--mcp]")?;
            let serve = match args.next().as_deref() {
                None => false,
                Some("--mcp") if args.next().is_none() => true,
                _ => return Err("usage: candlec check <file.candle> [--mcp]".into()),
            };
            frontend(&path, serve)?;
            println!("checked {path} successfully");
            Ok(0)
        }
        "emit" => emit_command(args.collect()),
        // Development aliases retained while scripts migrate to `emit`.
        "lex" | "parse" | "cir" | "llvm" => {
            let path = one_input(args, &format!("candlec {command} <file.candle>"))?;
            let kind = match command.as_str() {
                "lex" => "tokens",
                "parse" => "ast",
                other => other,
            };
            emit(kind, &path)
        }
        "version" | "--version" | "-V" => version_command(args.collect()),
        "help" | "--help" | "-h" => {
            print_help();
            Ok(0)
        }
        _ => Err(format!("unknown command `{command}`; run `candlec help`")),
    }
}

fn build_command(args: Vec<String>) -> Result<i32, String> {
    let options = parse_build_options(&args)?;
    let output = match options.target {
        web::Target::Native => build_native(&options.input, options.output.as_deref(), options.profile, options.mcp, options.renderer, None)?,
        _ => web::build(&options)?,
    };
    println!("built {}", output.display());
    Ok(0)
}

fn run_command(args: Vec<String>) -> Result<i32, String> {
    if args.is_empty() {
        return Err("usage: candlec run <file.candle> [--debug|--release] [--backend native|interpreter] [-- arguments...]".into());
    }
    let input = args[0].clone();
    let mut backend = "native";
    let mut profile = BuildProfile::Debug;
    let mut serve = false;
    let mut renderer = None;
    let mut transport = Vec::new();
    let mut program_args: Vec<String> = Vec::new();
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--mcp" => serve = true,
            "--grandeur" => {
                index += 1;
                renderer = Some(Renderer::parse(args.get(index))?);
            }
            "--debug" => profile = BuildProfile::Debug,
            "--release" => profile = BuildProfile::Release,
            flag @ ("--transport" | "--host" | "--port" | "--timeout") => {
                index += 1;
                transport.push(flag.to_string());
                transport.push(args.get(index).ok_or_else(|| format!("expected value for {flag}"))?.clone());
            }
            "--backend" => {
                index += 1;
                backend = args.get(index).ok_or("expected backend name")?;
            }
            // Everything after `--` is handed to the program as `argv`.
            "--" => {
                program_args.extend(args[index + 1..].iter().cloned());
                break;
            }
            other => return Err(format!("unknown run option `{other}`")),
        }
        index += 1;
    }
    if !transport.is_empty() && !serve {
        return Err("server options require --mcp".into());
    }
    transport.append(&mut program_args);
    let mut program_args = transport;
    if renderer.is_some() && backend != "native" {
        return Err("--grandeur requires --backend native".into());
    }
    if backend == "interpreter" {
        let (_, unit) = frontend(&input, serve)?;
        program_args.insert(0, input);
        let code = execute_program(&unit, &program_args)
            .map_err(|error| format!("runtime error: {error}"))?;
        return Ok(code as i32);
    }
    if backend != "native" {
        return Err(format!("unknown backend `{backend}`"));
    }
    let executable = build_native(&input, None, profile, serve, renderer.unwrap_or_default(), None)?;
    // Windows 的 CreateProcess 不会在「当前目录」里找程序名（只在父进程
    // PATH 里找）。`candlec run hello.candle` 时输出路径是 `hello.exe`（没有
    // 目录分隔符），于是必然报 program not found。把相对路径补成 `./` 前缀，
    // 或者干脆用绝对路径，两边都稳定。
    let executable = if executable.is_relative() && executable.parent()
        .map(|parent| parent.as_os_str().is_empty()).unwrap_or(true)
    {
        std::path::Path::new(".").join(&executable)
    } else {
        executable
    };
    let status = std::process::Command::new(&executable)
        .args(&program_args)
        .status()
        .map_err(|error| format!("failed to run `{}`: {error}", executable.display()))?;
    Ok(status.code().unwrap_or(1))
}

fn emit_command(args: Vec<String>) -> Result<i32, String> {
    if args.len() != 2 {
        return Err(
            "usage: candlec emit <tokens|token-dump|ast|ast-dump|semantic-dump|cir-stable-dump|cir|llvm> <file.candle>".into(),
        );
    }
    emit(&args[0], &args[1])
}

fn emit(kind: &str, path: &str) -> Result<i32, String> {
    // Executable IR must go through the same module/prelude and semantic
    // pipeline as build. The bootstrap dumps below intentionally use one file.
    if matches!(kind, "cir" | "llvm") {
        let (source, unit) = frontend(path, false)?;
        let module = lower(&unit).map_err(|e| format!("CIR lowering failed: {}", e.message))?;
        if kind == "cir" {
            print!("{}", format_module(&module));
        } else {
            let llvm = emit_llvm(&module, source.name())
                .map_err(|e| format!("LLVM code generation failed: {}", e.message))?;
            print!("{llvm}");
        }
        return Ok(0);
    }
    let text =
        fs::read_to_string(path).map_err(|error| format!("cannot read `{path}`: {error}"))?;
    let source = SourceFile::new(FileId(0), path, text);
    let lexed = lex(source.id(), source.text());
    if kind == "tokens" {
        for token in &lexed.tokens {
            let text = source.slice(token.span).unwrap_or("");
            println!(
                "{:?}\t{:?}\t{}",
                token.kind,
                token.span,
                text.escape_debug()
            );
        }
    } else if kind == "token-dump" {
        for token in &lexed.tokens {
            println!(
                "T|{}|{}|{}",
                token.kind as u32, token.span.start, token.span.end
            );
        }
        for diagnostic in &lexed.diagnostics {
            println!(
                "D|{}|{}|{}|{}",
                diagnostic.code.unwrap_or(""),
                diagnostic.primary.span.start,
                diagnostic.primary.span.end,
                if diagnostic.code == Some("L0001") {
                    "unexpected character".to_owned()
                } else {
                    diagnostic.message.replace('\n', "\\n").replace('|', "\\|")
                }
            );
        }
    }
    if kind != "token-dump" {
        print_diagnostics(&source, &lexed.diagnostics);
    }
    if kind == "token-dump" {
        return Ok(0);
    }
    if !lexed.diagnostics.is_empty() {
        return Err(format!(
            "lexing failed with {} error(s)",
            lexed.diagnostics.len()
        ));
    }
    if kind == "tokens" {
        return Ok(0);
    }

    let parsed = parse(source.text(), &lexed.tokens);
    print_diagnostics(&source, &parsed.diagnostics);
    if !parsed.diagnostics.is_empty() {
        return Err(format!(
            "parsing failed with {} error(s)",
            parsed.diagnostics.len()
        ));
    }
    let unit = parsed.unit.expect("successful parsing produces AST");
    if kind == "ast" {
        println!("{unit:#?}");
        return Ok(0);
    }
    if kind == "ast-dump" {
        print!("{}", ast_dump::format(&unit, source.text())?);
        return Ok(0);
    }
    if kind == "semantic-dump" {
        let output = semantic_dump::format(&unit);
        print!("{output}");
        return Ok(if output.lines().any(|line| line.starts_with("D|")) {
            1
        } else {
            0
        });
    }
    if kind == "cir-stable-dump" {
        let output = cir_dump::format(&unit);
        print!("{output}");
        return Ok(if output.lines().any(|line| line.starts_with("D|")) {
            1
        } else {
            0
        });
    }
    Err(format!("unknown emit kind `{kind}`"))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Renderer {
    #[default]
    Auto,
    Cpu,
}

impl Renderer {
    fn parse(value: Option<&String>) -> Result<Self, String> {
        match value.map(String::as_str) {
            Some("auto") => Ok(Self::Auto),
            Some("cpu") => Ok(Self::Cpu),
            _ => Err("expected auto or cpu after --grandeur".into()),
        }
    }

    fn validate(self, module: &candle_cir::Module) -> Result<(), String> {
        if self == Self::Cpu {
            for f in module.functions.iter().filter(|f| f.is_external) {
                if f.name.starts_with("grandeur_mesh_") || f.name.starts_with("grandeur_scene3d")
                    || f.name == "grandeur_background_transparent"
                {
                    return Err(format!("{} needs GPU support; use --grandeur auto", f.name));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
struct BuildOptions {
    renderer: Renderer,
    target: web::Target,
    exports: Vec<String>,
    threads: Option<u32>,
    mcp: bool,
    input: String,
    output: Option<PathBuf>,
    profile: BuildProfile,
}

fn parse_build_options(args: &[String]) -> Result<BuildOptions, String> {
    let input = args
        .first()
        .ok_or("usage: candlec build <file.candle> [-o output] [--target native|wasm|web] [--debug|--release]")?
        .clone();
    let mut output = None;
    let mut target = web::Target::Native;
    let mut exports = Vec::new();
    let mut threads = None;
    let mut mcp = false;
    let mut renderer = None;
    let mut profile = BuildProfile::Debug;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--target" => {
                index += 1;
                target = match args.get(index).map(String::as_str) {
                    Some("native") => web::Target::Native,
                    Some("wasm") => web::Target::Wasm,
                    Some("web") => web::Target::Web,
                    _ => return Err("expected --target native, wasm or web".into()),
                }
            }
            "--export" => {
                index += 1;
                for name in args.get(index).ok_or("expected function name after --export")?.split(',') {
                    if name.is_empty() || exports.iter().any(|e| e == name) {
                        return Err(format!("empty or duplicate export: {name}"));
                    }
                    exports.push(name.to_owned());
                }
            }
            "--threads" => {
                index += 1;
                threads = Some(args.get(index).and_then(|n| n.parse::<u32>().ok())
                    .filter(|n| (1..=32).contains(n)).ok_or("expected --threads 1 through 32")?);
            }
            "-o" | "--output" => {
                index += 1;
                output = Some(PathBuf::from(
                    args.get(index).ok_or("expected path after `-o`")?,
                ));
            }
            "--debug" => profile = BuildProfile::Debug,
            "--mcp" => mcp = true,
            "--grandeur" => {
                index += 1;
                renderer = Some(Renderer::parse(args.get(index))?);
            }
            "--release" => profile = BuildProfile::Release,
            other => return Err(format!("unknown build option `{other}`")),
        }
        index += 1;
    }
    if mcp && target != web::Target::Native {
        return Err("--mcp requires --target native".into());
    }
    if !exports.is_empty() && target == web::Target::Native {
        return Err("--export requires --target wasm or web".into());
    }
    if threads.is_some() && target != web::Target::Web {
        return Err("--threads requires --target web".into());
    }
    if renderer.is_some() && target != web::Target::Native {
        return Err("--grandeur requires --target native".into());
    }
    Ok(BuildOptions {
        renderer: renderer.unwrap_or_default(),
        target,
        exports,
        threads,
        mcp,
        input,
        output,
        profile,
    })
}

fn build_native(
    input: &str,
    output: Option<&Path>,
    profile: BuildProfile,
    serve: bool,
    renderer: Renderer,
    probes: Option<ProbeMode<'_>>,
) -> Result<PathBuf, String> {
    let source_path = Path::new(input);
    let stem = source_path
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or("invalid source file name")?;
    let artifact = if serve { format!("{stem}-mcp") } else { stem.to_owned() };
    let mut build_dir = PathBuf::from("build").join(profile.directory()).join(&artifact);
    match probes {
        Some(ProbeMode::Calls) => build_dir.push("profile-calls"),
        Some(ProbeMode::Timeline) => build_dir.push("profile-timeline"),
        Some(ProbeMode::Focus(pattern)) => {
            use sha2::{Digest, Sha256};
            let key = format!("{:x}", Sha256::digest(pattern.as_bytes()));
            build_dir.push(format!("profile-focus-{}", &key[..24]));
        }
        None => {}
    }
    if renderer == Renderer::Cpu {
        build_dir.push("grandeur-cpu");
    }
    fs::create_dir_all(&build_dir)
        .map_err(|error| format!("cannot create build directory: {error}"))?;
    let ll_path = build_dir.join(format!("{stem}.ll"));
    let object_extension = if cfg!(windows) { "obj" } else { "o" };
    let object_path = build_dir.join(format!("{stem}.{object_extension}"));
    let executable_extension = if cfg!(windows) { "exe" } else { "" };
    let default_output = if executable_extension.is_empty() {
        source_path.with_file_name(&artifact)
    } else {
        source_path.with_file_name(format!("{artifact}.{executable_extension}"))
    };
    let output_path = output.map(Path::to_path_buf).unwrap_or(default_output);
    let toolchain = native_toolchain()?;
    let object = native_cache::compile(
        &toolchain, source_path, &ll_path, &object_path, profile, serve, |graph| {
            let (source, unit, cacheable) = frontend_from_graph(graph, serve, true, None)?;
            let mut module = lower(&unit)
                .map_err(|error| format!("CIR lowering failed: {}", error.message))?;
            // Only prune an executable after all diagnostics are collected.
            // CPU builds also need the live FFI set to validate renderer support.
            if profile == BuildProfile::Release || renderer == Renderer::Cpu {
                candle_cir::prune_native(&mut module);
            }
            renderer.validate(&module)?;
            let llvm = match (probes, profile) {
                (Some(mode), _) => candle_codegen_llvm::emit_profile_llvm(&module, source.name(), mode),
                (None, BuildProfile::Release) => emit_executable_llvm(&module, source.name()),
                (None, BuildProfile::Debug) => emit_llvm(&module, source.name()),
            }.map_err(|error| format!("LLVM code generation failed: {}", error.message))?;
            let wasm = module.functions.iter().any(|f| {
                f.is_external && candle_interpreter::is_wasm_primitive(&f.name)
            });
            Ok(native_cache::Generated {
                llvm, wasm, gui: needs_grandeur(&module),
                audio: needs_audio(&module), cacheable,
            })
        },
    )?;
    let runtime = if probes.is_some() {
        toolchain.build_profile_runtime(object.wasm)?
    } else if object.wasm {
        toolchain.build_wasm_runtime()?
    } else {
        toolchain.build_program_runtime(profile, object.audio)?
    };
    let gui = if object.gui {
        Some(match renderer {
            Renderer::Auto => toolchain.build_grandeur(profile)?,
            Renderer::Cpu => toolchain.build_grandeur_cpu()?,
        })
    } else {
        None
    };
    toolchain.link_with_packages(
        &object.path, &runtime, gui.as_deref(), &object.link_inputs, &output_path, profile,
    )?;
    Ok(output_path)
}

/// Grandeur's waveform bridge also needs the codec backend even when a
/// program has no direct import of the `cmedia` package.
fn needs_audio(module: &candle_cir::Module) -> bool {
    module.functions.iter().any(|f| {
        f.is_external && (f.name.starts_with("audio_") || f.name == "grandeur_audio_waveform")
    })
}

fn needs_grandeur(module: &candle_cir::Module) -> bool {
    // Searching the rendered LLVM text also matched paths, string literals
    // and ordinary function names, silently switching console programs to
    // the Windows GUI subsystem. Inspect the actual native declarations.
    module.functions.iter().any(|function| {
        function.is_external && function.name.starts_with("grandeur_")
    })
}

fn frontend(path: &str, serve: bool) -> Result<(SourceFile, candle_ast::CompilationUnit), String> {
    frontend_for_target(path, serve, true, None)
}

fn frontend_for_target(
    path: &str,
    serve: bool,
    executable: bool,
    packages: Option<&mut web::Packages>,
) -> Result<(SourceFile, candle_ast::CompilationUnit), String> {
    let graph = if packages.is_some() {
        candle_modules::load_web_with_sdk(path, &workspace_root())?
    } else {
        load_modules(path, &workspace_root())?
    };
    let (source, unit, _) = frontend_from_graph(graph, serve, executable, packages)?;
    Ok((source, unit))
}

fn frontend_from_graph(
    graph: candle_modules::ModuleGraph,
    serve: bool,
    executable: bool,
    packages: Option<&mut web::Packages>,
) -> Result<(SourceFile, candle_ast::CompilationUnit, bool), String> {
    for diagnostic in &graph.diagnostics {
        if let Some(source) = graph.source(diagnostic.primary.span.file) {
            print_diagnostics(source, std::slice::from_ref(diagnostic));
        }
    }
    if !graph.diagnostics.is_empty() {
        return Err("stopped after module loading errors".into());
    }
    if let Some(packages) = packages {
        web::discover(&graph, packages)?;
    }
    let unit = graph.linked_unit()?;
    let mut unit = expand_aliases(&unit)
        .map_err(|error| format!("type alias expansion failed: {}", error.message))?;
    let web_adapter = web::compute::prepare(&graph, &mut unit)?;
    let generated = mcp::prepare(&graph, &mut unit, serve)?;
    let unit = monomorphize(&unit)
        .map_err(|error| format!("generic monomorphization failed: {}", error.message))?;
    let unit =
        lift_lambdas(&unit).map_err(|error| format!("Lambda lifting failed: {}", error.message))?;
    let unit = monomorphize(&unit).map_err(|error| {
        format!(
            "post-Lambda generic monomorphization failed: {}",
            error.message
        )
    })?;
    let mut unit =
        bind_calls(&unit).map_err(|error| format!("call binding failed: {}", error.message))?;
    let semantic = check_module_and_lower(&mut unit, executable);
    for diagnostic in &semantic.diagnostics {
        if let Some(source) = graph.source(diagnostic.primary.span.file)
            .or_else(|| web_adapter.as_ref().filter(|s| s.id() == diagnostic.primary.span.file))
            .or_else(|| generated.as_ref().filter(|s| s.id() == diagnostic.primary.span.file)) {
            print_diagnostics(source, std::slice::from_ref(diagnostic));
        }
    }
    if semantic
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return Err("stopped after semantic errors".into());
    }
    let entry = graph
        .entry
        .as_ref()
        .and_then(|id| graph.modules.iter().find(|module| &module.id == id))
        .ok_or("entry module missing")?;
    Ok((entry.source.clone(), unit, semantic.diagnostics.is_empty()))
}

fn version_command(args: Vec<String>) -> Result<i32, String> {
    if args.is_empty() {
        println!("candlec {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    if args == ["--verbose"] {
        let toolchain = native_toolchain()?;
        println!("candlec {}", env!("CARGO_PKG_VERSION"));
        println!("host: {}", toolchain.host);
        println!("SDK: {}", toolchain.workspace_root.display());
        println!("runtime: {}", if toolchain.cargo.is_none() { "prebuilt" } else { "source" });
        println!("{}", toolchain.clang_version()?);
        println!("runtime ABI: 1");
        println!("CIR: 1");
        return Ok(0);
    }
    Err("usage: candlec version [--verbose]".into())
}

fn one_input(mut args: impl Iterator<Item = String>, usage: &str) -> Result<String, String> {
    let path = args.next().ok_or_else(|| usage.to_owned())?;
    if args.next().is_some() {
        return Err(usage.into());
    }
    Ok(path)
}

fn print_diagnostics(source: &SourceFile, diagnostics: &[candle_diagnostics::Diagnostic]) {
    for diagnostic in diagnostics {
        let (line, column) = source
            .line_column(diagnostic.primary.span.start)
            .unwrap_or((0, 0));
        let severity = match diagnostic.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        };
        eprintln!(
            "{}:{}:{}: {}[{}]: {}",
            source.name(),
            line,
            column,
            severity,
            diagnostic.code.unwrap_or("unknown"),
            diagnostic.message
        );
    }
}

fn print_help() {
    println!(
        "Candle compiler {}\n\nUSAGE:\n    candlec <COMMAND>\n\nCOMMANDS:\n    build <file> [options]       Build a native program, Wasm module or website\n    run <file> [options]         Run with native or interpreter backend\n    profile <file> [options]     Record an instrumented native Release run\n    devtools [file]              Open a .ctrace, .exe or .dll in the viewer\n    check <file> [--mcp]         Resolve names and check types\n    emit <kind> <file>           Emit tokens, stable AST dump, AST, CIR, or LLVM IR\n    version [--verbose]          Print compiler/toolchain version\n    help                         Print this help\n\nRUN OPTIONS:\n    --backend native|interpreter Select execution backend (default native)\n    -- [arguments...]            Pass remaining arguments to the program\n\nBUILD OPTIONS:\n    -o, --output <path>          Output file or web directory\n    --target native|wasm|web     Compilation target (default native)\n    --export name[,name...]      Export scalar and String functions to Wasm\n    --threads N                  Web parallelism, 1 to 32 including main thread\n    --grandeur auto|cpu          Native renderer for build/run (cpu requires Windows 2D)\n    --debug                      Debug build or run (default)\n    --release                    Optimized build or run\n\nPROFILE OPTIONS:\n    -o file.ctrace               Output (default build/devtools/<name>.ctrace)\n    --open                       Open recording in DevTools after exit\n    --timeline                   Skip function and frame timing probes\n    --focus pattern[,pattern]    Time matching Candle functions only\n    --events N                   Timeline capacity, 64..100000 (default 24000)\n    --grandeur auto|cpu          Choose native renderer\n    -- [arguments...]            Pass remaining arguments to the program\n\nMCP TOOLS (2026-07-28):\n    --mcp                        Generate a server entry point for run/build/check\n    --transport stdio|http       Runtime transport (default stdio)\n    --host IP --port N           HTTP POST /mcp (default 127.0.0.1:8080)\n    --timeout MS                 Default tool timeout (30000 ms)", env!("CARGO_PKG_VERSION")
    );
}

#[cfg(test)]
mod native_link_tests {
    use super::*;
    use candle_cir::{CirType, Function, Module};

    #[test]
    fn grandeur_requires_a_native_symbol_with_the_toolkit_prefix() {
        let mut module = Module {
            types: vec![], statics: vec![], static_initializers: vec![],
            functions: vec![Function {
                name: "grandeur_example".into(),
                is_external: false,
                return_type: CirType::Void,
                async_resume: false, generator_resume: false, generator_close: false,
                generator_dispatch: vec![], generator_reference_mask: 0,
                parameters: vec![], locals: vec![], value_types: vec![], blocks: vec![],
            }],
        };
        assert!(!needs_grandeur(&module));
        module.functions[0].is_external = true;
        module.functions[0].name = "not_grandeur_background".into();
        assert!(!needs_grandeur(&module));
        module.functions[0].name = "grandeur_background".into();
        assert!(needs_grandeur(&module));
        assert!(!needs_audio(&module));
        for name in ["grandeur_audio_waveform", "audio_probe_json", "audio_convert_json"] {
            module.functions[0].name = name.into();
            assert!(needs_audio(&module));
            module.functions[0].is_external = false;
            assert!(!needs_audio(&module));
            module.functions[0].is_external = true;
        }
    }
}
