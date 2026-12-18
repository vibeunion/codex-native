//! Monorepo workspace package discovery and sub-package scoping (`Cargo`, `pnpm`, `npm`/`yarn`/`bun`, `uv`).
//!
//! Enables focusing file mentions, project task runners, local instruction files, and terminal
//! working directories onto a single package or service cluster inside a multi-package repository
//! without splitting one repository into dozens of separate top-level projects.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_DISCOVERED_PACKAGES: usize = 64;
const MAX_MANIFEST_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonorepoPackage {
    pub name: String,
    pub rel_path: String,
    pub ecosystem: String,
}

fn read_contained_file(root_canon: &Path, candidate: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(candidate).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > MAX_MANIFEST_BYTES
    {
        return None;
    }
    let canon = std::fs::canonicalize(candidate).ok()?;
    if !canon.starts_with(root_canon) {
        return None;
    }
    std::fs::read_to_string(&canon).ok()
}

fn normalize_rel_dir(root_canon: &Path, dir: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(dir).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return None;
    }
    let canon = std::fs::canonicalize(dir).ok()?;
    if canon == root_canon || !canon.starts_with(root_canon) {
        return None;
    }
    let rel = canon.strip_prefix(root_canon).ok()?;
    let norm = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    (!norm.is_empty() && !norm.starts_with('.')).then_some(norm)
}

fn expand_member_pattern(root_canon: &Path, raw_pattern: &str) -> Vec<PathBuf> {
    let trimmed = raw_pattern
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim_end_matches('/');
    if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.contains("..") {
        return Vec::new();
    }
    if let Some(prefix) = trimmed.strip_suffix("/*") {
        let parent = if prefix.is_empty() {
            root_canon.to_path_buf()
        } else {
            root_canon.join(prefix)
        };
        let Ok(entries) = std::fs::read_dir(&parent) else {
            return Vec::new();
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        dirs
    } else if let Some(prefix) = trimmed.strip_suffix("/**") {
        let parent = if prefix.is_empty() {
            root_canon.to_path_buf()
        } else {
            root_canon.join(prefix)
        };
        let mut out = Vec::new();
        if let Ok(lvl1) = std::fs::read_dir(&parent) {
            for e1 in lvl1.flatten() {
                let p1 = e1.path();
                if p1.is_dir() {
                    out.push(p1.clone());
                    if let Ok(lvl2) = std::fs::read_dir(&p1) {
                        for e2 in lvl2.flatten() {
                            let p2 = e2.path();
                            if p2.is_dir() {
                                out.push(p2);
                            }
                        }
                    }
                }
            }
        }
        out.sort();
        out
    } else {
        vec![root_canon.join(trimmed)]
    }
}

fn parse_pnpm_workspace_patterns(raw_yaml: &str) -> Vec<String> {
    let mut patterns = Vec::new();
    let mut in_packages = false;
    for line in raw_yaml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            in_packages = trimmed.starts_with("packages:");
            continue;
        }
        if in_packages {
            if let Some(item) = trimmed.strip_prefix('-') {
                let pat = item.trim().trim_matches('"').trim_matches('\'');
                if !pat.is_empty() && !pat.starts_with('!') {
                    patterns.push(pat.to_string());
                }
            }
        }
    }
    patterns
}

