//! Host toolchain discovery and native linking for `candlec`.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildProfile {
    Debug,
    Release,
}

impl BuildProfile {
    pub const fn directory(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Release => "release",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NativeToolchain {
    pub clang: PathBuf,
    clang_identity: String,
    /// Only development builds need Cargo. An installed SDK uses its own archives.
    pub cargo: Option<PathBuf>,
    pub host: String,
    pub workspace_root: PathBuf,
}

impl NativeToolchain {
    pub fn discover(workspace_root: impl Into<PathBuf>) -> Result<Self, String> {
        let workspace_root = workspace_root.into();
        let (clang, clang_identity) = discover_executable("CANDLE_CLANG", &["clang", "clang.exe"])?;
        let (cargo, _) = discover_executable("CANDLE_CARGO", &["cargo", "cargo.exe"])?;
        let host = rustc_host(&cargo, &workspace_root)?;
        Ok(Self {
            clang,
            clang_identity,
            cargo: Some(cargo),
            host,
            workspace_root,
        })
    }

    pub fn from_sdk(workspace_root: PathBuf, host: &str) -> Result<Self, String> {
        let (clang, clang_identity) = discover_executable("CANDLE_CLANG", &["clang", "clang.exe"])?;
        Ok(Self {
            clang,
            clang_identity,
            cargo: None,
            host: host.to_owned(),
            workspace_root,
        })
    }

    fn library(&self, package: &str, filename: &str) -> Result<PathBuf, String> {
        let Some(cargo) = &self.cargo else {
            let archive = self.workspace_root.join("bin").join(filename);
            return if archive.is_file() {
                Ok(archive)
            } else {
                Err(format!("missing SDK library `{}`; reinstall the matching Candle SDK", archive.display()))
            };
        };
        let mut command = Command::new(cargo);
        command
            .current_dir(&self.workspace_root)
            .args(["build", "-q", "--release", "-p", package]);
        run(&mut command, &format!("{package} build"))?;
        Ok(self.workspace_root.join("target/release").join(filename))
    }

    /// The driver may add an ABI version not shown by clang --version.
    /// Older drivers without this query can still compile target-neutral IR.
    pub fn effective_triple(&self) -> Option<String> {
        let result = Command::new(&self.clang).arg("-print-effective-triple").output().ok()?;
        let triple = std::str::from_utf8(&result.stdout).ok()?.trim();
        (result.status.success() && triple.contains('-')
            && triple.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._+".contains(&b)))
            .then(|| triple.to_owned())
    }

    pub fn compile_llvm(
        &self,
        llvm: &Path,
        object: &Path,
        profile: BuildProfile,
    ) -> Result<(), String> {
        if let Some(parent) = object.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create object directory: {error}"))?;
        }
        let mut command =
            llvm_compile_command(&self.clang, llvm, object, llvm_compile_flags(profile));
        let status = command
            .status()
            .map_err(|error| format!("failed to start LLVM object generation: {error}"))?;
        if status.success() {
            return Ok(());
        }
        let Some(fallback_flags) = llvm_compile_fallback_flags(profile, &self.host) else {
            return Err(format!("LLVM object generation failed with {status}"));
        };
        eprintln!(
            "warning: LLVM object generation failed with {}; retrying with {}",
            status,
            fallback_flags.join(" ")
        );
        let mut fallback = llvm_compile_command(&self.clang, llvm, object, fallback_flags);
        run(&mut fallback, "LLVM object generation fallback")
    }

    /// Builds the Candle runtime static library.
    ///
    /// **Always release, whatever the program's profile.** The runtime is
    /// pre-compiled infrastructure, and its hot paths are the ones every Candle
    /// program executes constantly: field access goes through
    /// `candle_rt_object_get_i64` (a mutex + hash lookup per read), and every
    /// method call does `gc_add_root` / `gc_remove_root` (another two locks and
    /// two linear scans). Built without optimisation those are ~1 µs per field
    /// read — measured on the widget gallery: **75 fps in `--release` vs 30 fps
    /// with a debug runtime**, with the generated code being identical.
    ///
    /// A debug build of a *program* should be debuggable, not 2.5x slower for
    /// reasons that live in a library the author never sees.
    pub fn build_runtime(&self, _profile: BuildProfile) -> Result<PathBuf, String> {
        self.library("candle-runtime", runtime_library_name())
    }

    /// The WebAssembly archive includes the normal runtime and the JIT adapters.
    pub fn build_wasm_runtime(&self) -> Result<PathBuf, String> {
        let archive = if cfg!(windows) { "candle_runtime_wasm.lib" } else { "libcandle_runtime_wasm.a" };
        self.library("candle-runtime-wasm", archive)
    }

    /// Keep probes out of ordinary executables, even when recording and building concurrently.
    pub fn build_profile_runtime(&self, wasm: bool) -> Result<PathBuf, String> {
        let suffix = if wasm { "_wasm" } else { "" };
        let name = if cfg!(windows) { format!("candle_profile{suffix}.lib") }
                   else { format!("libcandle_profile{suffix}.a") };
        let path = self.workspace_root.join("extensions/devtools/bin").join(name);
        if path.is_file() { Ok(path) } else {
            Err(format!("missing {}. Install https://github.com/Spiritst/devtools in extensions/devtools and run its build.ps1",path.display()))
        }
    }

    pub fn link_executable(
        &self,
        object: &Path,
        runtime: &Path,
        output: &Path,
    ) -> Result<(), String> {
        self.link_executable_with(object, runtime, None, output, BuildProfile::Debug)
    }

    /// Links with an optional extra static library (used for the GUI toolkit).
    pub fn link_executable_with(
        &self,
        object: &Path,
        runtime: &Path,
        extra: Option<&Path>,
        output: &Path,
        profile: BuildProfile,
    ) -> Result<(), String> {
        self.link_with_packages(object, runtime, extra, &[], output, profile)
    }

    /// Package companions remain separate archives so the linker can discard
    /// unreferenced members. Only the GUI flag requests the GUI subsystem.
    pub fn link_with_packages(
        &self,
        object: &Path,
        runtime: &Path,
        extra: Option<&Path>,
        packages: &[PathBuf],
        output: &Path,
        _profile: BuildProfile,
    ) -> Result<(), String> {
        if let Some(parent) = output.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("cannot create output directory: {error}"))?;
            }
        }
        let mut command = Command::new(&self.clang);
        command.arg(object).args(packages).arg(runtime);
        if let Some(extra) = extra {
            command.arg(extra);
        }
        add_host_link_args_with(&mut command, &self.host, extra.is_some())?;
        command.arg("-o").arg(output);
        run(&mut command, "native executable link")
    }

    /// Reuse the probe from discovery, including target and installation path.
    pub fn clang_identity(&self) -> &str {
        &self.clang_identity
    }

    pub fn clang_version(&self) -> Result<String, String> {
        Ok(self.clang_identity.lines().next().unwrap_or("unknown").to_owned())
    }
}

