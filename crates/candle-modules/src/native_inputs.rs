//! Fast validation of a native build's source graph without lexing or parsing.
//!
//! Resolve imports a second time on hits, not just the old list of files. A new
//! sibling, SDK entry point, package or prelude may shadow an unchanged file.

use super::{Files, Loader, ModuleGraph, normalize, prelude_paths, resolve_import};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    entry: usize,
    nodes: Vec<Node>,
}

#[derive(Serialize, Deserialize)]
struct Node {
    path: PathBuf,
    digest: String,
    prelude: bool,
    imports: Vec<(Vec<String>, usize)>,
}

/// Canonical roots in exactly the same priority order as import resolution.
pub fn package_roots(sdk: &Path) -> Vec<PathBuf> {
    Loader::new(Some(sdk), env::var_os("CANDLE_LIB").as_deref())
        .package_roots.iter().filter_map(|p| normalize(p).ok()).collect()
}

/// Resolve an optional package archive from the current import graph. Paths
/// are derived from the selected package root on every link, including hits.
pub fn package_archives<'a>(paths: impl Iterator<Item = &'a Path>, sdk: &Path) -> Vec<PathBuf> {
    let loader = Loader::new(Some(sdk), env::var_os("CANDLE_LIB").as_deref());
    let mut archives = Vec::new();
    for path in paths {
        if !path.ends_with("lib/native.candle") {
            continue;
        }
        let Some(package) = path.parent().and_then(Path::parent) else { continue };
        let Some(root) = package.parent() else { continue };
        if !loader.package_roots.iter().any(|p| normalize(p).is_ok_and(|p| p == root)) {
            continue;
        }
        let Some(name) = package.file_name().and_then(|p| p.to_str()) else { continue };
        let file = if cfg!(windows) { format!("{name}.lib") } else { format!("lib{name}.a") };
        let archive = package.join("bin").join(file);
        if archive.is_file() && !archives.contains(&archive) {
            archives.push(archive);
        }
    }
    archives
}

/// Resolve optional branding alongside the native archives on every link.
/// A package may expose pure Candle modules that never import native.candle.
/// Only a resolved module under an active package root can opt in.
pub fn package_link_inputs<'a>(
    paths: impl Iterator<Item = &'a Path> + Clone,
    sdk: &Path,
) -> Vec<PathBuf> {
    let mut inputs = package_archives(paths.clone(), sdk);
    if cfg!(windows) {
        let loader = Loader::new(Some(sdk), env::var_os("CANDLE_LIB").as_deref());
        let roots: Vec<_> = loader.package_roots.iter().filter_map(|p| normalize(p).ok()).collect();
        if let Some(icon) = package_icon(paths, &roots) {
            inputs.push(icon);
        }
    }
    inputs
}

fn package_icon<'a>(paths: impl Iterator<Item = &'a Path>, roots: &[PathBuf]) -> Option<PathBuf> {
    let mut checked = HashSet::new();
    for path in paths {
        for root in roots {
            let Ok(relative) = path.strip_prefix(root) else { continue };
            let mut parts = relative.iter();
            let Some(name) = parts.next().and_then(|s| s.to_str()) else { continue };
            if parts.next() != Some(std::ffi::OsStr::new("lib")) || parts.next().is_none() {
                continue;
            }
            if checked.insert((root, name)) {
                let icon = root.join(name).join("bin").join(format!("{name}-icon.res"));
                if icon.is_file() {
                    return Some(icon);
                }
            }
        }
    }
    None
}

impl Snapshot {
    /// Only call after verifying the graph against the current resolver.
    pub fn package_archives(&self, sdk: &Path) -> Vec<PathBuf> {
        package_archives(self.nodes.iter().map(|n| n.path.as_path()), sdk)
    }

    /// Resolve resources afresh so replacing an icon does not require recompiling LLVM IR.
    pub fn package_link_inputs(&self, sdk: &Path) -> Vec<PathBuf> {
        package_link_inputs(self.nodes.iter().map(|n| n.path.as_path()), sdk)
    }

