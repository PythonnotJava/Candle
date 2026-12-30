//! Native symbols come from the resolved source graph. Re-read the selected
//! package descriptors on every link so a cache hit cannot freeze a backend.
use super::Renderer;
use candle_ast::Declaration;
use candle_modules::{ModuleGraph, native_inputs::package_roots};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Sources(BTreeMap<PathBuf, Vec<String>>);

#[derive(Default)]
pub(crate) struct Plan {
    pub gui: Option<PathBuf>,
    pub inputs: Vec<PathBuf>,
    pub plugins: BTreeMap<String, PathBuf>,
}
#[derive(Deserialize, Default)]
struct Header {
    #[serde(default)]
    metadata: Metadata,
}
#[derive(Deserialize, Default)]
struct Metadata {
    #[serde(default)]
    native: BTreeMap<String, Entry>,
    #[serde(default, rename = "native-providers")]
    providers: BTreeMap<String, String>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Archive(String),
    Variants(BTreeMap<String, String>),
}

fn metadata(root: &Path) -> Result<Metadata, String> {
    let file = root.join("SKILL.md");
    if !file.is_file() {
        return Ok(Metadata::default());
    }
    let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return Ok(Metadata::default());
    }
    let mut yaml = String::new();
    for line in lines {
        if line.trim_end() == "---" {
            return serde_yaml_ng::from_str::<Header>(&yaml)
                .map(|h| h.metadata)
                .map_err(|e| format!("{}: {e}", file.display()));
        }
        yaml.push_str(line);
        yaml.push('\n');
    }
    Err(format!("{}: unclosed YAML frontmatter", file.display()))
}
fn member(root: &Path, relative: &str, ext: &str, required: bool) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    if path
        .components()
        .any(|p| !matches!(p, Component::Normal(_)))
        || path.extension().and_then(|e| e.to_str()) != Some(ext)
    {
        return Err(format!("invalid native package path: {relative}"));
    }
    let file = root.join(path);
    if file.is_file() {
        let resolved = file.canonicalize().map_err(|e| e.to_string())?;
        if !resolved.starts_with(root) {
            return Err(format!("native file escapes package: {}", file.display()));
        }
        return Ok(resolved);
    }
    if required {
        return Err(format!(
            "missing {}. Run {} first.",
            file.display(),
            root.join("build.ps1").display()
        ));
    }
    Ok(file)
}
fn variant(name: &str, renderer: Renderer) -> Result<&'static str, String> {
    match name {
        "grandeur" if renderer == Renderer::Cpu => Ok("cpu"),
        "cmedia" => match std::env::var("CANDLE_AUDIO_BACKEND")
            .unwrap_or_default()
            .as_str()
        {
            "" | "auto" => Ok("default"),
            "portable" => Ok("portable"),
            "system" => Ok("system"),
            _ => Err("CANDLE_AUDIO_BACKEND must be auto, portable or system".into()),
        },
        _ => Ok("default"),
    }
}
impl Sources {
    pub fn capture(graph: &ModuleGraph, sdk: &Path) -> Self {
        let roots = package_roots(sdk);
        let mut sources = Self::default();
        for m in &graph.modules {
            for root in &roots {
                let Ok(rel) = m.path.strip_prefix(root) else {
                    continue;
                };
                let mut parts = rel.iter();
                let Some(pkg) = parts.next() else { continue };
                if parts.next() != Some(std::ffi::OsStr::new("lib")) {
                    continue;
                }
                let names = sources.0.entry(root.join(pkg)).or_default();
                for decl in &m.unit.declarations {
                    if let Declaration::Function(f) = decl {
                        if f.is_external {
                            names.push(f.name.text.clone());
                        }
                    }
                }
                break;
            }
        }
        sources
    }
    pub fn has_externals(&self) -> bool {
        self.0.values().any(|names| !names.is_empty())
    }