fn llvm_compile_flags(profile: BuildProfile) -> &'static [&'static str] {
    match profile {
        // LLVM 18 on Windows can crash in SelectionDAG at -O0 for large,
        // branch-heavy generated functions. -O1 normally provides a smaller
        // cleanup pipeline while retaining debug information through `-g`.
        BuildProfile::Debug => &["-O1", "-g"],
        BuildProfile::Release => &["-O2"],
    }
}

fn llvm_compile_fallback_flags(
    profile: BuildProfile,
    host: &str,
) -> Option<&'static [&'static str]> {
    // LLVM 18.1.8 targeting Windows MSVC can crash in Register Coalescer at
    // -O1 for async exception state machines. The same valid IR compiles at
    // -O2, so keep the normal debug path and retry only for that host family.
    if profile == BuildProfile::Debug && host.contains("windows-msvc") {
        Some(&["-O2", "-g"])
    } else {
        None
    }
}

fn llvm_compile_command(clang: &Path, llvm: &Path, object: &Path, flags: &[&str]) -> Command {
    let mut command = Command::new(clang);
    command
        .arg("-c")
        .arg(llvm)
        .arg("-o")
        .arg(object)
        .args(flags);
    command
}

/// Main-thread stack reserved for native executables.
///
/// Candle programs may recurse deeply -- the bootstrap compiler stages use
/// recursive descent over the AST -- and the platform defaults are too small
/// for that. The interpreter already runs on a 16 MiB stack, so native builds
/// match it to keep both backends failing (or succeeding) at the same depth.
const NATIVE_STACK_SIZE: usize = 16 * 1024 * 1024;

fn add_host_link_args(command: &mut Command, host: &str) -> Result<(), String> {
    add_host_link_args_with(command, host, false)
}

/// `gui` adds the Win32 libraries winit needs (dwmapi, imm32, ole32, ...). They
/// are only linked into programs that actually use Grandeur, so a plain Candle
/// program keeps its link set unchanged.
fn add_host_link_args_with(command: &mut Command, host: &str, gui: bool) -> Result<(), String> {
    if host.contains("windows-msvc") {
        // clang's COFF driver otherwise supplies libcmt automatically.
        // Match the dynamic CRT used by the Rust runtime and TLS C objects.
        command.args(["-nostdlib", "-Xlinker", "/defaultlib:msvcrt", "-Xlinker", "/defaultlib:oldnames"]);
        for library in [
            "kernel32.lib",
            "ntdll.lib",
            "userenv.lib",
            "ws2_32.lib",
            "bcrypt.lib",
            "crypt32.lib",
            "advapi32.lib",
            "dbghelp.lib",
        ] {
            command.args(["-Xlinker", library]);
        }
        if gui {
            // winit's Windows backend: window management, IME, drag & drop,
            // DWM (dark title bar / Mica), COM, raw input, touch.
            // A GUI program must not open a console window: that window
            // steals focus (and, worse, sits on top of the app so synthetic
            // clicks land on it — see the "选择 <exe>" quickedit state).
            // `/ENTRY:mainCRTStartup` keeps `int main()` as the entry point.
            command.args([
                "-Xlinker",
                "/SUBSYSTEM:WINDOWS",
                "-Xlinker",
                "/ENTRY:mainCRTStartup",
            ]);
            for library in [
                "user32.lib",
                "gdi32.lib",
                "shell32.lib",
                "shcore.lib",
                "dwmapi.lib",
                "imm32.lib",
                "ole32.lib",
                "oleaut32.lib",
                "uuid.lib",
                "comctl32.lib",
                "uxtheme.lib",
                "hid.lib",
                "setupapi.lib",
                "winmm.lib",
                "dxgi.lib",
                "d3d12.lib",
                "d3dcompiler.lib",
                // WebView2's loader registers ETW providers (`EventRegister`)
                // and reads the runtime location from the registry.
                "version.lib",
            ] {
                command.args(["-Xlinker", library]);
            }
        }
        // On Windows the main-thread stack is fixed at link time.
        command.args(["-Xlinker", &format!("/STACK:{NATIVE_STACK_SIZE}")]);
    } else if host.contains("linux") {
        command.args(["-ldl", "-lpthread", "-lm"]);
    } else if host.contains("apple-darwin") {
        command.args(["-lpthread"]);
    } else {
        return Err(format!(
            "native linking is not configured for host `{host}`"
        ));
    }
    Ok(())
}

