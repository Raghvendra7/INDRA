//! Minimal `indra.toml` manifest parser and writer for package metadata and path dependencies.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub dependencies: BTreeMap<String, PathBuf>,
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
                    let dep_path = parse_dep_value(val, line_no)?;
                    dependencies.insert(key.to_string(), PathBuf::from(dep_path));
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
            for (k, v) in &self.dependencies {
                out.push_str(&format!("{k} = {{ path = \"{}\" }}\n", v.display()));
            }
        }
        out
    }

    pub fn resolve_import(&self, manifest_dir: &Path, spec: &str) -> Option<PathBuf> {
        let (pkg, sub) = match spec.split_once('/') {
            Some((p, s)) => (p, Some(s)),
            None => (spec, None),
        };
        let rel = self.dependencies.get(pkg)?;
        let dep_root = if rel.is_absolute() {
            rel.clone()
        } else {
            manifest_dir.join(rel)
        };
        if let Some(sub_path) = sub {
            let file_name = if sub_path.ends_with(".ind") {
                sub_path.to_string()
            } else {
                format!("{sub_path}.ind")
            };
            let in_src = dep_root.join("src").join(&file_name);
            if in_src.is_file() {
                return Some(in_src);
            }
            return Some(dep_root.join(file_name));
        }
        let lib_ind = dep_root.join("src/lib.ind");
        if lib_ind.is_file() {
            return Some(lib_ind);
        }
        let dep_toml = dep_root.join("indra.toml");
        if dep_toml.is_file() {
            if let Ok(src) = fs::read_to_string(&dep_toml) {
                if let Ok(dep_manifest) = Manifest::parse(&src) {
                    return Some(dep_root.join(dep_manifest.entry));
                }
            }
        }
        Some(dep_root.join("src/main.ind"))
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

fn parse_dep_value(val: &str, line_no: usize) -> Result<String, String> {
    if val.starts_with('"') {
        return parse_quoted(val, line_no);
    }
    if val.starts_with('{') && val.ends_with('}') {
        let inner = val[1..val.len() - 1].trim();
        for part in inner.split(',') {
            let part = part.trim();
            if let Some((k, v)) = part.split_once('=') {
                if k.trim() == "path" {
                    return parse_quoted(v.trim(), line_no);
                }
            }
        }
    }
    Err(format!(
        "indra.toml:{line_no}: expected `\"path\"` or `{{ path = \"...\" }}`"
    ))
}

#[cfg(test)]
mod tests {
    use super::Manifest;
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
"#;
        let m = Manifest::parse(src).expect("parse manifest");
        assert_eq!(m.name, "app");
        assert_eq!(m.version, "0.2.0");
        assert_eq!(m.entry, "src/app.ind");
        assert_eq!(m.dependencies.get("math"), Some(&PathBuf::from("../math")));
        assert_eq!(
            m.dependencies.get("utils"),
            Some(&PathBuf::from("../utils"))
        );
    }
}