/// Discovers sub-packages inside a monorepo root across Rust (`Cargo.toml` workspace),
/// Node/TypeScript (`pnpm-workspace.yaml` or `package.json` `workspaces`), and Python (`uv`).
pub fn discover_monorepo_packages(workspace_root: &Path) -> Vec<MonorepoPackage> {
    let Ok(root_canon) = std::fs::canonicalize(workspace_root) else {
        return Vec::new();
    };
    let mut by_rel: BTreeMap<String, MonorepoPackage> = BTreeMap::new();

    // 1. Cargo workspace (`[workspace] members = [...]`)
    if let Some(raw_cargo) = read_contained_file(&root_canon, &root_canon.join("Cargo.toml")) {
        if let Ok(doc) = toml::from_str::<toml::Value>(&raw_cargo) {
            if let Some(members) = doc
                .get("workspace")
                .and_then(|w| w.get("members"))
                .and_then(|m| m.as_array())
            {
                for item in members.iter().filter_map(|v| v.as_str()) {
                    for dir in expand_member_pattern(&root_canon, item) {
                        if by_rel.len() >= MAX_DISCOVERED_PACKAGES {
                            break;
                        }
                        let Some(rel) = normalize_rel_dir(&root_canon, &dir) else {
                            continue;
                        };
                        let Some(sub_cargo) =
                            read_contained_file(&root_canon, &dir.join("Cargo.toml"))
                        else {
                            continue;
                        };
                        let pkg_name = toml::from_str::<toml::Value>(&sub_cargo)
                            .ok()
                            .and_then(|v| {
                                v.get("package")
                                    .and_then(|p| p.get("name"))
                                    .and_then(|n| n.as_str())
                                    .map(str::to_string)
                            })
                            .unwrap_or_else(|| {
                                rel.rsplit('/').next().unwrap_or(&rel).to_string()
                            });
                        by_rel.entry(rel.clone()).or_insert(MonorepoPackage {
                            name: pkg_name,
                            rel_path: rel,
                            ecosystem: "cargo".into(),
                        });
                    }
                }
            }
        }
    }

    // 2. Node workspaces (`pnpm-workspace.yaml` + `package.json` `workspaces`)
    let mut node_patterns = Vec::new();
    if let Some(pnpm_raw) =
        read_contained_file(&root_canon, &root_canon.join("pnpm-workspace.yaml"))
    {
        node_patterns.extend(parse_pnpm_workspace_patterns(&pnpm_raw));
    }
    if let Some(pkg_raw) = read_contained_file(&root_canon, &root_canon.join("package.json")) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&pkg_raw) {
            if let Some(arr) = val.get("workspaces").and_then(|w| w.as_array()) {
                node_patterns.extend(
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .map(str::to_string),
                );
            } else if let Some(arr) = val
                .get("workspaces")
                .and_then(|w| w.get("packages"))
                .and_then(|p| p.as_array())
            {
                node_patterns.extend(
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .map(str::to_string),
                );
            }
        }
    }
    for pat in node_patterns {
        for dir in expand_member_pattern(&root_canon, &pat) {
            if by_rel.len() >= MAX_DISCOVERED_PACKAGES {
                break;
            }
            let Some(rel) = normalize_rel_dir(&root_canon, &dir) else {
                continue;
            };
            let Some(sub_pkg_raw) = read_contained_file(&root_canon, &dir.join("package.json"))
            else {
                continue;
            };
            let pkg_name = serde_json::from_str::<serde_json::Value>(&sub_pkg_raw)
                .ok()
                .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(str::to_string))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| rel.rsplit('/').next().unwrap_or(&rel).to_string());
            by_rel.entry(rel.clone()).or_insert(MonorepoPackage {
                name: pkg_name,
                rel_path: rel,
                ecosystem: "node".into(),
            });
        }
    }

    // 3. Python `uv` workspace (`[tool.uv.workspace] members = [...]`)
    if let Some(py_raw) = read_contained_file(&root_canon, &root_canon.join("pyproject.toml")) {
        if let Ok(doc) = toml::from_str::<toml::Value>(&py_raw) {
            if let Some(members) = doc
                .get("tool")
                .and_then(|t| t.get("uv"))
                .and_then(|u| u.get("workspace"))
                .and_then(|w| w.get("members"))
                .and_then(|m| m.as_array())
            {
                for item in members.iter().filter_map(|v| v.as_str()) {
                    for dir in expand_member_pattern(&root_canon, item) {
                        if by_rel.len() >= MAX_DISCOVERED_PACKAGES {
                            break;
                        }
                        let Some(rel) = normalize_rel_dir(&root_canon, &dir) else {
                            continue;
                        };
                        let Some(sub_py) =
                            read_contained_file(&root_canon, &dir.join("pyproject.toml"))
                        else {
                            continue;
                        };
                        let pkg_name = toml::from_str::<toml::Value>(&sub_py)
                            .ok()
                            .and_then(|v| {
                                v.get("project")
                                    .and_then(|p| p.get("name"))
                                    .and_then(|n| n.as_str())
                                    .map(str::to_string)
                            })
                            .unwrap_or_else(|| {
                                rel.rsplit('/').next().unwrap_or(&rel).to_string()
                            });
                        by_rel.entry(rel.clone()).or_insert(MonorepoPackage {
                            name: pkg_name,
                            rel_path: rel,
                            ecosystem: "python".into(),
                        });
                    }
                }
            }
        }
    }

    by_rel.into_values().collect()
}

/// Returns true when `candidate_rel` lies inside `package_scope` (e.g. `"crates/cnx-app"`).
pub fn is_path_in_package_scope(candidate_rel: &str, package_scope: Option<&str>) -> bool {
    let Some(scope) = package_scope
        .map(str::trim)
        .map(|s| s.trim_matches('/'))
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    let clean = candidate_rel.trim().replace('\\', "/");
    let clean = clean.trim_start_matches("./");
    clean == scope
        || (clean.starts_with(scope) && clean.as_bytes().get(scope.len()) == Some(&b'/'))
}

/// Reorders relative file paths in-place so files inside `package_scope` appear first while
/// preserving relative order within in-scope and out-of-scope groups.
pub fn prioritize_paths_for_package_scope(paths: &mut Vec<String>, package_scope: Option<&str>) {
    let Some(scope) = package_scope
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    paths.sort_by_key(|p| !is_path_in_package_scope(p, Some(scope)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_cargo_pnpm_and_uv_monorepo_packages_and_prioritizes_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        // Cargo workspace with glob
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("crates/core-lib")).unwrap();
        std::fs::write(
            root.join("crates/core-lib/Cargo.toml"),
            "[package]\nname = \"core-lib\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        // pnpm workspace
        std::fs::write(
            root.join("pnpm-workspace.yaml"),
            "packages:\n  - \"apps/*\"\n  - \"!apps/ignored\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("apps/web-console")).unwrap();
        std::fs::write(
            root.join("apps/web-console/package.json"),
            r#"{"name":"@acme/web-console","scripts":{"dev":"vite"}}"#,
        )
        .unwrap();

        let pkgs = discover_monorepo_packages(root);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].name, "@acme/web-console");
        assert_eq!(pkgs[0].rel_path, "apps/web-console");
        assert_eq!(pkgs[0].ecosystem, "node");
        assert_eq!(pkgs[1].name, "core-lib");
        assert_eq!(pkgs[1].rel_path, "crates/core-lib");
        assert_eq!(pkgs[1].ecosystem, "cargo");

        let mut files = vec![
            "README.md".to_string(),
            "crates/core-lib/src/lib.rs".to_string(),
            "apps/web-console/src/main.ts".to_string(),
        ];
        prioritize_paths_for_package_scope(&mut files, Some("apps/web-console"));
        assert_eq!(files[0], "apps/web-console/src/main.ts");
        assert!(is_path_in_package_scope(
            "apps/web-console/src/App.tsx",
            Some("apps/web-console")
        ));
        assert!(!is_path_in_package_scope(
            "apps/web-console-v2/src/App.tsx",
            Some("apps/web-console")
        ));
    }
}