fn runtime_library_name() -> &'static str {
    if cfg!(windows) {
        "candle_runtime.lib"
    } else {
        "libcandle_runtime.a"
    }
}

fn rustc_host(cargo: &Path, cwd: &Path) -> Result<String, String> {
    let rustc = env::var_os("CANDLE_RUSTC")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            cargo
                .parent()
                .map(|parent| parent.join(if cfg!(windows) { "rustc.exe" } else { "rustc" }))
                .filter(|path| path.is_file())
                .unwrap_or_else(|| PathBuf::from("rustc"))
        });
    let output = Command::new(rustc)
        .current_dir(cwd)
        .arg("-vV")
        .output()
        .map_err(|error| format!("failed to query rustc host: {error}"))?;
    if !output.status.success() {
        return Err(format!("rustc host query failed with {}", output.status));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or_else(|| "rustc did not report a host triple".into())
}

/// Finds the first of `candidates` that exists on `PATH` (no error when none
/// do: the resource compiler is optional).
fn which_any(candidates: &[String]) -> Option<PathBuf> {
    for candidate in candidates {
        if let Ok(output) = Command::new("where").arg(candidate).output() {
            if output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout);
                if let Some(first) = stdout.lines().next() {
                    let path = PathBuf::from(first.trim());
                    if path.exists() {
                        return Some(path);
                    }
                }
            }
        }
    }
    None
}

fn discover_executable(variable: &str, candidates: &[&str]) -> Result<(PathBuf, String), String> {
    if let Some(value) = env::var_os(variable) {
        let path = PathBuf::from(value);
        if let Some(identity) = command_identity(&path) {
            return Ok((path, identity));
        }
        return Err(format!(
            "{variable} points to an unusable executable: {}",
            path.display()
        ));
    }
    for candidate in candidates {
        let path = PathBuf::from(candidate);
        if let Some(identity) = command_identity(&path) {
            return Ok((path, identity));
        }
    }
    Err(format!(
        "could not find {}; set {variable}",
        candidates.join(" or ")
    ))
}

fn command_identity(path: &Path) -> Option<String> {
    let output = Command::new(path).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let mut text = output.stdout;
    text.extend_from_slice(&output.stderr);
    Some(String::from_utf8_lossy(&text).into_owned())
}

fn run(command: &mut Command, stage: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|error| format!("failed to start {stage}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{stage} failed with {status}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_directories_are_stable() {
        assert_eq!(BuildProfile::Debug.directory(), "debug");
        assert_eq!(BuildProfile::Release.directory(), "release");
    }

    #[test]
    fn llvm_profiles_use_stable_optimization_levels() {
        assert_eq!(llvm_compile_flags(BuildProfile::Debug), &["-O1", "-g"]);
        assert_eq!(llvm_compile_flags(BuildProfile::Release), &["-O2"]);
        assert_eq!(
            llvm_compile_fallback_flags(BuildProfile::Debug, "x86_64-pc-windows-msvc"),
            Some(&["-O2", "-g"][..])
        );
        assert_eq!(
            llvm_compile_fallback_flags(BuildProfile::Release, "x86_64-pc-windows-msvc"),
            None
        );
        assert_eq!(
            llvm_compile_fallback_flags(BuildProfile::Debug, "x86_64-unknown-linux-gnu"),
            None
        );
        assert_eq!(
            llvm_compile_fallback_flags(BuildProfile::Debug, "aarch64-apple-darwin"),
            None
        );
    }

    #[test]
    fn runtime_name_matches_host_archive_format() {
        if cfg!(windows) {
            assert_eq!(runtime_library_name(), "candle_runtime.lib");
        } else {
            assert_eq!(runtime_library_name(), "libcandle_runtime.a");
        }
    }
}
