use crate::{version, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize, Serialize)]
struct Header {
    name: String,
    description: String,
    metadata: Metadata,
}

#[derive(Deserialize, Serialize, Default)]
pub struct Metadata {
    format: String,
    pub package: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub sdk: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    target: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    native: BTreeMap<String, Native>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<Mcp>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Native {
    Archive(String),
    Variants(BTreeMap<String, String>),
}

#[derive(Deserialize, Serialize)]
pub struct Mcp {
    pub entry: PathBuf,
    pub transport: Option<String>,
}

pub fn is_package(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c == '_' || c.is_alphanumeric())
}

pub fn frontmatter(
    name: String,
    description: String,
    package: String,
    sdk: String,
    dependencies: BTreeMap<String, String>,
) -> Result<String> {
    let header = Header {
        name,
        description,
        metadata: Metadata {
            format: "1".into(),
            package,
            sdk,
            dependencies,
            ..Metadata::default()
        },
    };
    let yaml = serde_yaml_ng::to_string(&header).map_err(|e| e.to_string())?;
    let text = format!("---\n{yaml}---\n");
    parse(&text)?;
    Ok(text)
}

fn parse(input: &str) -> Result<Metadata> {
    let mut lines = input.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return Err("expected YAML frontmatter starting with ---".into());
    }
    let mut yaml = String::new();
    loop {
        let line = lines.next().ok_or("missing closing ---")?;
        if line.trim_end() == "---" {
            break;
        }
        yaml.push_str(line);
        yaml.push('\n');
    }
    // Value rejects duplicate mapping keys, including nested dependency names.
    let tree: serde_yaml_ng::Value = serde_yaml_ng::from_str(&yaml).map_err(|e| e.to_string())?;
    let h: Header = serde_yaml_ng::from_value(tree).map_err(|e| e.to_string())?;
    if h.name.trim().is_empty() || h.description.trim().is_empty() {
        return Err("name and description cannot be empty".into());
    }
    let m = h.metadata;
    if m.format != "1" {
        return Err("metadata.format must be \"1\"".into());
    }
    if !is_package(&m.package) {
        return Err(format!("invalid metadata.package '{}'", m.package));
    }
    if let Some(release) = &m.version {
        Version::parse(release)
            .map_err(|e| format!("invalid metadata.version '{release}': {e}"))?;
    }
    for (name, spec) in &m.dependencies {
        if !is_package(name) || name == &m.package || spec.trim().is_empty() {
            return Err(format!("invalid dependency '{}: {}'", name, spec));
        }
    }
    Ok(m)
}

fn check_member(root: &Path, path: &Path) -> Result<()> {
    let file = root.join(path);
    if path.is_absolute()
        || !file.is_file()
        || !file.canonicalize().is_ok_and(|p| p.starts_with(root))
    {
        return Err(format!(
            "expected a file inside the package: {}",
            file.display()
        ));
    }
    Ok(())
}

impl Metadata {
    pub fn read(root: &Path) -> Result<Option<Self>> {
        let file = root.join("SKILL.md");
        if !file.try_exists().map_err(|e| e.to_string())? {
            return Ok(None);
        }
        let input = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        parse(&input)
            .map(Some)
            .map_err(|e| format!("{}: {e}", file.display()))
    }

    pub fn validate(&self, root: &Path, sdk: &Version, target: &str) -> Result<()> {
        if !version::matches(&self.sdk, sdk)? {
            return Err(format!("requires SDK {}, found candlec {sdk}", self.sdk));
        }
        if !self.target.is_empty() && !self.target.iter().any(|t| t == target) {
            return Err(format!("target '{target}' not in {:?}", self.target));
        }
        if target == std::env::consts::OS {
            let arch = match std::env::consts::ARCH {
                "x86_64" => "x64",
                "aarch64" => "arm64",
                other => other,
            };
            let key = format!("{target}-{arch}");
            match self.native.get(&key) {
                Some(Native::Archive(path)) => {
                    check_member(root, Path::new(path)).map_err(|e| format!("native.{key}: {e}"))?;
                }
                Some(Native::Variants(entries)) => {
                    // The compiler validates availability for the selected backend only.
                    for path in entries.values() {
                        if path.is_empty() || Path::new(path).components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
                            return Err(format!("native.{key}: expected package-relative paths"));
                        }
                    }
                }
                None => {}
            }
        }
        if let Some(mcp) = &self.mcp {
            if !matches!(mcp.transport.as_deref(), None | Some("http" | "stdio")) {
                return Err("mcp.transport must be stdio or http".into());
            }
            check_member(root, &mcp.entry).map_err(|e| format!("mcp.entry: {e}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "---\nname: demo\ndescription: x\nmetadata:\n  format: \"1\"\n  package: demo\n  sdk: ^0.1.0\n";

    #[test]
    fn ignores_markdown_and_accepts_windows_files() {
        let file = format!("\u{feff}{HEADER}---\n---\nnot: [yaml\n").replace('\n', "\r\n");
        assert!(parse(&file).unwrap().dependencies.is_empty());
    }

    #[test]
    fn rejects_duplicate_or_invalid_dependencies() {
        for deps in [
            "    foo: ^any\n    foo: ^1.0.0",
            "    demo: ^any",
            "    ../x: ^any",
        ] {
            assert!(parse(&format!("{HEADER}  dependencies:\n{deps}\n---")).is_err());
        }
    }
}
