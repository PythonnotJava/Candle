use crate::{manifest::Metadata, version, Result};
use candle_modules::ModuleGraph;
use semver::Version;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env,
    path::{Path, PathBuf},
};

pub fn library_roots(sdk: &Path) -> Vec<PathBuf> {
    let mut roots: Vec<_> = env::var_os("CANDLE_LIB")
        .iter()
        .flat_map(env::split_paths)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    if roots.is_empty() {
        roots.push(sdk.join("pkgs"));
    }
    roots
        .into_iter()
        .map(|p| p.canonicalize().unwrap_or(p))
        .collect()
}

pub fn project_root(start: &Path, sdk: &Path, roots: &[PathBuf]) -> PathBuf {
    for dir in start.ancestors() {
        if dir == sdk || roots.iter().any(|r| dir == r) {
            break;
        }
        if dir.join("SKILL.md").exists()
            || dir.join(".git").exists()
            || dir.parent().is_some_and(|p| roots.iter().any(|r| r == p))
        {
            return dir.to_path_buf();
        }
    }
    start.to_path_buf()
}

pub struct PackageImport {
    pub owner: PathBuf,
    pub name: String,
    pub dir: PathBuf,
    source: PathBuf,
}

pub struct Plan {
    installed: Vec<PathBuf>,
    local: Vec<PathBuf>,
    project_paths: BTreeMap<String, PathBuf>,
    // Keys identify the importing package, not just the name it imported.
    required: BTreeMap<(PathBuf, String), PathBuf>,
    visited: BTreeSet<PathBuf>,
    pub report: BTreeSet<String>,
}

impl Plan {
    pub fn new(installed: Vec<PathBuf>) -> Self {
        Self {
            installed,
            local: Vec::new(),
            project_paths: BTreeMap::new(),
            required: BTreeMap::new(),
            visited: BTreeSet::new(),
            report: BTreeSet::new(),
        }
    }

    pub fn visit(&mut self, root: &Path, m: &Metadata, sdk: &Version, target: &str) -> Result<()> {
        if !self.visited.insert(root.to_owned()) {
            return Ok(());
        }
        m.validate(root, sdk, target)
            .map_err(|e| format!("{}: {e}", root.join("SKILL.md").display()))?;
        if self.visited.len() == 1 && root.ends_with(&m.package) && root.join("lib").is_dir() {
            self.add_local(root);
        }
        // Collect every explicit search root before resolving version constraints
        // or descending into children, regardless of dependency name order.
        let mut specs: Vec<_> = m.dependencies.iter().collect();
        specs.sort_by_key(|(_, spec)| !Self::is_local(spec.trim()));
        let mut children = Vec::new();
        for (name, spec) in specs {
            let dep = self.resolve(root, name, spec.trim()).map_err(|e| {
                format!(
                    "{}: dependency '{name}': {e}",
                    root.join("SKILL.md").display()
                )
            })?;
            self.required
                .insert((root.to_path_buf(), name.clone()), dep.clone());
            children.push((name, dep));
        }
        for (name, dep) in children {
            if self.visited.contains(&dep) {
                continue;
            }
            if let Some(child) = Metadata::read(&dep)? {
                if child.package != *name {
                    return Err(format!(
                        "{}: expected metadata.package '{name}', found '{}'",
                        dep.display(),
                        child.package
                    ));
                }
                self.visit(&dep, &child, sdk, target)?;
            }
        }
        Ok(())
    }

    pub fn add_local(&mut self, pkg: &Path) {
        if let Some(parent) = pkg.parent() {
            if !self.local.iter().any(|p| p == parent) {
                self.local.push(parent.to_path_buf());
            }
        }
    }

    fn is_local(spec: &str) -> bool {
        Path::new(spec).is_absolute()
            || spec.starts_with("./")
            || spec.starts_with("../")
            || spec.starts_with(".\\")
            || spec.starts_with("..\\")
    }

    fn resolve(&mut self, root: &Path, name: &str, spec: &str) -> Result<PathBuf> {
        let (path, resolved) = if Self::is_local(spec) {
            let path = root
                .join(spec)
                .canonicalize()
                .map_err(|e| format!("local path '{spec}': {e}"))?;
            if !path.ends_with(name) || !path.join("lib").is_dir() {
                return Err(format!(
                    "expected a package directory named '{name}' containing lib/, found {}",
                    path.display()
                ));
            }
            self.add_local(&path);
            if self.visited.len() == 1 {
                self.project_paths.insert(name.to_owned(), path.clone());
            }
            (path, "local".to_owned())
        } else {
            // An explicit project path can override an installed package.
            // An incidental sibling cannot: audit rejects loader shadowing.
            let path = self.project_paths.get(name).cloned()
                .or_else(|| self.installed.iter().chain(&self.local)
                    .map(|p| p.join(name))
                    .find(|p| p.join("lib").is_dir()))
                .ok_or_else(|| {
                    format!("not installed in local package roots, CANDLE_LIB or SDK/pkgs (requested {spec})")
                })?;
            let path = path.canonicalize().map_err(|e| e.to_string())?;
            let selected = version::installed_version(&path, spec)?;
            (path, selected)
        };
        self.report
            .insert(format!("{name} ({resolved})  {}", path.display()));
        Ok(path)
    }

