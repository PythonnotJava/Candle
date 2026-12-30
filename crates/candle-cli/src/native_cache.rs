//! Native object reuse. The cache is optional and project-local, under the
//! ordinary build directory. A hit skips the frontend and Clang, but still
//! links against the runtime, GUI and resources chosen for the current build.
//! As with other intermediate files, do not share a writable build tree with
//! untrusted projects. Checksums detect accidental damage, not hostile writers.

use candle_modules::{ModuleGraph, native_inputs::Snapshot};
use candle_toolchain::{BuildProfile, NativeToolchain};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub(crate) struct Generated {
    pub llvm: String,
    pub wasm: bool,
    pub symbols: Vec<String>,
    /// Successful builds with diagnostics must re-run their checker.
    pub cacheable: bool,
}

pub(crate) struct Object {
    pub link_inputs: Vec<PathBuf>,
    pub path: PathBuf,
    pub wasm: bool,
    pub packages: crate::packages::Sources,
    // Keep the object stable until the caller finishes linking.
    _lease: Lease,
}

#[derive(Serialize, Deserialize)]
struct Record {
    config: String,
    sources: Snapshot,
    ir: String,
    object: String,
    wasm: bool,
    packages: crate::packages::Sources,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn file_digest(path: &Path) -> Option<String> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).ok()?;
        if n == 0 {
            return Some(format!("{:x}", hash.finalize()));
        }
        hash.update(&buffer[..n]);
    }
}

fn trace(status: &str) {
    if env::var_os("CANDLE_TRACE_CACHE").is_some() {
        eprintln!("native cache: {status}");
    }
}

/// An executable may be replaced in place without changing the SDK version.
fn compiler_key() -> Option<String> {
    if [
        "CANDLE_NO_CACHE",
        "CANDLE_DUMP_LINKED",
        "CANDLE_TRACE_PRELUDE",
        "CANDLE_TRACE_VCALL",
    ]
    .iter()
    .any(|key| env::var_os(key).is_some())
    {
        return None;
    }
    file_digest(&env::current_exe().ok()?)
}

/// Store the digest only. Environment values can contain private paths.
fn config_key(
    compiler: &str,
    tools: &NativeToolchain,
    input: &Path,
    ll: &Path,
    profile: BuildProfile,
    serve: bool,
) -> Option<String> {
    let mut hash = Sha256::new();
    let mut add = |s: &[u8]| {
        hash.update((s.len() as u64).to_le_bytes());
        hash.update(s);
    };
    add(compiler.as_bytes());
    add(tools.host.as_bytes());
    add(tools.clang_identity().as_bytes());
    add(profile.directory().as_bytes());
    add(&[u8::from(serve)]);
    for path in [
        input,
        ll,
        &env::current_dir().ok()?,
        &tools.workspace_root,
        &tools.clang,
    ] {
        add(path.as_os_str().as_encoded_bytes());
    }
    for key in [
        "CANDLE_ROOT",
        "CANDLE_LIB",
        "CANDLE_CLANG",
        "PATH",
        "PATHEXT",
        "CCC_OVERRIDE_OPTIONS",
        "CL",
        "_CL_",
        "SDKROOT",
        "SOURCE_DATE_EPOCH",
        "CLANG_CONFIG_FILE_SYSTEM_DIR",
        "CLANG_CONFIG_FILE_USER_DIR",
    ] {
        if let Some(value) = env::var_os(key) {
            add(key.as_bytes());
            add(value.as_encoded_bytes());
        }
    }
    Some(format!("{:x}", hash.finalize()))
}

impl Record {
    fn read(path: &Path, key: &str, ll: &Path, object: &Path) -> Option<Self> {
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        let (checksum, json) = bytes.split_at_checked(32)?;
        if &Sha256::digest(json)[..] != checksum {
            return None;
        }
        let record: Self = serde_json::from_slice(json).ok()?;
        if record.config != key
            || record.object != file_digest(object)?
            || record.ir != file_digest(ll)?
        {
            return None;
        }
        Some(record)
    }

    /// Last step of a successful compile. A missing/partial/stale record or a
    /// damaged IR/object fails validation on the next build, never compilation.
    fn store(&self, path: &Path) -> Option<()> {
        let json = serde_json::to_vec(self).ok()?;
        let mut data = Vec::with_capacity(32 + json.len());
        data.extend_from_slice(&Sha256::digest(&json));
        data.extend_from_slice(&json);
        let tmp = path.with_extension(format!("cache.{}.tmp", std::process::id()));
        let mut file = File::create_new(&tmp).ok()?;
        let written = file.write_all(&data);
        drop(file);
        if written.is_err() || fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(tmp);
            return None;
        }
        Some(())
    }
}

/// Serialize the conventional per-stem artifacts through linking. Concurrent
/// builds with colliding names use private scratch files instead of waiting.
enum Lease {
    #[cfg(windows)]
    Locked { _file: File },
    #[cfg(not(windows))]
    Locked { marker: PathBuf },
    Private {
        dir: PathBuf,
        ir: PathBuf,
        obj: PathBuf,
    },
}

