use crate::{
    deps::{self, Plan},
    manifest, readable, version, Result,
};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

const HELP: &str = "candle init [directory] [options]

Create SKILL.md in an existing project directory (default: current directory).
    --name NAME          Skill name, e.g. my-tool
    --package NAME       Candle import name, e.g. my_tool
    --description TEXT   What the project does and when to use it
    --sdk RANGE          SDK constraint (default: ^<installed version>)
    --no-deps            Skip import discovery for incomplete projects
    --dry-run            Preview without writing files

No existing manifest is overwritten.";

fn skill_name(folder: &str) -> String {
    let slug = folder
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    if slug.is_empty() {
        return "candle-project".into();
    }
    slug[..slug.len().min(64)].trim_end_matches('-').to_string()
}

fn package_name(folder: &str) -> String {
    if manifest::is_package(folder) {
        return folder.to_owned();
    }
    let mut package = skill_name(folder).replace('-', "_");
    if package.starts_with(|c: char| c.is_ascii_digit()) {
        package.insert(0, '_');
    }
    package
}

fn ignore(name: &str, dir: bool) -> bool {
    if name.starts_with('.') || name.eq_ignore_ascii_case("SKILL.md") {
        return true;
    }
    if dir {
        matches!(
            name,
            "build"
                | "target"
                | "dist"
                | "release"
                | "out"
                | "bin"
                | "node_modules"
                | "__pycache__"
        )
    } else {
        matches!(
            name.rsplit('.').next(),
            Some(
                "exe"
                    | "dll"
                    | "lib"
                    | "pdb"
                    | "obj"
                    | "o"
                    | "rlib"
                    | "ll"
                    | "pyc"
                    | "so"
                    | "a"
                    | "dylib"
            )
        )
    }
}

#[derive(Default)]
struct Index {
    tree: String,
    sources: Vec<PathBuf>,
}

impl Index {
    fn visit(&mut self, dir: &Path, indent: &str, top: bool) -> Result<()> {
        let mut children = Vec::new();
        for item in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let item = item.map_err(|e| e.to_string())?;
            let kind = item.file_type().map_err(|e| e.to_string())?;
            if !kind.is_dir() && !kind.is_file() {
                continue;
            }
            let name = item.file_name().to_string_lossy().to_string();
            if ignore(&name, kind.is_dir()) {
                continue;
            }
            // Directory junctions can point back to the project or outside it.
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if item
                    .metadata()
                    .map_err(|e| e.to_string())?
                    .file_attributes()
                    & 0x400
                    != 0
                {
                    continue;
                }
            }
            children.push((name, kind.is_dir()));
        }
        if top {
            children.push(("SKILL.md".to_string(), false));
        }
        children.sort_by(|(a, ad), (b, bd)| bd.cmp(ad).then(a.cmp(b)));
        for (i, (name, is_dir)) in children.iter().enumerate() {
            let last = i + 1 == children.len();
            let branch = if last { "└── " } else { "├── " };
            let label = name.replace(['\r', '\n'], " ");
            self.tree.push_str(&format!("{indent}{branch}{label}"));
            let path = dir.join(name);
            if *is_dir {
                self.tree.push_str("/\n");
                // A nested project owns its own sources and dependencies.
                if !path.join("SKILL.md").exists() && !path.join(".git").exists() {
                    let next = if last { "    " } else { "│   " };
                    self.visit(&path, &format!("{indent}{next}"), false)?;
                }
            } else {
                self.tree.push('\n');
                if name.ends_with(".candle") {
                    self.sources.push(path);
                }
            }
        }
        Ok(())
    }
}

fn local_spec(project: &Path, dir: &Path) -> String {
    let common = project
        .components()
        .zip(dir.components())
        .take_while(|(a, b)| a == b)
        .count();
    let path = if common == 0 {
        // Windows drive letters can differ.
        dir.to_owned()
    } else {
        let mut relative = PathBuf::new();
        for _ in project.components().skip(common) {
            relative.push("..");
        }
        if relative.as_os_str().is_empty() {
            relative.push(".");
        }
        relative.extend(dir.components().skip(common));
        relative
    };
    let value = readable(&path.to_string_lossy());
    if cfg!(windows) {
        value.replace('\\', "/")
    } else {
        value
    }
}

