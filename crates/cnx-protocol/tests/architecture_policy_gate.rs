//! Declarative `architecture-policy.toml` workspace boundary & Zero-WebView gate.
//! Enforces that L0 foundation crates never depend on L1/L2 crates, L1 never
//! depends on L2, UI (`cnx-desktop`) never bypasses runtime/app facades to call
//! low-level L0 drivers directly, and no WebView packages exist in `Cargo.toml` / `Cargo.lock`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    if let Some(runtime_manifest) = std::env::var_os("CARGO_MANIFEST_DIR") {
        if let Some(root) = Path::new(&runtime_manifest).parent().and_then(Path::parent) {
            if root.join("Cargo.toml").is_file() {
                return root.to_path_buf();
            }
        }
    }
    if let Ok(mut dir) = std::env::current_dir() {
        loop {
            if dir.join("architecture-policy.toml").is_file() && dir.join("Cargo.toml").is_file() {
                return dir;
            }
            if !dir.pop() {
                break;
            }
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn parse_policy_arrays(raw: &str) -> BTreeMap<String, BTreeMap<String, Vec<String>>> {
    let mut sections: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    let mut current_section = String::new();
    let mut active_key: Option<String> = None;
    let mut buf: Vec<String> = Vec::new();

    let extract_quoted = |s: &str, out: &mut Vec<String>| {
        let mut rest = s;
        while let Some(start) = rest.find('"') {
            rest = &rest[start + 1..];
            if let Some(end) = rest.find('"') {
                out.push(rest[..end].to_string());
                rest = &rest[end + 1..];
            } else {
                break;
            }
        }
    };

    for raw_line in raw.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(key) = active_key.clone() {
            if let Some(close_idx) = line.find(']') {
                extract_quoted(&line[..close_idx], &mut buf);
                sections
                    .entry(current_section.clone())
                    .or_default()
                    .insert(key, std::mem::take(&mut buf));
                active_key = None;
            } else {
                extract_quoted(line, &mut buf);
            }
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current_section = line[1..line.len() - 1].trim().to_string();
            sections.entry(current_section.clone()).or_default();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().to_string();
            let val = v.trim();
            if let Some(after_open) = val.strip_prefix('[') {
                let mut items = Vec::new();
                if let Some(close_idx) = after_open.find(']') {
                    extract_quoted(&after_open[..close_idx], &mut items);
                    sections
                        .entry(current_section.clone())
                        .or_default()
                        .insert(key, items);
                } else {
                    extract_quoted(after_open, &mut items);
                    buf = items;
                    active_key = Some(key);
                }
            }
        }
    }
    sections
}

fn parse_cargo_deps(toml_text: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let mut in_deps = false;
    for raw_line in toml_text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let sec = &line[1..line.len() - 1];
            in_deps = sec == "dependencies"
                || sec == "dev-dependencies"
                || sec == "build-dependencies"
                || sec.ends_with(".dependencies")
                || sec.ends_with(".dev-dependencies")
                || sec.ends_with(".build-dependencies");
            continue;
        }
        if !in_deps {
            continue;
        }
        if let Some((name, _)) = line.split_once('=') {
            let dep = name.trim();
            if !dep.is_empty()
                && dep
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                deps.insert(dep.to_string());
            }
        }
    }
    deps
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn declarative_architecture_policy_enforces_l0_l1_l2_and_ui_boundaries() {
    let root = workspace_root();
    let policy_path = root.join("architecture-policy.toml");
    let policy_raw =
        fs::read_to_string(&policy_path).expect("architecture-policy.toml must exist at repo root");
    let policy = parse_policy_arrays(&policy_raw);

    let l0: BTreeSet<String> = policy["layers"]["l0_foundation"].iter().cloned().collect();
    let l1: BTreeSet<String> = policy["layers"]["l1_runtime"].iter().cloned().collect();
    let l2: BTreeSet<String> = policy["layers"]["l2_apps"].iter().cloned().collect();
    assert!(!l0.is_empty() && !l1.is_empty() && !l2.is_empty());

    let all_classified: BTreeSet<String> = l0
        .iter()
        .chain(l1.iter())
        .chain(l2.iter())
        .cloned()
        .collect();

    let ui_crates: BTreeSet<String> = policy["ui_boundary"]["ui_crates"].iter().cloned().collect();
    let ui_allowed: BTreeSet<String> = policy["ui_boundary"]["allowed_internal_deps"]
        .iter()
        .cloned()
        .collect();
    let ui_forbidden: BTreeSet<String> = policy["ui_boundary"]["forbidden_direct_deps"]
        .iter()
        .cloned()
        .collect();
    let forbidden_webview: BTreeSet<String> = policy["zero_webview"]["forbidden_crates"]
        .iter()
        .cloned()
        .collect();
    let l0_forbidden_tokens = &policy["domain_purity"]["l0_forbidden_tokens"];

    let mut failures = Vec::new();
    let crates_dir = root.join("crates");
    for entry in fs::read_dir(&crates_dir).expect("crates dir").flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let crate_name = entry.file_name().to_string_lossy().to_string();
        if !all_classified.contains(&crate_name) {
            failures.push(format!(
                "Workspace crate `{crate_name}` is not classified in architecture-policy.toml"
            ));
        }
        let cargo_toml = entry.path().join("Cargo.toml");
        let Ok(toml_raw) = fs::read_to_string(&cargo_toml) else {
            continue;
        };
        let deps = parse_cargo_deps(&toml_raw);
        for dep in &deps {
            if forbidden_webview.contains(dep) {
                failures.push(format!(
                    "[Zero-WebView] {crate_name}/Cargo.toml depends on banned WebView crate `{dep}`"
                ));
            }
            if l0.contains(&crate_name) && (l1.contains(dep) || l2.contains(dep)) {
                failures.push(format!(
                    "[L0 Upward Edge] L0 crate `{crate_name}` must not depend on L1/L2 crate `{dep}`"
                ));
            }
            if l1.contains(&crate_name) && l2.contains(dep) {
                failures.push(format!(
                    "[L1 Upward Edge] L1 crate `{crate_name}` must not depend on L2 crate `{dep}`"
                ));
            }
            if ui_crates.contains(&crate_name) {
                if ui_forbidden.contains(dep) {
                    failures.push(format!(
                        "[UI Layer Bypass] `{crate_name}` must not directly depend on `{dep}`"
                    ));
                }
                if dep.starts_with("cnx-") && !ui_allowed.contains(dep) {
                    failures.push(format!(
                        "[UI Internal Whitelist] `{crate_name}` depends on non-whitelisted internal crate `{dep}`"
                    ));
                }
            }
        }

        if l0.contains(&crate_name) {
            let mut src_files = Vec::new();
            collect_rs_files(&entry.path().join("src"), &mut src_files);
            for file in src_files {
                let text = fs::read_to_string(&file).unwrap_or_default();
                for tok in l0_forbidden_tokens {
                    if text.contains(tok) {
                        let rel = file.strip_prefix(&root).unwrap_or(&file);
                        failures.push(format!(
                            "[L0 Domain Purity] {} contains domain plugin token `{tok}`",
                            rel.display()
                        ));
                    }
                }
            }
        }
    }

    let lock_path = root.join("Cargo.lock");
    if let Ok(lock_raw) = fs::read_to_string(&lock_path) {
        let mut after_pkg = false;
        for line in lock_raw.lines() {
            let t = line.trim();
            if t == "[[package]]" {
                after_pkg = true;
                continue;
            }
            if after_pkg && t.starts_with("name = ") {
                let pkg = t.trim_start_matches("name = ").trim_matches('"');
                if forbidden_webview.contains(pkg) {
                    failures.push(format!(
                        "[Zero-WebView Lockfile] Cargo.lock contains banned package `{pkg}`"
                    ));
                }
                after_pkg = false;
            } else if !t.is_empty() && t.starts_with('[') {
                after_pkg = false;
            }
        }
    }

    assert!(
        failures.is_empty(),
        "Declarative architecture-policy.toml violations:\n  - {}",
        failures.join("\n  - ")
    );
}
