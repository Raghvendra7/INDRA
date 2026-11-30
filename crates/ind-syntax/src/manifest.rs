//! `indra.toml` manifest and `indra.lock` parser/writer for path and git dependencies.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl SemVer {
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim().strip_prefix('v').unwrap_or(s.trim());
        let mut parts = s.split('.');
        let major = parts
            .next()
            .and_then(|p| p.parse::<u64>().ok())
            .ok_or_else(|| format!("invalid semver `{s}`"))?;
        let minor = parts
            .next()
            .and_then(|p| p.parse::<u64>().ok())
            .unwrap_or(0);
        let patch = parts
            .next()
            .and_then(|p| p.parse::<u64>().ok())
            .unwrap_or(0);
        if parts.next().is_some() {
            return Err(format!("invalid semver `{s}`"));
        }
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionReq {
    Any,
    Exact(SemVer),
    Gte(SemVer),
    Caret(SemVer),
    Tilde(SemVer),
}

impl VersionReq {
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if s == "*" || s.is_empty() {
            return Ok(Self::Any);
        }
        if let Some(rest) = s.strip_prefix("^") {
            return Ok(Self::Caret(SemVer::parse(rest)?));
        }
        if let Some(rest) = s.strip_prefix("~") {
            return Ok(Self::Tilde(SemVer::parse(rest)?));
        }
        if let Some(rest) = s.strip_prefix(">=") {
            return Ok(Self::Gte(SemVer::parse(rest)?));
        }
        if let Some(rest) = s.strip_prefix('=') {
            return Ok(Self::Exact(SemVer::parse(rest)?));
        }
        Ok(Self::Caret(SemVer::parse(s)?))
    }

    pub fn matches(&self, v: &SemVer) -> bool {
        match self {
            Self::Any => true,
            Self::Exact(req) => v == req,
            Self::Gte(req) => v >= req,
            Self::Caret(req) => {
                if v < req {
                    return false;
                }
                if req.major > 0 {
                    v.major == req.major
                } else if req.minor > 0 {
                    v.major == 0 && v.minor == req.minor
                } else {
                    v.major == 0 && v.minor == 0 && v.patch == req.patch
                }
            }
            Self::Tilde(req) => v >= req && v.major == req.major && v.minor == req.minor,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepSpec {
    Path(PathBuf),
    Git {
        url: String,
        branch: Option<String>,
        tag: Option<String>,
        rev: Option<String>,
        version: Option<String>,
    },
    Registry {
        version: String,
        registry: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub dependencies: BTreeMap<String, DepSpec>,
}

impl Manifest {
    pub fn find_for_file(file: &Path) -> Option<(PathBuf, Manifest)> {
        let abs = fs::canonicalize(file).ok()?;
        let mut dir = if abs.is_dir() {
            abs
        } else {
            abs.parent()?.to_path_buf()
        };
        for _ in 0..8 {
            let candidate = dir.join("indra.toml");
            if candidate.is_file() {
                if let Ok(src) = fs::read_to_string(&candidate) {
                    if let Ok(m) = Self::parse(&src) {
                        return Some((dir, m));
                    }
                }
            }
            if !dir.pop() {
                break;
            }
        }
        None
    }

    pub fn parse(src: &str) -> Result<Self, String> {
        let mut name = String::new();
        let mut version = "0.1.0".to_string();
        let mut entry = "src/main.ind".to_string();
        let mut dependencies = BTreeMap::new();

        #[derive(Copy, Clone, PartialEq, Eq)]
        enum Section {
            None,
            Package,
            Dependencies,
        }
        let mut section = Section::None;

        for (idx, raw_line) in src.lines().enumerate() {
            let line_no = idx + 1;
            let line = strip_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let sec = line[1..line.len() - 1].trim();
                section = match sec {
                    "package" => Section::Package,
                    "dependencies" => Section::Dependencies,
                    _ => Section::None,
                };
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(format!("indra.toml:{line_no}: expected `key = value`"));
            };
            let key = k.trim();
            let val = v.trim();
            match section {
                Section::Package => match key {
                    "name" => name = parse_quoted(val, line_no)?,
                    "version" => version = parse_quoted(val, line_no)?,
                    "entry" => entry = parse_quoted(val, line_no)?,
                    _ => {}
                },
                Section::Dependencies => {
                    let spec = parse_dep_value(val, line_no)?;
                    dependencies.insert(key.to_string(), spec);
                }
                Section::None => {}
            }
        }

        Ok(Manifest {
            name,
            version,
            entry,
            dependencies,
        })
    }

    pub fn to_toml(&self) -> String {
        let mut out = String::new();
        out.push_str("[package]\n");
        out.push_str(&format!("name = \"{}\"\n", self.name));
        out.push_str(&format!("version = \"{}\"\n", self.version));
        out.push_str(&format!("entry = \"{}\"\n", self.entry));
        if !self.dependencies.is_empty() {
            out.push_str("\n[dependencies]\n");
            for (k, spec) in &self.dependencies {
                match spec {
                    DepSpec::Path(p) => {
                        out.push_str(&format!("{k} = {{ path = \"{}\" }}\n", p.display()));
                    }
                    DepSpec::Git {
                        url,
                        branch,
                        tag,
                        rev,
                        version,
                    } => {
                        let mut parts = vec![format!("git = \"{url}\"")];
                        if let Some(b) = branch {
                            parts.push(format!("branch = \"{b}\""));
                        }
                        if let Some(t) = tag {
                            parts.push(format!("tag = \"{t}\""));
                        }
                        if let Some(r) = rev {
                            parts.push(format!("rev = \"{r}\""));
                        }
                        if let Some(v) = version {
                            parts.push(format!("version = \"{v}\""));
                        }
                        out.push_str(&format!("{k} = {{ {} }}\n", parts.join(", ")));
                    }
                    DepSpec::Registry { version, registry } => {
                        if let Some(reg) = registry {
                            out.push_str(&format!(
                                "{k} = {{ version = \"{version}\", registry = \"{reg}\" }}\n"
                            ));
                        } else {
                            out.push_str(&format!("{k} = {{ version = \"{version}\" }}\n"));
                        }
                    }
                }
            }
        }
        out
    }

    pub fn fetch_all(&self, manifest_dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
        let mut results = Vec::new();
        for name in self.dependencies.keys() {
            if let Some(root) = self.ensure_dep_root(manifest_dir, name)? {
                results.push((name.clone(), root));
            }
        }
        Ok(results)
    }

    pub fn ensure_dep_root(
        &self,
        manifest_dir: &Path,
        pkg: &str,
    ) -> Result<Option<PathBuf>, String> {
        let Some(spec) = self.dependencies.get(pkg) else {
            return Ok(None);
        };
        match spec {
            DepSpec::Path(rel) => Ok(Some(if rel.is_absolute() {
                rel.clone()
            } else {
                manifest_dir.join(rel)
            })),
            DepSpec::Registry { version, registry } => {
                let reg_dir = resolve_registry_dir(registry.as_deref())?;
                let index_path = reg_dir.join(format!("{pkg}.toml"));
                let src = fs::read_to_string(&index_path).map_err(|e| {
                    format!(
                        "package `{pkg}` not found in registry `{}`: {e}",
                        reg_dir.display()
                    )
                })?;
                let idx = RegistryIndex::parse(&src)?;
                let req = VersionReq::parse(version)?;
                let rel = idx
                    .resolve(&req)
                    .ok_or_else(|| format!("no release of `{pkg}` matches version `{version}`"))?;
                if let Some(p) = &rel.path {
                    let pb = PathBuf::from(p);
                    return Ok(Some(if pb.is_absolute() {
                        pb
                    } else {
                        reg_dir.join(pb)
                    }));
                }
                if let Some(url) = &rel.git {
                    let temp_spec = DepSpec::Git {
                        url: url.clone(),
                        branch: None,
                        tag: rel.tag.clone(),
                        rev: rel.rev.clone(),
                        version: Some(rel.version.clone()),
                    };
                    let mut tmp_deps = BTreeMap::new();
                    tmp_deps.insert(pkg.to_string(), temp_spec);
                    let tmp_manifest = Manifest {
                        name: self.name.clone(),
                        version: self.version.clone(),
                        entry: self.entry.clone(),
                        dependencies: tmp_deps,
                    };
                    return tmp_manifest.ensure_dep_root(manifest_dir, pkg);
                }
                Err(format!(
                    "registry entry for `{pkg}` {} has neither `path` nor `git`",
                    rel.version
                ))
            }
            DepSpec::Git {
                url,
                branch,
                tag,
                rev,
                version,
            } => {
                let deps_dir = manifest_dir.join(".indra").join("deps");
                let target = deps_dir.join(pkg);
                let lock_path = manifest_dir.join("indra.lock");
                let mut lock = Lockfile::load(&lock_path);
                let pinned_rev = rev
                    .clone()
                    .or_else(|| lock.get_rev(pkg).map(str::to_string));

                if !target.exists() {
                    fs::create_dir_all(&deps_dir)
                        .map_err(|e| format!("failed to create `{}`: {e}", deps_dir.display()))?;
                    let mut cmd = Command::new("git");
                    cmd.arg("clone").arg("--quiet");
                    if pinned_rev.is_none() {
                        if let Some(b) = branch {
                            cmd.arg("--branch").arg(b);
                        } else if let Some(t) = tag {
                            cmd.arg("--branch").arg(t);
                        }
                    }
                    cmd.arg(url).arg(&target);
                    let out = cmd
                        .output()
                        .map_err(|e| format!("failed to run git clone for `{pkg}`: {e}"))?;
                    if !out.status.success() {
                        return Err(format!(
                            "git clone failed for `{pkg}`: {}",
                            String::from_utf8_lossy(&out.stderr).trim()
                        ));
                    }
                    if let Some(r) = &pinned_rev {
                        let co = Command::new("git")
                            .arg("-C")
                            .arg(&target)
                            .arg("checkout")
                            .arg("--quiet")
                            .arg(r)
                            .output()
                            .map_err(|e| format!("failed to checkout `{r}` for `{pkg}`: {e}"))?;
                        if !co.status.success() {
                            return Err(format!(
                                "git checkout `{r}` failed for `{pkg}`: {}",
                                String::from_utf8_lossy(&co.stderr).trim()
                            ));
                        }
                    }
                }

                if let Some(head_rev) = git_head_rev(&target) {
                    if lock.get_rev(pkg) != Some(head_rev.as_str()) {
                        lock.packages.insert(
                            pkg.to_string(),
                            LockedPkg {
                                source: format!("git+{url}"),
                                rev: head_rev,
                            },
                        );
                        let _ = lock.save(&lock_path);
                    }
                }
                if let Some(req_str) = version {
                    validate_dep_version(&target, pkg, req_str)?;
                }
                Ok(Some(target))
            }
        }
    }

    pub fn resolve_import(
        &self,
        manifest_dir: &Path,
        spec: &str,
    ) -> Result<Option<PathBuf>, String> {
        let (pkg, sub) = match spec.split_once('/') {
            Some((p, s)) => (p, Some(s)),
            None => (spec, None),
        };
        let dep_root = if pkg == self.name {
            manifest_dir.to_path_buf()
        } else {
            let Some(root) = self.ensure_dep_root(manifest_dir, pkg)? else {
                return Ok(None);
            };
            root
        };
        if let Some(sub_path) = sub {
            let file_name = if sub_path.ends_with(".ind") {
                sub_path.to_string()
            } else {
                format!("{sub_path}.ind")
            };
            let in_src = dep_root.join("src").join(&file_name);
            if in_src.is_file() {
                return Ok(Some(in_src));
            }
            return Ok(Some(dep_root.join(file_name)));
        }
        let lib_ind = dep_root.join("src/lib.ind");
        if lib_ind.is_file() {
            return Ok(Some(lib_ind));
        }
        let dep_toml = dep_root.join("indra.toml");
        if dep_toml.is_file() {
            if let Ok(src) = fs::read_to_string(&dep_toml) {
                if let Ok(dep_manifest) = Manifest::parse(&src) {
                    return Ok(Some(dep_root.join(dep_manifest.entry)));
                }
            }
        }
        Ok(Some(dep_root.join("src/main.ind")))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedPkg {
    pub source: String,
    pub rev: String,
}

#[derive(Debug, Clone, Default)]
pub struct Lockfile {
    pub packages: BTreeMap<String, LockedPkg>,
}

impl Lockfile {
    pub fn load(path: &Path) -> Self {
        let Ok(src) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut packages = BTreeMap::new();
        let mut cur_name: Option<String> = None;
        let mut cur_source = String::new();
        let mut cur_rev = String::new();
        let flush = |packages: &mut BTreeMap<String, LockedPkg>,
                     name: &mut Option<String>,
                     source: &mut String,
                     rev: &mut String| {
            if let Some(n) = name.take() {
                if !rev.is_empty() {
                    packages.insert(
                        n,
                        LockedPkg {
                            source: std::mem::take(source),
                            rev: std::mem::take(rev),
                        },
                    );
                }
            }
            source.clear();
            rev.clear();
        };
        for raw in src.lines() {
            let line = strip_comment(raw).trim();
            if line.is_empty() {
                continue;
            }
            if line == "[[package]]" {
                flush(&mut packages, &mut cur_name, &mut cur_source, &mut cur_rev);
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                if let Ok(q) = parse_quoted(v.trim(), 0) {
                    match k.trim() {
                        "name" => cur_name = Some(q),
                        "source" => cur_source = q,
                        "rev" => cur_rev = q,
                        _ => {}
                    }
                }
            }
        }
        flush(&mut packages, &mut cur_name, &mut cur_source, &mut cur_rev);
        Self { packages }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut out = String::from("# Auto-generated by indra. Do not edit manually.\n");
        for (name, pkg) in &self.packages {
            out.push_str("\n[[package]]\n");
            out.push_str(&format!("name = \"{name}\"\n"));
            out.push_str(&format!("source = \"{}\"\n", pkg.source));
            out.push_str(&format!("rev = \"{}\"\n", pkg.rev));
        }
        fs::write(path, out).map_err(|e| format!("failed to write `{}`: {e}", path.display()))
    }

    pub fn get_rev(&self, name: &str) -> Option<&str> {
        self.packages.get(name).map(|p| p.rev.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryRelease {
    pub version: String,
    pub path: Option<String>,
    pub git: Option<String>,
    pub tag: Option<String>,
    pub rev: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RegistryIndex {
    pub releases: Vec<RegistryRelease>,
}

impl RegistryIndex {
    pub fn parse(src: &str) -> Result<Self, String> {
        let mut releases = Vec::new();
        let mut cur: Option<RegistryRelease> = None;
        for raw in src.lines() {
            let line = strip_comment(raw).trim();
            if line.is_empty() {
                continue;
            }
            if line == "[[release]]" {
                if let Some(r) = cur.take() {
                    releases.push(r);
                }
                cur = Some(RegistryRelease {
                    version: String::new(),
                    path: None,
                    git: None,
                    tag: None,
                    rev: None,
                });
                continue;
            }
            if let (Some(r), Some((k, v))) = (cur.as_mut(), line.split_once('=')) {
                if let Ok(q) = parse_quoted(v.trim(), 0) {
                    match k.trim() {
                        "version" => r.version = q,
                        "path" => r.path = Some(q),
                        "git" => r.git = Some(q),
                        "tag" => r.tag = Some(q),
                        "rev" => r.rev = Some(q),
                        _ => {}
                    }
                }
            }
        }
        if let Some(r) = cur.take() {
            releases.push(r);
        }
        Ok(Self { releases })
    }

    pub fn to_toml(&self) -> String {
        let mut out = String::from("# IND-RA package registry index\n");
        for r in &self.releases {
            out.push_str("\n[[release]]\n");
            out.push_str(&format!("version = \"{}\"\n", r.version));
            if let Some(p) = &r.path {
                out.push_str(&format!("path = \"{p}\"\n"));
            }
            if let Some(g) = &r.git {
                out.push_str(&format!("git = \"{g}\"\n"));
            }
            if let Some(t) = &r.tag {
                out.push_str(&format!("tag = \"{t}\"\n"));
            }
            if let Some(rv) = &r.rev {
                out.push_str(&format!("rev = \"{rv}\"\n"));
            }
        }
        out
    }

    pub fn resolve(&self, req: &VersionReq) -> Option<&RegistryRelease> {
        self.releases
            .iter()
            .filter_map(|r| SemVer::parse(&r.version).ok().map(|v| (v, r)))
            .filter(|(v, _)| req.matches(v))
            .max_by(|(va, _), (vb, _)| va.cmp(vb))
            .map(|(_, r)| r)
    }
}

pub fn resolve_registry_dir(explicit: Option<&str>) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        return Ok(PathBuf::from(p));
    }
    if let Ok(env_p) = std::env::var("INDRA_REGISTRY") {
        if !env_p.trim().is_empty() {
            return Ok(PathBuf::from(env_p));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return Ok(PathBuf::from(home).join(".indra").join("registry"));
    }
    Err("no registry configured (set INDRA_REGISTRY or pass --registry)".to_string())
}

fn validate_dep_version(dep_root: &Path, pkg: &str, req_str: &str) -> Result<(), String> {
    let req = VersionReq::parse(req_str)?;
    let toml_path = dep_root.join("indra.toml");
    let src = fs::read_to_string(&toml_path).map_err(|e| {
        format!(
            "dependency `{pkg}` requires version `{req_str}` but `{}` could not be read: {e}",
            toml_path.display()
        )
    })?;
    let m = Manifest::parse(&src)?;
    let actual = SemVer::parse(&m.version)?;
    if !req.matches(&actual) {
        return Err(format!(
            "dependency `{pkg}` version `{}` does not satisfy constraint `{req_str}`",
            m.version
        ));
    }
    Ok(())
}

fn git_head_rev(repo_dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_dir)
        .arg("rev-parse")
        .arg("HEAD")
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

fn strip_comment(s: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (i, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
        } else if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == '#' && !in_quotes {
            return &s[..i];
        }
    }
    s
}

fn parse_quoted(val: &str, line_no: usize) -> Result<String, String> {
    if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
        Ok(val[1..val.len() - 1].to_string())
    } else {
        Err(format!("indra.toml:{line_no}: expected quoted string"))
    }
}

fn parse_dep_value(val: &str, line_no: usize) -> Result<DepSpec, String> {
    if val.starts_with('"') {
        let q = parse_quoted(val, line_no)?;
        if q.starts_with('^') || q.starts_with('~') || q.starts_with(">=") || q == "*" {
            return Ok(DepSpec::Registry {
                version: q,
                registry: None,
            });
        }
        return Ok(DepSpec::Path(PathBuf::from(q)));
    }
    if val.starts_with('{') && val.ends_with('}') {
        let inner = val[1..val.len() - 1].trim();
        let mut path: Option<String> = None;
        let mut git: Option<String> = None;
        let mut branch: Option<String> = None;
        let mut tag: Option<String> = None;
        let mut rev: Option<String> = None;
        let mut version: Option<String> = None;
        let mut registry: Option<String> = None;
        for part in inner.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let Some((k, v)) = part.split_once('=') else {
                return Err(format!("indra.toml:{line_no}: invalid dependency table"));
            };
            let q = parse_quoted(v.trim(), line_no)?;
            match k.trim() {
                "path" => path = Some(q),
                "git" => git = Some(q),
                "branch" => branch = Some(q),
                "tag" => tag = Some(q),
                "rev" => rev = Some(q),
                "version" => version = Some(q),
                "registry" => registry = Some(q),
                _ => {}
            }
        }
        if let Some(p) = path {
            return Ok(DepSpec::Path(PathBuf::from(p)));
        }
        if let Some(url) = git {
            return Ok(DepSpec::Git {
                url,
                branch,
                tag,
                rev,
                version,
            });
        }
        if let Some(ver) = version {
            return Ok(DepSpec::Registry {
                version: ver,
                registry,
            });
        }
    }
    Err(format!(
        "indra.toml:{line_no}: expected `\"path\"`, `{{ path = \"...\" }}`, or `{{ git = \"...\" }}`"
    ))
}

#[cfg(test)]
mod tests {
    use super::{DepSpec, Manifest};
    use std::path::PathBuf;

    #[test]
    fn parses_manifest_with_dependencies() {
        let src = r#"
[package]
name = "app"
version = "0.2.0"
entry = "src/app.ind"

[dependencies]
math = { path = "../math" }
utils = "../utils"
net = { git = "https://example.com/net.git", tag = "v0.1.0" }
"#;
        let m = Manifest::parse(src).expect("parse manifest");
        assert_eq!(m.name, "app");
        assert_eq!(m.version, "0.2.0");
        assert_eq!(m.entry, "src/app.ind");
        assert_eq!(
            m.dependencies.get("math"),
            Some(&DepSpec::Path(PathBuf::from("../math")))
        );
        assert_eq!(
            m.dependencies.get("utils"),
            Some(&DepSpec::Path(PathBuf::from("../utils")))
        );
        assert_eq!(
            m.dependencies.get("net"),
            Some(&DepSpec::Git {
                url: "https://example.com/net.git".to_string(),
                branch: None,
                tag: Some("v0.1.0".to_string()),
                rev: None,
                version: None,
            })
        );
    }

    #[test]
    fn semver_requirements_match_correctly() {
        use super::{SemVer, VersionReq};
        let v123 = SemVer::parse("1.2.3").unwrap();
        let v150 = SemVer::parse("1.5.0").unwrap();
        let v200 = SemVer::parse("2.0.0").unwrap();
        let v021 = SemVer::parse("0.2.1").unwrap();
        let v030 = SemVer::parse("0.3.0").unwrap();

        let caret1 = VersionReq::parse("^1.2.0").unwrap();
        assert!(caret1.matches(&v123));
        assert!(caret1.matches(&v150));
        assert!(!caret1.matches(&v200));

        let caret0 = VersionReq::parse("^0.2.0").unwrap();
        assert!(caret0.matches(&v021));
        assert!(!caret0.matches(&v030));

        let tilde = VersionReq::parse("~1.2.0").unwrap();
        assert!(tilde.matches(&v123));
        assert!(!tilde.matches(&v150));

        let gte = VersionReq::parse(">=1.5.0").unwrap();
        assert!(!gte.matches(&v123));
        assert!(gte.matches(&v150));
        assert!(gte.matches(&v200));
    }
}