fn discover(
    root: &Path,
    package: &str,
    sdk: &Path,
    files: &[PathBuf],
) -> Result<BTreeMap<String, String>> {
    let roots = deps::library_roots(sdk);
    let mut plan = Plan::new(roots.clone());
    if root.ends_with(package) && root.join("lib").is_dir() {
        plan.add_local(root);
    }
    plan.configure()?;
    let stdlib = sdk.join("lib").canonicalize().map_err(|e| e.to_string())?;
    let mut seen = HashSet::new();
    let mut paths = BTreeMap::new();
    for file in files {
        if seen.contains(file) {
            continue;
        }
        let graph=candle_modules::load_with_sdk(file,sdk)
            .map_err(|e|format!("{e}\nInstall missing imports or use 'candle init --no-deps' to start without dependencies."))?;
        for edge in plan.imports(&graph, root, &stdlib)? {
            if edge.owner != root {
                continue;
            }
            if let Some(previous) = paths.insert(edge.name.clone(), edge.dir.clone()) {
                if previous != edge.dir {
                    return Err(format!(
                        "'{}' resolves to both {} and {}",
                        edge.name,
                        previous.display(),
                        edge.dir.display()
                    ));
                }
            }
        }
        seen.extend(
            graph
                .modules
                .into_iter()
                .filter(|m| m.path.starts_with(root))
                .map(|m| m.path),
        );
    }
    let mut specs = BTreeMap::new();
    for (name, dir) in paths {
        let installed = roots.iter().any(|r| dir.parent() == Some(r.as_path()));
        let release = if installed {
            version::installed_version(&dir, "^any").ok()
        } else {
            None
        };
        let spec = release.unwrap_or_else(|| local_spec(root, &dir));
        specs.insert(name, spec);
    }
    Ok(specs)
}

pub fn run(mut args: impl Iterator<Item = String>, sdk: &Path, compiler: &Path) -> Result<()> {
    let (mut directory, mut name, mut package, mut description, mut requirement) =
        (None, None, None, None, None);
    let (mut preview, mut no_deps) = (false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "--dry-run" => preview = true,
            "--no-deps" => no_deps = true,
            "--name" | "--package" | "--description" | "--sdk" => {
                let value = args
                    .next()
                    .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| format!("missing value for {arg}"))?;
                match arg.as_str() {
                    "--name" => name = Some(value),
                    "--package" => package = Some(value),
                    "--description" => description = Some(value),
                    _ => requirement = Some(value),
                }
            }
            _ if directory.is_none() && !arg.starts_with('-') => {
                directory = Some(PathBuf::from(arg))
            }
            _ => return Err(format!("unexpected argument '{arg}'\n{HELP}")),
        }
    }
    let dir = directory.unwrap_or_else(|| PathBuf::from("."));
    let root = dir
        .canonicalize()
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    if !root.is_dir() {
        return Err(format!("expected a project directory: {}", dir.display()));
    }
    let output = root.join("SKILL.md");
    if !preview {
        for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("SKILL.md")
            {
                return Err(format!(
                    "{} already exists; no changes made",
                    entry.path().display()
                ));
            }
        }
    }
    let folder = root
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("expected a named project directory")?;
    let package = package.unwrap_or_else(|| package_name(folder));
    let name = name.unwrap_or_else(|| skill_name(folder));
    if skill_name(&name) != name {
        return Err(
            "use 1-64 lowercase ASCII letters, digits and single hyphens for --name".into(),
        );
    }
    if !manifest::is_package(&package) {
        return Err(format!("invalid package name '{package}'"));
    }
    let description = description.unwrap_or_else(|| format!("Candle project {package}."));
    let installed = version::compiler_version(compiler)?;
    let requirement = requirement.unwrap_or_else(|| format!("^{installed}"));
    version::matches(&requirement, &installed)?;

    let mut index = Index {
        tree: format!("{folder}/\n"),
        ..Index::default()
    };
    index.visit(&root, "", true)?;
    let dependencies = if no_deps {
        BTreeMap::new()
    } else {
        discover(&root, &package, sdk, &index.sources)?
    };
    let header = manifest::frontmatter(name, description, package, requirement, dependencies)?;
    let text=format!("{header}\n# 目录索引\n\n<!-- candle:tree:start -->\n```text\n{}```\n<!-- candle:tree:end -->\n",index.tree);
    if preview {
        print!("{text}");
        return Ok(());
    }
    let mut file = File::create_new(&output).map_err(|e| format!("{}: {e}", output.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|e| format!("{}: {e}", output.display()))?;
    println!("Created {}", readable(&output.to_string_lossy()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_names() {
        assert_eq!(skill_name("My__Cool tool"), "my-cool-tool");
        assert_eq!(package_name("my_tool"), "my_tool");
        assert_eq!(package_name("123-cool"), "_123_cool");
        assert_eq!(skill_name("项目"), "candle-project");
    }
    #[test]
    fn paths_are_relative_to_the_manifest() {
        assert_eq!(
            local_spec(Path::new("work/app"), Path::new("work/libs/pkg")),
            "../libs/pkg"
        );
        assert_eq!(
            local_spec(Path::new("work/app"), Path::new("work/app/libs/pkg")),
            "./libs/pkg"
        );
    }
}
