//! Host toolchain discovery and native linking for `candlec`.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output},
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
    pub cargo: PathBuf,
    pub host: String,
    pub workspace_root: PathBuf,
}

impl NativeToolchain {
    pub fn discover(workspace_root: impl Into<PathBuf>) -> Result<Self, String> {
        let workspace_root = workspace_root.into();
        let clang = discover_executable("CANDLE_CLANG", &["clang", "clang.exe"])?;
        let cargo = discover_executable("CANDLE_CARGO", &["cargo", "cargo.exe"])?;
        let host = rustc_host(&cargo, &workspace_root)?;
        Ok(Self {
            clang,
            cargo,
            host,
            workspace_root,
        })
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

    pub fn build_runtime(&self, profile: BuildProfile) -> Result<PathBuf, String> {
        let mut command = Command::new(&self.cargo);
        command
            .current_dir(&self.workspace_root)
            .args(["build", "-q", "-p", "candle-runtime"]);
        if profile == BuildProfile::Release {
            command.arg("--release");
        }
        run(&mut command, "Candle runtime build")?;
        Ok(self
            .workspace_root
            .join("target")
            .join(profile.directory())
            .join(runtime_library_name()))
    }

    pub fn link_executable(
        &self,
        object: &Path,
        runtime: &Path,
        output: &Path,
    ) -> Result<(), String> {
        if let Some(parent) = output.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("cannot create output directory: {error}"))?;
            }
        }
        let mut command = Command::new(&self.clang);
        command.arg(object).arg(runtime);
        add_host_link_args(&mut command, &self.host)?;
        command.arg("-o").arg(output);
        run(&mut command, "native executable link")
    }

    pub fn clang_version(&self) -> Result<String, String> {
        let output = Command::new(&self.clang)
            .arg("--version")
            .output()
            .map_err(|error| format!("failed to run `{}`: {error}", self.clang.display()))?;
        if !output.status.success() {
            return Err(format!("clang version query failed with {}", output.status));
        }
        Ok(first_line(&output))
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
    if host.contains("windows-msvc") {
        for library in [
            "kernel32.lib",
            "ntdll.lib",
            "userenv.lib",
            "ws2_32.lib",
            "dbghelp.lib",
        ] {
            command.args(["-Xlinker", library]);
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

fn discover_executable(variable: &str, candidates: &[&str]) -> Result<PathBuf, String> {
    if let Some(value) = env::var_os(variable) {
        let path = PathBuf::from(value);
        if command_works(&path) {
            return Ok(path);
        }
        return Err(format!(
            "{variable} points to an unusable executable: {}",
            path.display()
        ));
    }
    for candidate in candidates {
        let path = PathBuf::from(candidate);
        if command_works(&path) {
            return Ok(path);
        }
    }
    Err(format!(
        "could not find {}; set {variable}",
        candidates.join(" or ")
    ))
}

fn command_works(path: &Path) -> bool {
    Command::new(path)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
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

fn first_line(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    stdout
        .lines()
        .chain(stderr.lines())
        .next()
        .unwrap_or("unknown")
        .to_owned()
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
