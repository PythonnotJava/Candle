use crate::Result;
use semver::{Version, VersionReq};
use std::{path::Path, process::Command};

pub fn compiler_version(compiler: &Path) -> Result<Version> {
    let output = Command::new(compiler)
        .arg("--version")
        .output()
        .map_err(|e| format!("{}: {e}", compiler.display()))?;
    let text = String::from_utf8_lossy(&output.stdout);
    if output.status.success() {
        if let Some(v) = text.split_whitespace().nth(1).and_then(|s| s.parse().ok()) {
            return Ok(v);
        }
    }
    Err(format!(
        "cannot determine SDK version from {}",
        compiler.display()
    ))
}

pub fn matches(spec: &str, version: &Version) -> Result<bool> {
    let spec = spec.trim();
    if spec == "^any" {
        return Ok(version.pre.is_empty());
    }
    if let Ok(exact) = Version::parse(spec) {
        return Ok(exact == *version);
    }
    // Candle separates bounds with whitespace. A bare full version is exact.
    let req = spec.split_whitespace().collect::<Vec<_>>().join(", ");
    VersionReq::parse(&req)
        .map(|r| r.matches(version))
        .map_err(|e| format!("invalid version requirement '{spec}': {e}"))
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn repo_id(url: &str) -> &str {
    url.trim_end_matches('/').trim_end_matches(".git")
}

/// Distributed packages can carry their own release number without a Git checkout.
/// A checkout or an explicit Git source still requires checking the actual commit.
pub fn installed_version(dir: &Path, spec: &str) -> Result<String> {
    if !spec.starts_with("git:") && !dir.join(".git").exists() {
        if let Some(release) = crate::manifest::Metadata::read(dir)?.and_then(|m| m.version) {
            let v = Version::parse(&release).map_err(|e| e.to_string())?;
            return if matches(spec, &v)? {
                Ok(release)
            } else {
                Err(format!("requires {spec}, installed package version is {v}"))
            };
        }
    }
    verify_checkout(dir, spec)
}

fn verify_checkout(dir: &Path, spec: &str) -> Result<String> {
    if !dir.join(".git").exists() {
        return Err(format!("cannot verify '{spec}' without a package checkout; use a local path for unversioned source"));
    }
    let selected = if let Some(source) = spec.strip_prefix("git:") {
        let (url, rev) = source
            .rsplit_once('#')
            .ok_or("expected git:URL#tag-or-commit")?;
        let origin = git(dir, &["remote", "get-url", "origin"])?;
        if repo_id(url) != repo_id(&origin) {
            return Err("git origin differs from the declared repository".into());
        }
        let reference =
            if (7..=64).contains(&rev.len()) && rev.bytes().all(|b| b.is_ascii_hexdigit()) {
                rev.to_owned()
            } else {
                let tag = format!("refs/tags/{rev}");
                git(dir, &["check-ref-format", &tag]).map_err(|_| "invalid Git tag")?;
                tag
            };
        let resolved = git(
            dir,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{reference}^{{commit}}"),
            ],
        )?;
        if resolved != git(dir, &["rev-parse", "HEAD"])? {
            return Err(format!("checkout HEAD does not match '{rev}'"));
        }
        rev.to_owned()
    } else {
        let tags = git(dir, &["tag", "--points-at", "HEAD"])?;
        let versions: Vec<_> = tags
            .lines()
            .filter_map(|s| Version::parse(s.strip_prefix('v').unwrap_or(s)).ok())
            .collect();
        if versions.is_empty() {
            return Err("HEAD has no release tag; use a local path for unversioned source".into());
        }
        let mut found = None;
        for v in &versions {
            if matches(spec, v)? {
                found = Some(v.to_string());
                break;
            }
        }
        found.ok_or_else(|| {
            format!(
                "requires {spec}, HEAD tags: {}",
                tags.lines().collect::<Vec<_>>().join(", ")
            )
        })?
    };
    if !git(dir, &["status", "--porcelain", "--", "lib", "SKILL.md"])?.is_empty() {
        return Err("local changes in lib/ or SKILL.md; use a local path for development".into());
    }
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candle_constraints() {
        let good = |spec: &str, v: &str| matches(spec, &v.parse().unwrap()).unwrap();
        assert!(!good("1.2.3", "1.2.4"));
        assert!(good(">=0.1.1 <0.2.0", "0.1.1"));
        assert!(!good(">=0.1.1 <0.2.0", "0.2.0"));
        assert!(good("^1.2.0", "1.9.0"));
        assert!(!good("^0.1.3", "0.2.0"));
        assert!(good("^any", "0.0.1"));
        assert!(!good("^any", "1.0.0-alpha"));
    }
}