    /// Fingerprint the exact bytes the parser saw, not a later reread. Decline
    /// to cache a partially loaded graph or a path JSON cannot represent.
    pub fn capture(graph: &ModuleGraph, digest: fn(&[u8]) -> String) -> Option<Self> {
        let indices: HashMap<_, _> = graph
            .modules
            .iter()
            .enumerate()
            .map(|(i, m)| (&m.id, i))
            .collect();
        let mut nodes = Vec::with_capacity(graph.modules.len());
        for module in &graph.modules {
            module.path.to_str()?;
            if module.dependencies.len() != module.unit.imports.len() {
                return None;
            }
            let mut imports = Vec::with_capacity(module.dependencies.len());
            for (decl, target) in module.unit.imports.iter().zip(&module.dependencies) {
                imports.push((
                    decl.path.iter().map(|part| part.text.clone()).collect(),
                    *indices.get(target)?,
                ));
            }
            nodes.push(Node {
                path: module.path.clone(),
                digest: digest(module.source.text().as_bytes()),
                prelude: module.prelude,
                imports,
            });
        }
        Some(Self {
            entry: *indices.get(graph.entry.as_ref()?)?,
            nodes,
        })
    }

    pub fn matches(&self, entry: &Path, sdk: &Path, digest: fn(&[u8]) -> String) -> bool {
        self.verify(entry, sdk, digest).is_some()
    }

    fn verify(&self, entry: &Path, sdk: &Path, digest: fn(&[u8]) -> String) -> Option<()> {
        let loader = Loader::new(Some(sdk), env::var_os("CANDLE_LIB").as_deref());
        let entry = normalize(entry).ok()?;
        let mut pending = vec![(self.entry, entry.clone())];
        let mut preludes: HashMap<_, _> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.prelude)
            .map(|(i, node)| (&node.path, i))
            .collect();
        for path in prelude_paths(&entry, Some(sdk), Files::default()) {
            pending.push((preludes.remove(&path)?, path));
        }
        if !preludes.is_empty() {
            return None;
        }