    pub fn retain(&mut self, symbols: &[String]) {
        let names: BTreeSet<_> = symbols.iter().collect();
        for entries in self.0.values_mut() {
            entries.retain(|s| names.contains(s));
        }
    }
    pub fn resolve(
        &self,
        sdk: &Path,
        renderer: Renderer,
        interpreter: bool,
        mut inputs: Vec<PathBuf>,
    ) -> Result<Plan, String> {
        let roots = package_roots(sdk);
        let mut plan = Plan::default();
        let mut groups: BTreeMap<PathBuf, Vec<&String>> = BTreeMap::new();
        for (root, names) in &self.0 {
            if !roots.iter().any(|r| root.parent() == Some(r.as_path())) {
                return Err("native package root changed".into());
            }
            let meta = metadata(root)?;
            // A variant table supersedes conventional lib/native.candle discovery,
            // including when all calls to that package were pruned.
            if meta
                .native
                .values()
                .any(|e| matches!(e, Entry::Variants(_)))
            {
                inputs.retain(|file| !file.starts_with(root));
            }
            for symbol in names {
                let selected = if let Some(provider) = meta.providers.get(symbol) {
                    if provider.is_empty()
                        || !provider
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    {
                        return Err(format!("invalid provider: {provider}"));
                    }
                    let found = roots
                        .iter()
                        .map(|r| r.join(provider))
                        .find(|p| p.join("SKILL.md").is_file());
                    match found {
                        Some(path) => path,
                        None if interpreter => {
                            // A missing optional provider is an error only if the
                            // interpreter actually reaches this function.
                            plan.plugins.insert(symbol.clone(), PathBuf::new());
                            continue;
                        }
                        None => {
                            return Err(format!(
                                "{symbol} requires package {provider} in CANDLE_LIB or SDK/pkgs"
                            ));
                        }
                    }
                } else {
                    root.clone()
                };
                groups.entry(selected).or_default().push(symbol);
            }
        }
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            s => s,
        };
        let platform = format!("{}-{arch}", std::env::consts::OS);
        for (root, names) in groups {
            let name = root.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let mut meta = metadata(&root)?;
            let Some(entry) = meta.native.remove(&platform) else {
                if name == "grandeur" && !interpreter {
                    return Err(format!("Missing native.{platform} in Grandeur's SKILL.md. Install the matching package and run build.ps1."));
                }
                continue;
            };
            let options = match entry {
                Entry::Archive(file) => BTreeMap::from([("default".into(), file)]),
                Entry::Variants(map) => map,
            };
            let key = variant(name, renderer)?;
            if interpreter {
                let key = if key == "default" {
                    "interpreter".into()
                } else {
                    format!("{key}-interpreter")
                };
                if let Some(file) = options.get(&key) {
                    let path = member(&root, file, std::env::consts::DLL_EXTENSION, false)?;
                    for symbol in names {
                        plan.plugins.insert(symbol.clone(), path.clone());
                    }
                }
                continue;
            }
            let file = options
                .get(key)
                .ok_or_else(|| format!("{name} has no native.{platform}.{key}"))?;
            let path = member(&root, file, if cfg!(windows) { "lib" } else { "a" }, true)?;
            if name == "grandeur" {
                plan.gui = Some(path);
            } else if !inputs.contains(&path) {
                inputs.push(path);
            }
            if let Some(icon) = options.get("resource") {
                if !inputs
                    .iter()
                    .any(|p| p.extension().is_some_and(|ext| ext == "res"))
                {
                    inputs.push(member(&root, icon, "res", true)?);
                }
            }
        }
        plan.inputs = inputs;
        Ok(plan)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_malformed_members() {
        for path in [
            "../bad.dll",
            "bin/../../bad.dll",
            "/bad.dll",
            "bin/bad.lib",
            "",
        ] {
            assert!(member(Path::new("pkg"), path, "dll", false).is_err());
        }
    }
    #[test]
    fn symbol_filter_removes_dead_calls() {
        let mut s = Sources(BTreeMap::from([(
            "sample".into(),
            vec!["live".into(), "dead".into()],
        )]));
        s.retain(&["live".into()]);
        assert_eq!(s.0[Path::new("sample")], ["live"]);
    }
}