impl Lease {
    fn acquire(ir: &Path, obj: &Path) -> io::Result<Self> {
        let marker = ir.with_extension("native.lock");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // The OS releases the exclusive share when the process exits,
            // including abnormal termination. The empty marker may remain.
            if let Ok(file) = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(&marker)
            {
                return Ok(Self::Locked { _file: file });
            }
        }
        #[cfg(not(windows))]
        if OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
            .is_ok()
        {
            return Ok(Self::Locked { marker });
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = ir.with_extension(format!("scratch-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir)?;
        Ok(Self::Private {
            ir: dir.join(ir.file_name().expect("IR filename")),
            obj: dir.join(obj.file_name().expect("object filename")),
            dir,
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        match self {
            #[cfg(windows)]
            Self::Locked { .. } => {}
            #[cfg(not(windows))]
            Self::Locked { marker } => {
                let _ = fs::remove_file(marker);
            }
            Self::Private { dir, ir, obj } => {
                let _ = fs::remove_file(ir);
                let _ = fs::remove_file(obj);
                let _ = fs::remove_dir(dir);
            }
        }
    }
}

pub(crate) fn compile(
    tools: &NativeToolchain,
    input: &Path,
    ll_path: &Path,
    object_path: &Path,
    profile: BuildProfile,
    serve: bool,
    generate: impl FnOnce(ModuleGraph, bool) -> Result<Generated, String>,
) -> Result<Object, String> {
    let lease = Lease::acquire(ll_path, object_path)
        .map_err(|e| format!("cannot reserve native build files: {e}"))?;
    let (ll, obj, compiler) = match &lease {
        Lease::Locked { .. } => (ll_path, object_path, compiler_key()),
        Lease::Private { ir, obj, .. } => (ir.as_path(), obj.as_path(), None),
    };
    let dir = ll.parent().ok_or("missing IR directory")?;
    let manifest = ll.with_extension("native.cache");
    let sdk = &tools.workspace_root;
    let key = compiler
        .as_deref()
        .and_then(|c| config_key(c, tools, input, ll, profile, serve));
    let previous = key
        .as_deref()
        .and_then(|key| Record::read(&manifest, key, ll, obj));
    if let Some(record) = &previous {
        if record.sources.matches(input, sdk, digest) {
            trace("hit");
            return Ok(Object {
                path: obj.to_path_buf(),
                link_inputs: record.sources.package_link_inputs(sdk),
                packages: record.packages.clone(),
                wasm: record.wasm,
                _lease: lease,
            });
        }
    }

    let graph = match &compiler {
        Some(key) => candle_modules::load_incremental(input, sdk, dir, key)?,
        None => candle_modules::load_with_sdk(input, sdk)?,
    };
    let snapshot = key.as_ref().and_then(|_| Snapshot::capture(&graph, digest));
    let link_inputs = candle_modules::native_inputs::package_link_inputs(
        graph.modules.iter().map(|m| m.path.as_path()), sdk,
    );
    let mut packages = crate::packages::Sources::capture(&graph, sdk);
    let generated = generate(graph, packages.has_externals())?;
    packages.retain(&generated.symbols);
    let ir_hash = digest(generated.llvm.as_bytes());
    // Whitespace, comments, or a changed unreachable routine may leave an
    // identical optimized module. Reuse the object after checking the new IR.
    if previous.as_ref().is_some_and(|record| record.ir == ir_hash) {
        trace("object reused");
    } else {
        trace(if key.is_some() { "miss" } else { "disabled" });
        fs::write(ll, generated.llvm.as_bytes())
            .map_err(|e| format!("cannot write LLVM IR: {e}"))?;
        tools.compile_llvm(ll, obj, profile)?;
    }

    if generated.cacheable {
        if let (Some(config), Some(sources)) = (key, snapshot) {
            if let Some(object) = file_digest(obj) {
                let record = Record {
                    config,
                    sources,
                    ir: ir_hash,
                    object,
                    wasm: generated.wasm,
                    packages: packages.clone(),
                };
                if record.store(&manifest).is_none() {
                    trace("manifest write skipped");
                }
            }
        }
    }
    Ok(Object {
        link_inputs,
        path: obj.to_path_buf(),
        packages,
        wasm: generated.wasm,
        _lease: lease,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contention_uses_private_files_until_link_is_finished() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("native-lease-{}-{stamp}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let ll = root.join("sample.ll");
        let obj = root.join("sample.obj");
        let first = Lease::acquire(&ll, &obj).unwrap();
        assert!(matches!(first, Lease::Locked { .. }));
        let second = Lease::acquire(&ll, &obj).unwrap();
        let dir = match &second {
            Lease::Private { dir, ir, obj } => {
                fs::write(ir, "IR").unwrap();
                fs::write(obj, "obj").unwrap();
                dir.clone()
            }
            _ => panic!("concurrent build reused an occupied location"),
        };
        drop(second);
        assert!(!dir.exists());
        drop(first);
        assert!(matches!(
            Lease::acquire(&ll, &obj).unwrap(),
            Lease::Locked { .. }
        ));
        #[cfg(windows)]
        fs::remove_file(ll.with_extension("native.lock")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