    // The loader and the child compiler must receive exactly the same search path.
    // This single-threaded launcher never modifies the caller's environment.
    pub fn configure(&mut self) -> Result<()> {
        for path in &self.installed {
            if !self.local.contains(path) {
                self.local.push(path.clone());
            }
        }
        if self.local != self.installed {
            let value = env::join_paths(&self.local).map_err(|e| e.to_string())?;
            env::set_var("CANDLE_LIB", value);
        }
        Ok(())
    }

    // Match actual resolved paths, including packages installed via directory
    // junctions. A local foo.candle still wins over an installed foo.
    pub fn imports(
        &self,
        graph: &ModuleGraph,
        project: &Path,
        stdlib: &Path,
    ) -> Result<Vec<PackageImport>> {
        let names: BTreeSet<_> = graph
            .modules
            .iter()
            .filter(|m| !m.path.starts_with(stdlib))
            .flat_map(|m| &m.unit.imports)
            .filter_map(|import| import.path.first().map(|p| &p.text))
            .collect();
        let mut packages = Vec::new();
        for root in &self.local {
            for name in &names {
                let dir = root.join(name);
                if let Ok(lib) = dir.join("lib").canonicalize() {
                    let owner = dir.canonicalize().map_err(|e| e.to_string())?;
                    packages.push((lib, owner, name.as_str()));
                }
            }
        }
        packages.sort_by_key(|(lib, _, _)| std::cmp::Reverse(lib.components().count()));
        let owners: HashMap<_, _> = graph
            .modules
            .iter()
            .map(|module| {
                let pkg = packages
                    .iter()
                    .find(|(lib, _, _)| module.path.starts_with(lib))
                    .map(|(_, dir, name)| (dir.as_path(), *name));
                (&module.id, pkg)
            })
            .collect();
        let mut imports = Vec::new();
        for module in &graph.modules {
            if module.path.starts_with(stdlib) {
                continue;
            }
            let from = owners[&module.id].map_or(project, |(owner, _)| owner);
            for id in &module.dependencies {
                let Some((to, name)) = owners[id] else {
                    continue;
                };
                if from == to {
                    continue;
                }
                imports.push(PackageImport {
                    owner: from.to_owned(),
                    name: name.to_owned(),
                    dir: to.to_owned(),
                    source: module.path.clone(),
                });
            }
        }
        Ok(imports)
    }

    pub fn audit(
        &self,
        graph: &ModuleGraph,
        project: &Path,
        stdlib: &Path,
        explain: bool,
    ) -> Result<()> {
        let mut used = BTreeSet::new();
        let mut errors = BTreeSet::new();
        for import in self.imports(graph, project, stdlib)? {
            let from = &import.owner;
            let name = &import.name;
            let to = &import.dir;
            let key = (from.clone(), name.clone());
            used.insert(key.clone());
            let file = from.join("SKILL.md");
            match self.required.get(&key) {
                None => {
                    let reason = if self.visited.contains(from) {
                        "undeclared dependency"
                    } else {
                        "missing SKILL.md for third-party dependency"
                    };
                    errors.insert(format!("{}: {reason} '{name}' imported by {}. Add to metadata.dependencies:\n    {name}: '{}'",
                            file.display(), import.source.display(), to.display().to_string().replace('\'', "''")));
                }
                Some(expected) if expected != to => {
                    errors.insert(format!(
                        "{}: '{name}' resolves to {}, expected {}",
                        file.display(),
                        to.display(),
                        expected.display()
                    ));
                }
                _ => {}
            }
        }
        if !errors.is_empty() {
            return Err(errors.into_iter().collect::<Vec<_>>().join("\n"));
        }
        if !explain {
            return Ok(());
        }
        for (from, name) in self
            .required
            .keys()
            .filter(|k| k.0 == project && !used.contains(*k))
        {
            eprintln!(
                "{}: '{name}' not used by this entry",
                crate::readable(&from.join("SKILL.md").to_string_lossy())
            );
        }
        Ok(())
    }
}