        // Traverse only current resolver results. Never open paths supplied
        // solely by the cache. The work list also handles cyclic imports.
        let mut seen = HashSet::new();
        while let Some((index, path)) = pending.pop() {
            let node = self.nodes.get(index)?;
            if node.path != path {
                return None;
            }
            if !seen.insert(index) {
                continue;
            }
            if !path.is_file() || digest(&fs::read(&path).ok()?) != node.digest {
                return None;
            }
            // The fixed-width loader can add storage modules after parsing
            // the entry graph. They have no import edge. Only traverse the
            // two known locations relative to a freshly resolved fixed module.
            // Every source that determined whether to load them is hashed
            // below, so a change to that decision invalidates this snapshot.
            if path.ends_with("lib/typed_data/fixed.candle") {
                let lib = path.parent()?.parent()?;
                for relative in ["typed_data/packed.candle", "panum/packed.candle"] {
                    let candidate = lib.join(relative);
                    if let Some(target) = self.nodes.iter().position(|n| n.path == candidate) {
                        pending.push((target, normalize(&candidate).ok()?));
                    }
                }
            }
            for (parts, target) in &node.imports {
                if parts
                    .iter()
                    .any(|p| p.is_empty() || p.contains(['/', '\\', ':', '.']))
                {
                    return None;
                }
                let file = resolve_import(
                    path.parent()?,
                    parts.iter().map(String::as_str),
                    &loader.package_roots,
                    Some(sdk),
                    loader.files,
                )
                .ok()?;
                pending.push((*target, normalize(&file).ok()?));
            }
        }
        (seen.len() == self.nodes.len()).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_follow_resolved_packages_and_can_change_between_links() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("candle-icons-{}-{stamp}", std::process::id()));
        let package = root.join("motion");
        let icon = package.join("bin/motion-icon.res");
        fs::create_dir_all(icon.parent().unwrap()).unwrap();
        let module = package.join("lib/draw/canvas.candle");
        let roots = std::slice::from_ref(&root);
        let selected = || package_icon(std::iter::once(module.as_path()), roots);
        assert!(selected().is_none());
        fs::write(&icon, b"icon").unwrap();
        assert_eq!(selected().as_deref(), Some(icon.as_path()));
        let sibling = root.join("motion/examples/scene.candle");
        assert!(package_icon(std::iter::once(sibling.as_path()), roots).is_none());
        assert!(package_icon(std::iter::once(module.as_path()), &[]).is_none());
        fs::remove_file(icon).unwrap();
        assert!(selected().is_none());
        fs::remove_dir_all(root).unwrap();
    }

    fn digest(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    #[test]
    fn implicit_storage_is_traversed_and_revalidated() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = env::temp_dir().join(format!("candle-storage-{}-{stamp}", std::process::id()));
        let sdk = dir.join("sdk");
        let typed = sdk.join("lib/typed_data");
        let panum = sdk.join("lib/panum");
        fs::create_dir_all(&typed).unwrap();
        fs::create_dir_all(&panum).unwrap();
        let main = dir.join("main.candle");
        fs::write(&main, "import typed_data.fixed; int main() {return 0;} // Int8 Array").unwrap();
        fs::write(typed.join("fixed.candle"), "class Int8 {}").unwrap();
        let storage = typed.join("packed.candle");
        let array = panum.join("packed.candle");
        fs::write(&storage, "int bits() {return 8;}").unwrap();
        fs::write(&array, "int stride() {return 1;}").unwrap();
        let graph = super::super::load_with_sdk(&main, &sdk).unwrap();
        assert!(graph.diagnostics.is_empty());
        let snapshot = Snapshot::capture(&graph, digest).unwrap();
        assert!(snapshot.matches(&main, &sdk, digest));
        fs::write(&storage, "int bits() {return 4;}").unwrap();
        assert!(!snapshot.matches(&main, &sdk, digest));
        fs::write(&storage, "int bits() {return 8;}").unwrap();
        fs::remove_file(array).unwrap();
        assert!(!snapshot.matches(&main, &sdk, digest));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn content_and_resolution_are_both_inputs() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!("candle-snapshot-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let sdk = dir.join("sdk");
        let package = sdk.join("lib/dep");
        let local = dir.join("dep.candle");
        let main = dir.join("main.candle");
        let part = package.join("part.candle");
        let first = sdk.join("lib").join(super::super::PRELUDE_FILES[0]);
        fs::create_dir_all(&package).unwrap();
        fs::write(&main, "import dep; int main() {return answer();}").unwrap();
        fs::write(
            package.join("dep.candle"),
            "import part; int answer() {return value();}",
        )
        .unwrap();
        fs::write(&part, "int value() {return 1;}").unwrap();
        let graph = super::super::load_with_sdk(&main, &sdk).unwrap();
        assert!(graph.diagnostics.is_empty());
        let snapshot = Snapshot::capture(&graph, digest).unwrap();
        assert!(snapshot.matches(&main, &sdk, digest));
        fs::write(&part, "int value() {return 2;}").unwrap();
        assert!(!snapshot.matches(&main, &sdk, digest));
        fs::write(&part, "int value() {return 1;}").unwrap();
        assert!(snapshot.matches(&main, &sdk, digest));
        fs::write(&local, "int answer() {return 1;}").unwrap();
        assert!(!snapshot.matches(&main, &sdk, digest));
        fs::remove_file(local).unwrap();
        fs::create_dir_all(first.parent().unwrap()).unwrap();
        fs::write(first, "int preludeHelper() {return 9;}").unwrap();
        assert!(!snapshot.matches(&main, &sdk, digest));
        fs::remove_dir_all(dir).unwrap();
    }
}
