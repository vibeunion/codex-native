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

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut sorted: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    sorted.sort();
    for path in sorted {
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'
}

fn extract_crate_refs(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let needle = b"crate::";
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + needle.len() < bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
            if prev_ok {
                let start = i + needle.len();
                let mut end = start;
                if end < bytes.len() && (bytes[end].is_ascii_lowercase() || bytes[end] == b'_') {
                    end += 1;
                    while end < bytes.len() && is_ident_char(bytes[end]) {
                        end += 1;
                    }
                    out.push(String::from_utf8_lossy(&bytes[start..end]).into_owned());
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn find_sccs(graph: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    struct State<'a> {
        graph: &'a BTreeMap<String, BTreeSet<String>>,
        index: usize,
        stack: Vec<String>,
        on_stack: BTreeSet<String>,
        indices: BTreeMap<String, usize>,
        lowlink: BTreeMap<String, usize>,
        sccs: Vec<Vec<String>>,
    }

    fn strongconnect(v: &str, st: &mut State<'_>) {
        let v_idx = st.index;
        st.indices.insert(v.to_string(), v_idx);
        st.lowlink.insert(v.to_string(), v_idx);
        st.index += 1;
        st.stack.push(v.to_string());
        st.on_stack.insert(v.to_string());

        let neighbors: Vec<String> = st
            .graph
            .get(v)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        for w in neighbors {
            if !st.indices.contains_key(&w) {
                strongconnect(&w, st);
                let low_v = st.lowlink[v];
                let low_w = st.lowlink[&w];
                st.lowlink.insert(v.to_string(), low_v.min(low_w));
            } else if st.on_stack.contains(&w) {
                let low_v = st.lowlink[v];
                let idx_w = st.indices[&w];
                st.lowlink.insert(v.to_string(), low_v.min(idx_w));
            }
        }

        if st.lowlink[v] == v_idx {
            let mut scc = Vec::new();
            while let Some(w) = st.stack.pop() {
                st.on_stack.remove(&w);
                let done = w == v;
                scc.push(w);
                if done {
                    break;
                }
            }
            if scc.len() > 1 {
                scc.sort();
                st.sccs.push(scc);
            }
        }
    }

    let mut st = State {
        graph,
        index: 0,
        stack: Vec::new(),
        on_stack: BTreeSet::new(),
        indices: BTreeMap::new(),
        lowlink: BTreeMap::new(),
        sccs: Vec::new(),
    };
    let nodes: Vec<String> = graph.keys().cloned().collect();
    for v in nodes {
        if !st.indices.contains_key(&v) {
            strongconnect(&v, &mut st);
        }
    }
    st.sccs
}

fn crate_sccs(root: &Path, crate_rel: &str) -> Vec<Vec<String>> {
    let src_dir = root.join(crate_rel).join("src");
    let mut files = Vec::new();
    collect_rs_files(&src_dir, &mut files);

    let mut mods = BTreeSet::new();
    let mut deps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in files {
        let Ok(rel) = file.strip_prefix(&src_dir) else {
            continue;
        };
        if rel.starts_with("bin") {
            continue;
        }
        let Some(first) = rel.components().next() else {
            continue;
        };
        let mod_name = first
            .as_os_str()
            .to_string_lossy()
            .trim_end_matches(".rs")
            .to_string();
        mods.insert(mod_name.clone());
        let text = fs::read_to_string(&file).unwrap_or_default();
        for target in extract_crate_refs(&text) {
            if target != mod_name {
                deps.entry(mod_name.clone()).or_default().insert(target);
            }
        }
    }

    let mut graph = BTreeMap::new();
    for m in &mods {
        let filtered: BTreeSet<String> = deps
            .get(m)
            .map(|s| s.iter().filter(|t| mods.contains(*t)).cloned().collect())
            .unwrap_or_default();
        graph.insert(m.clone(), filtered);
    }
    find_sccs(&graph)
}

fn count_struct_fields(root: &Path, rel_path: &str, struct_name: &str) -> usize {
    let text = fs::read_to_string(root.join(rel_path)).expect("read struct file");
    let target = format!("pub struct {struct_name}");
    let mut in_struct = false;
    let mut depth = 0isize;
    let mut count = 0usize;

    for line in text.lines() {
        if !in_struct {
            let trimmed = line.trim_start();
            if trimmed.starts_with(&target) && trimmed.contains('{') {
                in_struct = true;
                depth = 1;
            }
            continue;
        }
        depth += line.matches('{').count() as isize - line.matches('}').count() as isize;
        if depth <= 0 {
            break;
        }
        let s = line.trim();
        if !s.starts_with("//") && !s.is_empty() && s.contains(':') && !s.starts_with('#') {
            count += 1;
        }
    }
    count
}

fn check_crate_isolation(
    root: &Path,
    crate_rel: &str,
    crate_label: &str,
    forbidden_deps: &[&str],
    failures: &mut Vec<String>,
) -> usize {
    let sccs = crate_sccs(root, crate_rel);
    if !sccs.is_empty() {
        failures.push(format!("{crate_label} has SCC cycles: {sccs:?}"));
    }
    let toml = fs::read_to_string(root.join(crate_rel).join("Cargo.toml"))
        .unwrap_or_else(|e| panic!("read {crate_rel}/Cargo.toml: {e}"));
    for forbidden in forbidden_deps {
        let has_dep = toml.lines().any(|line| {
            let trimmed = line.trim_start();
            !trimmed.starts_with('#')
                && (trimmed == *forbidden
                    || trimmed.starts_with(&format!("{forbidden} "))
                    || trimmed.starts_with(&format!("{forbidden}=")))
        });
        if has_dep {
            failures.push(format!(
                "{crate_label} Cargo.toml must not depend on '{forbidden}'"
            ));
        }
    }
    sccs.len()
}

#[test]
fn architecture_guardrails() {
    let root = workspace_root();
    let mut failures = Vec::new();

    // 1. Layer-0 & Layer-1 crates: 0 SCCs and strict dependency DAG boundaries
    let proto_sccs = check_crate_isolation(
        &root,
        "crates/cnx-protocol",
        "cnx-protocol",
        &[
            "reqwest",
            "rusqlite",
            "gpui",
            "cnx-providers",
            "cnx-sandbox",
            "cnx-mcp",
            "cnx-runtime",
            "cnx-desktop",
        ],
        &mut failures,
    );
    let providers_sccs = check_crate_isolation(
        &root,
        "crates/cnx-providers",
        "cnx-providers",
        &[
            "cnx-sandbox",
            "cnx-mcp",
            "cnx-runtime",
            "cnx-desktop",
            "gpui",
            "rusqlite",
        ],
        &mut failures,
    );
    let sandbox_sccs = check_crate_isolation(
        &root,
        "crates/cnx-sandbox",
        "cnx-sandbox",
        &["cnx-mcp", "cnx-runtime", "cnx-desktop", "gpui", "rusqlite"],
        &mut failures,
    );
    let mcp_sccs = check_crate_isolation(
        &root,
        "crates/cnx-mcp",
        "cnx-mcp",
        &[
            "cnx-sandbox",
            "cnx-runtime",
            "cnx-desktop",
            "gpui",
            "rusqlite",
        ],
        &mut failures,
    );

    let tools_sccs = check_crate_isolation(
        &root,
        "crates/cnx-tools",
        "cnx-tools",
        &[
            "cnx-integrations",
            "cnx-mcp",
            "cnx-runtime",
            "cnx-desktop",
            "gpui",
        ],
        &mut failures,
    );
    let policy_sccs = check_crate_isolation(
        &root,
        "crates/cnx-policy",
        "cnx-policy",
        &[
            "cnx-integrations",
            "cnx-runtime",
            "cnx-app",
            "cnx-cli",
            "cnx-desktop",
            "gpui",
            "rusqlite",
            "reqwest",
        ],
        &mut failures,
    );
    let integrations_sccs = check_crate_isolation(
        &root,
        "crates/cnx-integrations",
        "cnx-integrations",
        &["cnx-runtime", "cnx-desktop", "gpui"],
        &mut failures,
    );

    // 2. Application & CLI layer crates (`cnx-app`, `cnx-cli`) and `cnx-runtime`: 0 SCCs & strict boundaries
    let core_sccs = check_crate_isolation(
        &root,
        "crates/cnx-runtime",
        "cnx-runtime",
        &["gpui", "rusqlite", "xcap", "image", "nsh-core"],
        &mut failures,
    );
    let workspace_sccs = check_crate_isolation(
        &root,
        "crates/cnx-workspace",
        "cnx-workspace",
        &[
            "cnx-runtime",
            "cnx-harness",
            "cnx-app",
            "cnx-cli",
            "cnx-desktop",
            "cnx-tools",
            "cnx-mcp",
            "gpui",
        ],
        &mut failures,
    );
    let harness_sccs = check_crate_isolation(
        &root,
        "crates/cnx-harness",
        "cnx-harness",
        &["cnx-app", "cnx-cli", "cnx-desktop", "gpui", "rusqlite"],
        &mut failures,
    );
    let app_sccs = check_crate_isolation(
        &root,
        "crates/cnx-app",
        "cnx-app",
        &[
            "gpui",
            "gpui-kit",
            "cnx-harness",
            "cnx-desktop",
            "nsh-core",
            "nsh-platform-gpui",
            "xcap",
            "cpal",
            "global-hotkey",
        ],
        &mut failures,
    );
    let cli_sccs = check_crate_isolation(
        &root,
        "crates/cnx-cli",
        "cnx-cli",
        &["gpui", "gpui-kit", "cnx-desktop"],
        &mut failures,
    );
    let oem_sccs = check_crate_isolation(
        &root,
        "crates/cnx-oem",
        "cnx-oem",
        &[
            "cnx-desktop",
            "cnx-runtime",
            "cnx-harness",
            "gpui",
            "gpui-kit",
        ],
        &mut failures,
    );
    let daemon_sccs = check_crate_isolation(
        &root,
        "crates/cnx-sandboxd",
        "cnx-sandboxd",
        &["gpui", "gpui-kit", "cnx-desktop", "cnx-app"],
        &mut failures,
    );
    let relayd_sccs = check_crate_isolation(
        &root,
        "crates/cnx-relayd",
        "cnx-relayd",
        &["gpui", "gpui-kit", "cnx-desktop", "cnx-app", "cnx-runtime"],
        &mut failures,
    );
    for legacy_rel in [
        "crates/cnx-runtime/src/audit_log.rs",
        "crates/cnx-runtime/src/auth.rs",
        "crates/cnx-runtime/src/cli_handoff.rs",
        "crates/cnx-runtime/src/codex_plugins.rs",
        "crates/cnx-runtime/src/codex_rules.rs",
        "crates/cnx-runtime/src/dlp.rs",
        "crates/cnx-runtime/src/harness.rs",
        "crates/cnx-runtime/src/headless.rs",
        "crates/cnx-runtime/src/hooks.rs",
        "crates/cnx-runtime/src/mcp_server.rs",
        "crates/cnx-runtime/src/output_spool.rs",
        "crates/cnx-runtime/src/pi_harness.rs",
        "crates/cnx-runtime/src/provider.rs",
        "crates/cnx-runtime/src/runtime.rs",
        "crates/cnx-runtime/src/sandbox.rs",
        "crates/cnx-runtime/src/mcp/mod.rs",
        "crates/cnx-runtime/src/session.rs",
        "crates/cnx-runtime/src/tools/mod.rs",
        "crates/cnx-runtime/src/agent_config.rs",
        "crates/cnx-runtime/src/bin",
        "crates/cnx-app/src/file_browser",
        "crates/cnx-app/src/github",
        "crates/cnx-app/src/review",
        "crates/cnx-desktop/src/agentconfig_links.rs",
        "crates/cnx-desktop/src/agentconfig_sources.rs",
        "crates/cnx-desktop/src/codex_import.rs",
        "crates/cnx-desktop/src/desktop_state.rs",
        "crates/cnx-desktop/src/file_browser.rs",
        "crates/cnx-desktop/src/fts_index.rs",
        "crates/cnx-desktop/src/github.rs",
        "crates/cnx-desktop/src/i18n.rs",
        "crates/cnx-desktop/src/review.rs",
        "crates/cnx-desktop/src/session_store.rs",
        "crates/cnx-desktop/src/task_state.rs",
        "crates/cnx-desktop/src/workspace_trust.rs",
        "crates/cnx-desktop/src/workspace_watch.rs",
        "crates/cnx-desktop/src/extension_slots.rs",
        "crates/cnx-desktop/src/frame_telemetry.rs",
        "crates/cnx-desktop/src/inline_annotations.rs",
        "crates/cnx-desktop/src/mermaid.rs",
        "crates/cnx-desktop/src/syntax.rs",
        "crates/cnx-desktop/src/theme.rs",
        "crates/cnx-desktop/src/toast_stack.rs",
        "crates/cnx-desktop/src/trajectory_model.rs",
        "crates/cnx-desktop/src/transcript_scroll.rs",
        "crates/cnx-desktop/src/ui_action.rs",
        "crates/cnx-desktop/src/usage_stats_model.rs",
        "crates/cnx-desktop/src/widget_state_model.rs",
        "crates/cnx-desktop/src/pty_terminal.rs",
        "crates/cnx-desktop/src/terminal_split.rs",
        "crates/cnx-desktop/src/settings/buttons.rs",
        "crates/cnx-desktop/src/settings/command_motion.rs",
        "crates/cnx-desktop/src/settings/field_motion.rs",
        "crates/cnx-desktop/src/settings/search_index.rs",
        "crates/cnx-desktop/src/settings/select_motion.rs",
        "crates/cnx-desktop/src/cdp_canvas.rs",
    ] {
        if root.join(legacy_rel).exists() {
            failures.push(format!(
                "legacy path {legacy_rel} still exists after crate extraction"
            ));
        }
    }

    // 3. cnx-desktop-kernel, cnx-desktop-terminal, cnx-desktop-settings, cnx-desktop-review, cnx-desktop-workspace-tools, cnx-desktop-workflows & cnx-desktop: 0 SCCs and strict UI/backend isolation
    let desktop_kernel_sccs = check_crate_isolation(
        &root,
        "crates/cnx-desktop-kernel",
        "cnx-desktop-kernel",
        &[
            "rusqlite",
            "reqwest",
            "tokio",
            "cnx-runtime",
            "cnx-app",
            "cnx-harness",
            "cnx-desktop-terminal",
            "cnx-desktop-settings",
            "cnx-desktop-review",
            "cnx-desktop-workspace-tools",
            "cnx-desktop-workflows",
            "cnx-desktop",
        ],
        &mut failures,
    );
    let desktop_terminal_sccs = check_crate_isolation(
        &root,
        "crates/cnx-desktop-terminal",
        "cnx-desktop-terminal",
        &[
            "rusqlite",
            "reqwest",
            "cnx-harness",
            "cnx-desktop-settings",
            "cnx-desktop-review",
            "cnx-desktop-workspace-tools",
            "cnx-desktop-workflows",
            "cnx-desktop",
        ],
        &mut failures,
    );
    let desktop_settings_sccs = check_crate_isolation(
        &root,
        "crates/cnx-desktop-settings",
        "cnx-desktop-settings",
        &[
            "rusqlite",
            "reqwest",
            "cnx-harness",
            "cnx-desktop-terminal",
            "cnx-desktop-review",
            "cnx-desktop-workspace-tools",
            "cnx-desktop-workflows",
            "cnx-desktop",
        ],
        &mut failures,
    );
    let desktop_review_sccs = check_crate_isolation(
        &root,
        "crates/cnx-desktop-review",
        "cnx-desktop-review",
        &[
            "rusqlite",
            "reqwest",
            "cnx-harness",
            "cnx-desktop-terminal",
            "cnx-desktop-settings",
            "cnx-desktop-workspace-tools",
            "cnx-desktop-workflows",
            "cnx-desktop",
        ],
        &mut failures,
    );
    let desktop_workspace_tools_sccs = check_crate_isolation(
        &root,
        "crates/cnx-desktop-workspace-tools",
        "cnx-desktop-workspace-tools",
        &[
            "rusqlite",
            "reqwest",
            "cnx-harness",
            "cnx-desktop-terminal",
            "cnx-desktop-settings",
            "cnx-desktop-review",
            "cnx-desktop-workflows",
            "cnx-desktop",
        ],
        &mut failures,
    );
    let desktop_workflows_sccs = check_crate_isolation(
        &root,
        "crates/cnx-desktop-workflows",
        "cnx-desktop-workflows",
        &[
            "rusqlite",
            "reqwest",
            "cnx-harness",
            "cnx-desktop-terminal",
            "cnx-desktop-settings",
            "cnx-desktop-review",
            "cnx-desktop-workspace-tools",
            "cnx-desktop",
        ],
        &mut failures,
    );
    let desktop_sccs = check_crate_isolation(
        &root,
        "crates/cnx-desktop",
        "cnx-desktop",
        &["rusqlite", "cnx-harness"],
        &mut failures,
    );

    // 4. cnx-mcp facade line cap
    let mcp_src = fs::read_to_string(root.join("crates/cnx-mcp/src/lib.rs"))
        .expect("crates/cnx-mcp/src/lib.rs");
    let mcp_lines = mcp_src.lines().count();
    if mcp_lines > 200 {
        failures.push(format!(
            "crates/cnx-mcp/src/lib.rs is {mcp_lines} lines (expected <= 200)"
        ));
    }

    // 5. cnx-sandboxd uses cnx_protocol::sandbox_api without duplicate CreateSandboxBody
    let daemon_src = fs::read_to_string(root.join("crates/cnx-sandboxd/src/lib.rs"))
        .expect("cnx-sandboxd lib.rs");
    if daemon_src.contains("struct CreateSandboxBody") {
        failures.push("cnx-sandboxd still defines duplicate struct CreateSandboxBody".into());
    }
    if !daemon_src.contains("cnx_protocol::sandbox_api") {
        failures.push("cnx-sandboxd does not import cnx_protocol::sandbox_api".into());
    }

    // 6. WireProvider & WireStreamDecoder traits in cnx-providers and removal of legacy stream decoders
    let wire_path = root.join("crates/cnx-providers/src/provider/wire.rs");
    if !wire_path.exists() {
        failures.push("crates/cnx-providers/src/provider/wire.rs is missing".into());
    } else {
        let wire_src = fs::read_to_string(&wire_path).expect("provider/wire.rs");
        for sym in ["pub trait WireProvider", "pub trait WireStreamDecoder"] {
            if !wire_src.contains(sym) {
                failures.push(format!(
                    "cnx-providers/src/provider/wire.rs missing `{sym}`"
                ));
            }
        }
    }
    let provider_src = fs::read_to_string(root.join("crates/cnx-providers/src/provider/mod.rs"))
        .expect("cnx-providers/src/provider/mod.rs");
    for legacy in [
        "fn read_stream(",
        "fn read_responses_stream(",
        "fn read_anthropic_stream(",
        "fn read_gemini_stream(",
    ] {
        if provider_src.contains(legacy) {
            failures.push(format!(
                "cnx-providers/src/provider/mod.rs still contains legacy `{legacy}`"
            ));
        }
    }

    // 7. TurnMiddleware pipeline & slim agent/mod.rs
    if root.join("crates/cnx-runtime/src/agent.rs").exists() {
        failures
            .push("legacy crates/cnx-runtime/src/agent.rs still exists alongside agent/".into());
    }
    let agent_mod_path = root.join("crates/cnx-runtime/src/agent/mod.rs");
    let mut run_turn_lines = 0usize;
    let mut agent_non_test_lines = 0usize;
    if !agent_mod_path.exists() {
        failures.push("crates/cnx-runtime/src/agent/mod.rs is missing".into());
    } else {
        let agent_src = fs::read_to_string(&agent_mod_path).expect("agent/mod.rs");
        let lines: Vec<&str> = agent_src.lines().collect();
        let cfg_test_idx = lines
            .iter()
            .position(|l| l.trim_start().starts_with("#[cfg(test)]"));
        if let Some(idx) = cfg_test_idx {
            agent_non_test_lines = idx;
            if agent_non_test_lines > 600 {
                failures.push(format!(
                    "agent/mod.rs non-test lines are {agent_non_test_lines} (expected <= 600)"
                ));
            }
        }
        let start = lines.iter().position(|l| l.contains("fn run_turn_inner"));
        let end = start.and_then(|s| {
            lines[s + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with("#[cfg(test)]"))
                .map(|off| s + 1 + off)
        });
        match (start, end) {
            (Some(s), Some(e)) => {
                run_turn_lines = e - s;
                if run_turn_lines > 200 {
                    failures.push(format!(
                        "agent/mod.rs run_turn_inner is {run_turn_lines} lines (expected <= 200)"
                    ));
                }
            }
            _ => failures.push("agent/mod.rs missing run_turn_inner span".into()),
        }
    }
    for sub_rel in [
        "crates/cnx-runtime/src/agent/prompt.rs",
        "crates/cnx-runtime/src/agent/tool_exec.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let mw_path = root.join("crates/cnx-runtime/src/agent/middleware/mod.rs");
    if !mw_path.exists() {
        failures.push("crates/cnx-runtime/src/agent/middleware/mod.rs is missing".into());
    } else {
        let mw_src = fs::read_to_string(&mw_path).expect("middleware/mod.rs");
        if !mw_src.contains("pub trait TurnMiddleware") {
            failures.push("agent/middleware/mod.rs missing `pub trait TurnMiddleware`".into());
        }
    }

    // 8. SQ/EQ SessionRuntime, AgentAssembler, and CLI deduplication
    let runtime_path = root.join("crates/cnx-runtime/src/session_runtime.rs");
    if !runtime_path.exists() {
        failures.push("crates/cnx-runtime/src/session_runtime.rs is missing".into());
    } else {
        let rt_src = fs::read_to_string(&runtime_path).expect("session_runtime.rs");
        for sym in [
            "pub enum SessionOp",
            "pub enum SessionEvent",
            "pub struct SessionRuntime",
            "pub struct AgentAssembler",
        ] {
            if !rt_src.contains(sym) {
                failures.push(format!("session_runtime.rs missing `{sym}`"));
            }
        }
    }
    for bin_rel in [
        "crates/cnx-cli/src/bin/cnx_cli.rs",
        "crates/cnx-cli/src/bin/cnx_exec.rs",
    ] {
        let src = fs::read_to_string(root.join(bin_rel)).expect("bin source");
        if src.contains("fn resolve_model_config(") {
            failures.push(format!(
                "{bin_rel} still defines duplicate fn resolve_model_config("
            ));
        }
    }

    // 9. Phase 3 intra-crate modularization (cnx-app & cnx-desktop/settings)
    for (legacy_rel, mod_rel) in [
        (
            "crates/cnx-app/src/desktop_state.rs",
            "crates/cnx-app/src/desktop_state/mod.rs",
        ),
        (
            "crates/cnx-app/src/github.rs",
            "crates/cnx-workspace/src/github/mod.rs",
        ),
    ] {
        if root.join(legacy_rel).exists() {
            failures.push(format!(
                "legacy {legacy_rel} still exists alongside {mod_rel}"
            ));
        }
        if !root.join(mod_rel).exists() {
            failures.push(format!("{mod_rel} is missing"));
        }
    }
    for sub_rel in [
        "crates/cnx-desktop/src/settings/general.rs",
        "crates/cnx-desktop/src/settings/capabilities.rs",
        "crates/cnx-desktop/src/settings/integrations.rs",
        "crates/cnx-desktop/src/settings/activity.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let settings_path = root.join("crates/cnx-desktop/src/settings.rs");
    let settings_lines = fs::read_to_string(&settings_path)
        .expect("settings.rs")
        .lines()
        .count();
    if settings_lines > 2000 {
        failures.push(format!(
            "crates/cnx-desktop/src/settings.rs is {settings_lines} lines (expected <= 2000)"
        ));
    }

    // 10. Phase 4 desktop workbench & execution modularization
    for sub_rel in [
        "crates/cnx-desktop/src/workbench/sidebar.rs",
        "crates/cnx-desktop/src/workbench/header.rs",
        "crates/cnx-desktop/src/workbench/chat.rs",
        "crates/cnx-desktop/src/workbench/message.rs",
        "crates/cnx-desktop/src/workbench/composer.rs",
        "crates/cnx-desktop/src/workbench/views.rs",
        "crates/cnx-desktop/src/workbench/presentation.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let workbench_src =
        fs::read_to_string(root.join("crates/cnx-desktop/src/workbench.rs")).expect("workbench.rs");
    let workbench_lines: Vec<&str> = workbench_src.lines().collect();
    let workbench_non_test_lines = workbench_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(workbench_lines.len());
    if workbench_non_test_lines > 2000 {
        failures.push(format!(
            "crates/cnx-desktop/src/workbench.rs non-test lines are {workbench_non_test_lines} (expected <= 2000)"
        ));
    }

    for sub_rel in [
        "crates/cnx-desktop/src/execution/dispatch.rs",
        "crates/cnx-desktop/src/execution/turn.rs",
        "crates/cnx-desktop/src/execution/events.rs",
        "crates/cnx-desktop/src/execution/mentions.rs",
        "crates/cnx-desktop/src/execution/rewind.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let execution_src =
        fs::read_to_string(root.join("crates/cnx-desktop/src/execution.rs")).expect("execution.rs");
    let execution_non_test_lines = execution_src
        .lines()
        .position(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or_else(|| execution_src.lines().count());
    if execution_non_test_lines > 1400 {
        failures.push(format!(
            "crates/cnx-desktop/src/execution.rs non-test lines are {execution_non_test_lines} (expected <= 1400)"
        ));
    }

    // 11. Phase 5/12 cnx-workspace review & file_browser modularization
    for (legacy_rel, mod_rel) in [
        (
            "crates/cnx-app/src/review.rs",
            "crates/cnx-workspace/src/review/mod.rs",
        ),
        (
            "crates/cnx-app/src/file_browser.rs",
            "crates/cnx-workspace/src/file_browser/mod.rs",
        ),
    ] {
        if root.join(legacy_rel).exists() {
            failures.push(format!(
                "legacy {legacy_rel} still exists alongside {mod_rel}"
            ));
        }
        if !root.join(mod_rel).exists() {
            failures.push(format!("{mod_rel} is missing"));
        }
    }
    for sub_rel in [
        "crates/cnx-workspace/src/review/conflicts.rs",
        "crates/cnx-workspace/src/review/diff.rs",
        "crates/cnx-workspace/src/review/git_ops.rs",
        "crates/cnx-workspace/src/review/history.rs",
        "crates/cnx-workspace/src/review/analysis.rs",
        "crates/cnx-workspace/src/file_browser/env.rs",
        "crates/cnx-workspace/src/file_browser/devops.rs",
        "crates/cnx-workspace/src/file_browser/workspace_ops.rs",
        "crates/cnx-workspace/src/file_browser/code_inspect.rs",
        "crates/cnx-workspace/src/file_browser/data_preview.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let review_src = fs::read_to_string(root.join("crates/cnx-workspace/src/review/mod.rs"))
        .expect("review/mod.rs");
    let review_lines: Vec<&str> = review_src.lines().collect();
    let review_non_test_lines = review_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(review_lines.len());
    if review_non_test_lines > 600 {
        failures.push(format!(
            "crates/cnx-workspace/src/review/mod.rs non-test lines are {review_non_test_lines} (expected <= 600)"
        ));
    }

    let fb_src = fs::read_to_string(root.join("crates/cnx-workspace/src/file_browser/mod.rs"))
        .expect("file_browser/mod.rs");
    let fb_lines: Vec<&str> = fb_src.lines().collect();
    let fb_non_test_lines = fb_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(fb_lines.len());
    if fb_non_test_lines > 550 {
        failures.push(format!(
            "crates/cnx-workspace/src/file_browser/mod.rs non-test lines are {fb_non_test_lines} (expected <= 550)"
        ));
    }

    // 12. Phase 6 desktop panels & interactions modularization
    for sub_rel in [
        "crates/cnx-desktop/src/panels/review_view.rs",
        "crates/cnx-desktop/src/panels/files_panel.rs",
        "crates/cnx-desktop/src/panels/github_panel.rs",
        "crates/cnx-desktop/src/panels/preview_search.rs",
        "crates/cnx-desktop/src/panels/workspace_panels.rs",
        "crates/cnx-desktop/src/panels/review_diff.rs",
        "crates/cnx-desktop/src/panels/drawers.rs",
        "crates/cnx-desktop/src/interactions/import_config.rs",
        "crates/cnx-desktop/src/interactions/composer_workspace.rs",
        "crates/cnx-desktop/src/interactions/automations_settings.rs",
        "crates/cnx-desktop/src/interactions/github_files.rs",
        "crates/cnx-desktop/src/interactions/workspace_tools.rs",
        "crates/cnx-desktop/src/interactions/ecosystem_review.rs",
        "crates/cnx-desktop/src/interactions/git_mcp_arena.rs",
        "crates/cnx-desktop/src/interactions/terminal_voice_swarm.rs",
        "crates/cnx-desktop/src/interactions/lsp_ops.rs",
        "crates/cnx-desktop/src/interactions/gh_devops_actions.rs",
        "crates/cnx-desktop/src/interactions/thread_ext_actions.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let panels_src =
        fs::read_to_string(root.join("crates/cnx-desktop/src/panels.rs")).expect("panels.rs");
    let panels_lines: Vec<&str> = panels_src.lines().collect();
    let panels_non_test_lines = panels_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(panels_lines.len());
    if panels_non_test_lines > 1200 {
        failures.push(format!(
            "crates/cnx-desktop/src/panels.rs non-test lines are {panels_non_test_lines} (expected <= 1200)"
        ));
    }

    let interactions_src = fs::read_to_string(root.join("crates/cnx-desktop/src/interactions.rs"))
        .expect("interactions.rs");
    let interactions_lines: Vec<&str> = interactions_src.lines().collect();
    let interactions_non_test_lines = interactions_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(interactions_lines.len());
    if interactions_non_test_lines > 1200 {
        failures.push(format!(
            "crates/cnx-desktop/src/interactions.rs non-test lines are {interactions_non_test_lines} (expected <= 1200)"
        ));
    }

    // 13. Phase 7-9 PiDesktopApp state decomposition & slim main.rs / ui_state / bootstrap/
    if root.join("crates/cnx-desktop/src/bootstrap.rs").exists() {
        failures.push(
            "legacy crates/cnx-desktop/src/bootstrap.rs still exists alongside bootstrap/".into(),
        );
    }
    for rel in [
        "crates/cnx-desktop/src/app_state.rs",
        "crates/cnx-desktop/src/ui_state.rs",
        "crates/cnx-desktop/src/bootstrap/mod.rs",
        "crates/cnx-desktop/src/bootstrap/caches.rs",
        "crates/cnx-desktop/src/bootstrap/state_init.rs",
        "crates/cnx-desktop/src/bootstrap/subscriptions.rs",
        "crates/cnx-desktop/src/bootstrap/startup_tasks.rs",
        "crates/cnx-desktop/src/bootstrap/workspace_init.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let main_src =
        fs::read_to_string(root.join("crates/cnx-desktop/src/main.rs")).expect("main.rs");
    let main_lines = main_src.lines().count();
    if main_lines > 550 {
        failures.push(format!(
            "crates/cnx-desktop/src/main.rs is {main_lines} lines (expected <= 550)"
        ));
    }

    let ws_init_src =
        fs::read_to_string(root.join("crates/cnx-desktop/src/bootstrap/workspace_init.rs"))
            .expect("bootstrap/workspace_init.rs");
    let ws_init_lines = ws_init_src.lines().count();
    if ws_init_lines > 650 {
        failures.push(format!(
            "crates/cnx-desktop/src/bootstrap/workspace_init.rs is {ws_init_lines} lines (expected <= 650)"
        ));
    }

    let app_fields = count_struct_fields(&root, "crates/cnx-desktop/src/main.rs", "PiDesktopApp");
    if app_fields > 90 {
        failures.push(format!(
            "PiDesktopApp has {app_fields} fields (expected <= 90)"
        ));
    }

    // 14. Phase 9 cnx-integrations codex_import modularization
    if root
        .join("crates/cnx-integrations/src/codex_import.rs")
        .exists()
    {
        failures.push(
            "legacy crates/cnx-integrations/src/codex_import.rs still exists alongside codex_import/".into(),
        );
    }
    for rel in [
        "crates/cnx-integrations/src/codex_import/mod.rs",
        "crates/cnx-integrations/src/codex_import/paths.rs",
        "crates/cnx-integrations/src/codex_import/discovery.rs",
        "crates/cnx-integrations/src/codex_import/loader.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let codex_import_src =
        fs::read_to_string(root.join("crates/cnx-integrations/src/codex_import/mod.rs"))
            .expect("codex_import/mod.rs");
    let codex_import_lines: Vec<&str> = codex_import_src.lines().collect();
    let codex_import_non_test_lines = codex_import_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(codex_import_lines.len());
    if codex_import_non_test_lines > 200 {
        failures.push(format!(
            "crates/cnx-integrations/src/codex_import/mod.rs non-test lines are {codex_import_non_test_lines} (expected <= 200)"
        ));
    }

    // 15. Phase 10 backend office/auth/provider_registry & desktop review/github panel modularization
    for (legacy_rel, mod_rel) in [
        (
            "crates/cnx-tools/src/tools/office.rs",
            "crates/cnx-tools/src/tools/office/mod.rs",
        ),
        (
            "crates/cnx-providers/src/auth.rs",
            "crates/cnx-providers/src/auth/mod.rs",
        ),
        (
            "crates/cnx-providers/src/provider_registry.rs",
            "crates/cnx-providers/src/provider_registry/mod.rs",
        ),
    ] {
        if root.join(legacy_rel).exists() {
            failures.push(format!(
                "legacy {legacy_rel} still exists alongside {mod_rel}"
            ));
        }
        if !root.join(mod_rel).exists() {
            failures.push(format!("{mod_rel} is missing"));
        }
    }
    for rel in [
        "crates/cnx-tools/src/tools/office/table.rs",
        "crates/cnx-tools/src/tools/office/docx.rs",
        "crates/cnx-tools/src/tools/office/slides.rs",
        "crates/cnx-tools/src/tools/office/pdf.rs",
        "crates/cnx-providers/src/auth/oauth.rs",
        "crates/cnx-providers/src/auth/jwt.rs",
        "crates/cnx-providers/src/auth/store.rs",
        "crates/cnx-providers/src/provider_registry/mutations.rs",
        "crates/cnx-providers/src/provider_registry/resolution.rs",
        "crates/cnx-providers/src/provider_registry/import.rs",
        "crates/cnx-providers/src/provider_registry/store.rs",
        "crates/cnx-desktop/src/panels/review_toolbar.rs",
        "crates/cnx-desktop/src/panels/review_file_pane.rs",
        "crates/cnx-desktop/src/panels/review_git_footer.rs",
        "crates/cnx-desktop/src/panels/review_git_tools.rs",
        "crates/cnx-desktop/src/panels/review_inspector.rs",
        "crates/cnx-desktop/src/panels/review_layout.rs",
        "crates/cnx-desktop-kernel/src/trajectory_model.rs",
        "crates/cnx-desktop/src/workbench/thread_outline.rs",
        "crates/cnx-desktop/src/panels/github_prs.rs",
        "crates/cnx-desktop/src/panels/github_actions.rs",
        "crates/cnx-desktop/src/panels/github_tools.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }

    let non_test_line_count = |rel: &str| -> usize {
        let src = fs::read_to_string(root.join(rel)).unwrap_or_default();
        let lines: Vec<&str> = src.lines().collect();
        lines
            .iter()
            .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
            .unwrap_or(lines.len())
    };
    let office_non_test_lines = non_test_line_count("crates/cnx-tools/src/tools/office/mod.rs");
    if office_non_test_lines > 500 {
        failures.push(format!(
            "crates/cnx-tools/src/tools/office/mod.rs non-test lines are {office_non_test_lines} (expected <= 500)"
        ));
    }
    let auth_non_test_lines = non_test_line_count("crates/cnx-providers/src/auth/mod.rs");
    if auth_non_test_lines > 400 {
        failures.push(format!(
            "crates/cnx-providers/src/auth/mod.rs non-test lines are {auth_non_test_lines} (expected <= 400)"
        ));
    }
    let registry_non_test_lines =
        non_test_line_count("crates/cnx-providers/src/provider_registry/mod.rs");
    if registry_non_test_lines > 450 {
        failures.push(format!(
            "crates/cnx-providers/src/provider_registry/mod.rs non-test lines are {registry_non_test_lines} (expected <= 450)"
        ));
    }
    let review_view_lines =
        fs::read_to_string(root.join("crates/cnx-desktop/src/panels/review_view.rs"))
            .expect("panels/review_view.rs")
            .lines()
            .count();
    if review_view_lines > 400 {
        failures.push(format!(
            "crates/cnx-desktop/src/panels/review_view.rs is {review_view_lines} lines (expected <= 400)"
        ));
    }
    let github_panel_lines =
        fs::read_to_string(root.join("crates/cnx-desktop/src/panels/github_panel.rs"))
            .expect("panels/github_panel.rs")
            .lines()
            .count();
    if github_panel_lines > 350 {
        failures.push(format!(
            "crates/cnx-desktop/src/panels/github_panel.rs is {github_panel_lines} lines (expected <= 350)"
        ));
    }

    // 16. Phase 11: cnx-policy crate extraction, codex_plugins submodule split, and workbench views/composer splits
    for rel in [
        "crates/cnx-policy/src/lib.rs",
        "crates/cnx-policy/src/audit_log.rs",
        "crates/cnx-policy/src/codex_rules.rs",
        "crates/cnx-policy/src/dlp.rs",
        "crates/cnx-policy/src/hooks.rs",
        "crates/cnx-policy/src/output_spool.rs",
        "crates/cnx-policy/src/runtime.rs",
        "crates/cnx-integrations/src/cli_handoff.rs",
        "crates/cnx-integrations/src/codex_plugins/mod.rs",
        "crates/cnx-integrations/src/codex_plugins/discovery.rs",
        "crates/cnx-integrations/src/codex_plugins/sync.rs",
        "crates/cnx-integrations/src/codex_plugins/migration.rs",
        "crates/cnx-desktop/src/workbench/skills_view.rs",
        "crates/cnx-desktop/src/workbench/automations_view.rs",
        "crates/cnx-desktop/src/workbench/composer_banners.rs",
        "crates/cnx-desktop/src/workbench/composer_attachments.rs",
        "crates/cnx-desktop/src/workbench/composer_footer.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let codex_plugins_non_test_lines =
        non_test_line_count("crates/cnx-integrations/src/codex_plugins/mod.rs");
    if codex_plugins_non_test_lines > 280 {
        failures.push(format!(
            "crates/cnx-integrations/src/codex_plugins/mod.rs non-test lines are {codex_plugins_non_test_lines} (expected <= 280)"
        ));
    }
    let workbench_views_lines =
        fs::read_to_string(root.join("crates/cnx-desktop/src/workbench/views.rs"))
            .expect("workbench/views.rs")
            .lines()
            .count();
    if workbench_views_lines > 680 {
        failures.push(format!(
            "crates/cnx-desktop/src/workbench/views.rs is {workbench_views_lines} lines (expected <= 680)"
        ));
    }
    let workbench_composer_lines =
        fs::read_to_string(root.join("crates/cnx-desktop/src/workbench/composer.rs"))
            .expect("workbench/composer.rs")
            .lines()
            .count();
    if workbench_composer_lines > 450 {
        failures.push(format!(
            "crates/cnx-desktop/src/workbench/composer.rs is {workbench_composer_lines} lines (expected <= 450)"
        ));
    }

    // 17. Phase 12: cnx-harness & cnx-workspace crates and promoted protocol primitives
    for rel in [
        "crates/cnx-harness/src/lib.rs",
        "crates/cnx-harness/src/harness.rs",
        "crates/cnx-harness/src/pi_harness.rs",
        "crates/cnx-harness/src/headless.rs",
        "crates/cnx-harness/src/mcp_server.rs",
        "crates/cnx-workspace/src/lib.rs",
        "crates/cnx-workspace/src/file_browser/mod.rs",
        "crates/cnx-workspace/src/review/mod.rs",
        "crates/cnx-workspace/src/review/ai_review.rs",
        "crates/cnx-workspace/src/github/mod.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let proto_util_src = fs::read_to_string(root.join("crates/cnx-protocol/src/util.rs"))
        .expect("cnx-protocol/util.rs");
    if !proto_util_src.contains("pub fn validate_json_against_schema") {
        failures
            .push("cnx-protocol/src/util.rs missing pub fn validate_json_against_schema".into());
    }
    let proto_types_src = fs::read_to_string(root.join("crates/cnx-protocol/src/types.rs"))
        .expect("cnx-protocol/types.rs");
    if !proto_types_src.contains("pub enum AutomationTriggerKind") {
        failures.push("cnx-protocol/src/types.rs missing pub enum AutomationTriggerKind".into());
    }

    // 18. Phase 13: desktop files_panel, sidebar, message, workflow_view, and automation_ui splits
    for rel in [
        "crates/cnx-desktop/src/panels/files_tree.rs",
        "crates/cnx-desktop/src/panels/files_preview.rs",
        "crates/cnx-desktop/src/panels/files_tools.rs",
        "crates/cnx-desktop/src/workbench/sidebar_projects.rs",
        "crates/cnx-desktop/src/workbench/sidebar_search.rs",
        "crates/cnx-desktop/src/workbench/message_content.rs",
        "crates/cnx-desktop/src/workbench/message_actions.rs",
        "crates/cnx-desktop/src/workbench/message_parts.rs",
        "crates/cnx-desktop/src/workflow_view/timeline.rs",
        "crates/cnx-desktop/src/workflow_view/nodes.rs",
        "crates/cnx-desktop/src/workflow_view/badges.rs",
        "crates/cnx-desktop/src/automation_ui/permissions.rs",
        "crates/cnx-desktop/src/automation_ui/mcp_extensions.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let files_panel_lines =
        fs::read_to_string(root.join("crates/cnx-desktop/src/panels/files_panel.rs"))
            .expect("panels/files_panel.rs")
            .lines()
            .count();
    if files_panel_lines > 200 {
        failures.push(format!(
            "crates/cnx-desktop/src/panels/files_panel.rs is {files_panel_lines} lines (expected <= 200)"
        ));
    }
    let sidebar_lines =
        fs::read_to_string(root.join("crates/cnx-desktop/src/workbench/sidebar.rs"))
            .expect("workbench/sidebar.rs")
            .lines()
            .count();
    if sidebar_lines > 600 {
        failures.push(format!(
            "crates/cnx-desktop/src/workbench/sidebar.rs is {sidebar_lines} lines (expected <= 600)"
        ));
    }
    let message_lines =
        fs::read_to_string(root.join("crates/cnx-desktop/src/workbench/message.rs"))
            .expect("workbench/message.rs")
            .lines()
            .count();
    if message_lines > 350 {
        failures.push(format!(
            "crates/cnx-desktop/src/workbench/message.rs is {message_lines} lines (expected <= 350)"
        ));
    }
    let workflow_view_non_test_lines =
        non_test_line_count("crates/cnx-desktop/src/workflow_view.rs");
    if workflow_view_non_test_lines > 580 {
        failures.push(format!(
            "crates/cnx-desktop/src/workflow_view.rs non-test lines are {workflow_view_non_test_lines} (expected <= 580)"
        ));
    }
    let automation_ui_non_test_lines =
        non_test_line_count("crates/cnx-desktop/src/automation_ui.rs");
    if automation_ui_non_test_lines > 480 {
        failures.push(format!(
            "crates/cnx-desktop/src/automation_ui.rs non-test lines are {automation_ui_non_test_lines} (expected <= 480)"
        ));
    }

    // 19. Phase 14: final PiDesktopApp domain state structs in ui_state.rs
    let ui_state_src = fs::read_to_string(root.join("crates/cnx-desktop/src/ui_state.rs"))
        .expect("crates/cnx-desktop/src/ui_state.rs");
    for sym in [
        "struct ScrollUiState",
        "struct OverlayUiState",
        "struct TranscriptUiState",
        "struct NativePlatformState",
        "struct WorkspaceIndexState",
        "struct PersistenceState",
    ] {
        if !ui_state_src.contains(sym) {
            failures.push(format!(
                "crates/cnx-desktop/src/ui_state.rs missing `{sym}`"
            ));
        }
    }

    // 20. Zero-WebView architectural guardrail: strictly forbid embedded WebViews / WebKit / WebView2 / wry
    if root
        .join("crates/cnx-desktop/src/native_webview.rs")
        .exists()
    {
        failures.push(
            "crates/cnx-desktop/src/native_webview.rs must not exist (Zero-WebView policy)".into(),
        );
    }
    if !root
        .join("crates/cnx-desktop-workspace-tools/src/cdp_canvas.rs")
        .exists()
    {
        failures.push(
            "crates/cnx-desktop-workspace-tools/src/cdp_canvas.rs pure-GPUI CDP browser canvas is missing".into(),
        );
    }
    let mut all_crate_rs = Vec::new();
    collect_rs_files(&root.join("crates"), &mut all_crate_rs);
    let forbidden_webview_tokens = [
        "WKWebView",
        "WebKit2",
        "webkit2gtk",
        "WebView2",
        "CoreWebView2",
        "System.Windows.Forms.WebBrowser",
        "msedge --app",
        "tauri_runtime_wry",
        "native_webview",
    ];
    for rs_file in &all_crate_rs {
        if rs_file.ends_with("crates/cnx-protocol/tests/architecture_guardrails.rs") {
            continue;
        }
        let text = fs::read_to_string(rs_file).unwrap_or_default();
        for tok in forbidden_webview_tokens {
            if text.contains(tok) {
                let rel = rs_file.strip_prefix(&root).unwrap_or(rs_file);
                failures.push(format!(
                    "{} contains forbidden WebView token `{tok}`",
                    rel.display()
                ));
            }
        }
    }
    if let Ok(entries) = fs::read_dir(root.join("crates")) {
        for entry in entries.flatten() {
            let cargo_toml = entry.path().join("Cargo.toml");
            if let Ok(toml_src) = fs::read_to_string(&cargo_toml) {
                for dep_tok in ["wry", "webkit2gtk", "webview2", "tauri", "cef"] {
                    let has_dep = toml_src.lines().any(|line| {
                        let t = line.trim_start();
                        !t.starts_with('#')
                            && (t.starts_with(&format!("{dep_tok} "))
                                || t.starts_with(&format!("{dep_tok}=")))
                    });
                    if has_dep {
                        let rel = cargo_toml.strip_prefix(&root).unwrap_or(&cargo_toml);
                        failures.push(format!(
                            "{} depends on forbidden WebView crate `{dep_tok}`",
                            rel.display()
                        ));
                    }
                }
            }
        }
    }

    // 21. Stage 0 & Stage 1 desktop kernel foundation: typed StateSlot, DomainRenderEpochs,
    //     KernelEffect / narrow host traits, pure-leaf zero-upward-ref modules, and host bridge
    for rel in [
        "crates/cnx-desktop-kernel/src/lib.rs",
        "crates/cnx-desktop-kernel/src/epochs.rs",
        "crates/cnx-desktop-kernel/src/slots.rs",
        "crates/cnx-desktop-kernel/src/effects.rs",
        "crates/cnx-desktop/src/kernel_host.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    if !proto_types_src.contains("pub enum ThemePreference") {
        failures.push("cnx-protocol/src/types.rs missing pub enum ThemePreference".into());
    }
    let kernel_slots_src =
        fs::read_to_string(root.join("crates/cnx-desktop-kernel/src/slots.rs")).unwrap_or_default();
    for sym in [
        "pub trait StateSlot",
        "pub struct SlotKey",
        "pub struct ExtensionStateSlots",
    ] {
        if !kernel_slots_src.contains(sym) {
            failures.push(format!("cnx-desktop-kernel/src/slots.rs missing `{sym}`"));
        }
    }
    let kernel_effects_src =
        fs::read_to_string(root.join("crates/cnx-desktop-kernel/src/effects.rs"))
            .unwrap_or_default();
    for sym in [
        "pub enum KernelEffect",
        "pub struct ShellSnapshot",
        "pub struct ShellKernel",
        "pub trait HostEffectSink",
        "pub trait DesktopHost",
    ] {
        if !kernel_effects_src.contains(sym) {
            failures.push(format!("cnx-desktop-kernel/src/effects.rs missing `{sym}`"));
        }
    }
    let kernel_host_src =
        fs::read_to_string(root.join("crates/cnx-desktop/src/kernel_host.rs")).unwrap_or_default();
    for sym in [
        "struct KernelBridgeState",
        "struct SplitDesktopHost",
        "fn sync_shell_kernel",
        "fn flush_kernel_effects",
    ] {
        if !kernel_host_src.contains(sym) {
            failures.push(format!("cnx-desktop/src/kernel_host.rs missing `{sym}`"));
        }
    }
    for pure_leaf in [
        "crates/cnx-desktop-kernel/src/epochs.rs",
        "crates/cnx-desktop-kernel/src/extension_slots.rs",
        "crates/cnx-desktop-kernel/src/frame_telemetry.rs",
        "crates/cnx-desktop-kernel/src/inline_annotations.rs",
        "crates/cnx-desktop-kernel/src/syntax.rs",
        "crates/cnx-desktop-kernel/src/theme.rs",
        "crates/cnx-desktop-kernel/src/toast_stack.rs",
        "crates/cnx-desktop-kernel/src/trajectory_model.rs",
        "crates/cnx-desktop-kernel/src/transcript_scroll.rs",
        "crates/cnx-desktop-kernel/src/ui_action.rs",
        "crates/cnx-desktop-kernel/src/usage_stats_model.rs",
        "crates/cnx-desktop-kernel/src/widget_state_model.rs",
    ] {
        let leaf_src = fs::read_to_string(root.join(pure_leaf)).unwrap_or_default();
        let refs = extract_crate_refs(&leaf_src);
        if !refs.is_empty() {
            failures.push(format!(
                "pure-leaf {pure_leaf} must contain 0 `crate::` references, found {refs:?}"
            ));
        }
    }

    // 22. Stage 2 desktop terminal sub-crate extraction: pty_terminal, terminal_split,
    //     TerminalUiState slot, TerminalDrawerView, and TerminalHost decoupling
    for rel in [
        "crates/cnx-desktop-terminal/src/lib.rs",
        "crates/cnx-desktop-terminal/src/pty_terminal.rs",
        "crates/cnx-desktop-terminal/src/terminal_split.rs",
        "crates/cnx-desktop-terminal/src/state.rs",
        "crates/cnx-desktop-terminal/src/drawer_view.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let term_state_src = fs::read_to_string(root.join("crates/cnx-desktop-terminal/src/state.rs"))
        .unwrap_or_default();
    for sym in [
        "pub struct TerminalUiState",
        "impl StateSlot for TerminalUiState",
        "pub fn dispatch_nonzero_exit_triage",
        "pub fn dispatch_terminal_fix_request",
        "pub fn dispatch_compiler_file_jump",
    ] {
        if !term_state_src.contains(sym) {
            failures.push(format!("cnx-desktop-terminal/src/state.rs missing `{sym}`"));
        }
    }
    let term_drawer_src =
        fs::read_to_string(root.join("crates/cnx-desktop-terminal/src/drawer_view.rs"))
            .unwrap_or_default();
    for sym in [
        "pub trait TerminalDrawerHost",
        "pub struct TerminalDrawerView",
    ] {
        if !term_drawer_src.contains(sym) {
            failures.push(format!(
                "cnx-desktop-terminal/src/drawer_view.rs missing `{sym}`"
            ));
        }
    }
    for term_leaf in [
        "crates/cnx-desktop-terminal/src/pty_terminal.rs",
        "crates/cnx-desktop-terminal/src/terminal_split.rs",
    ] {
        let leaf_src = fs::read_to_string(root.join(term_leaf)).unwrap_or_default();
        let refs = extract_crate_refs(&leaf_src);
        if !refs.is_empty() {
            failures.push(format!(
                "pure-leaf {term_leaf} must contain 0 `crate::` references, found {refs:?}"
            ));
        }
    }

    // 23. Stage 3 desktop settings sub-crate extraction: 8 DOMAIN_SETTINGS StateSlot structs,
    //     pure-leaf navigation & motion controls, SettingsPaneView, and SettingsHost decoupling
    for rel in [
        "crates/cnx-desktop-settings/src/lib.rs",
        "crates/cnx-desktop-settings/src/navigation.rs",
        "crates/cnx-desktop-settings/src/buttons.rs",
        "crates/cnx-desktop-settings/src/field_motion.rs",
        "crates/cnx-desktop-settings/src/select_motion.rs",
        "crates/cnx-desktop-settings/src/command_motion.rs",
        "crates/cnx-desktop-settings/src/search_index.rs",
        "crates/cnx-desktop-settings/src/state.rs",
        "crates/cnx-desktop-settings/src/pane_view.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let settings_state_src =
        fs::read_to_string(root.join("crates/cnx-desktop-settings/src/state.rs"))
            .unwrap_or_default();
    for sym in [
        "pub struct SettingsUiState",
        "pub struct ProviderUiState",
        "pub struct AgentConfigState",
        "pub struct CodexImportState",
        "pub struct SyncRemoteState",
        "pub struct McpUiState",
        "pub struct PolicyHooksState",
        "pub struct CodexEcosystemState",
        "pub fn dispatch_close_settings",
        "pub fn dispatch_select_settings_section",
        "pub fn dispatch_set_expert_mode",
        "pub fn dispatch_jump_to_search_entry",
        "pub fn dispatch_reload_mcp_server",
    ] {
        if !settings_state_src.contains(sym) {
            failures.push(format!("cnx-desktop-settings/src/state.rs missing `{sym}`"));
        }
    }
    let settings_pane_src =
        fs::read_to_string(root.join("crates/cnx-desktop-settings/src/pane_view.rs"))
            .unwrap_or_default();
    for sym in ["pub trait SettingsPaneHost", "pub struct SettingsPaneView"] {
        if !settings_pane_src.contains(sym) {
            failures.push(format!(
                "cnx-desktop-settings/src/pane_view.rs missing `{sym}`"
            ));
        }
    }
    for settings_leaf in [
        "crates/cnx-desktop-settings/src/navigation.rs",
        "crates/cnx-desktop-settings/src/buttons.rs",
        "crates/cnx-desktop-settings/src/field_motion.rs",
        "crates/cnx-desktop-settings/src/select_motion.rs",
    ] {
        let leaf_src = fs::read_to_string(root.join(settings_leaf)).unwrap_or_default();
        let refs = extract_crate_refs(&leaf_src);
        if !refs.is_empty() {
            failures.push(format!(
                "pure-leaf {settings_leaf} must contain 0 `crate::` references, found {refs:?}"
            ));
        }
    }

    // 24. Stage 4a desktop review sub-crate extraction: DOMAIN_REVIEW StateSlot structs,
    //     pure-leaf diff/PR helpers, ReviewPaneView, and ReviewHost decoupling
    for rel in [
        "crates/cnx-desktop-review/src/lib.rs",
        "crates/cnx-desktop-review/src/diff_model.rs",
        "crates/cnx-desktop-review/src/state.rs",
        "crates/cnx-desktop-review/src/pane_view.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let review_state_src =
        fs::read_to_string(root.join("crates/cnx-desktop-review/src/state.rs")).unwrap_or_default();
    for sym in [
        "pub struct GitHubInputs",
        "pub struct GitHubState",
        "pub struct GitToolsState",
        "pub struct ReviewUiState",
        "impl StateSlot for GitHubState",
        "impl StateSlot for GitToolsState",
        "impl StateSlot for ReviewUiState",
        "pub fn dispatch_switch_code_review_host",
        "pub fn dispatch_select_code_review_inbox_section",
        "pub fn dispatch_send_review_comments_to_agent",
        "pub fn dispatch_record_recent_pr",
    ] {
        if !review_state_src.contains(sym) {
            failures.push(format!("cnx-desktop-review/src/state.rs missing `{sym}`"));
        }
    }
    let review_pane_src =
        fs::read_to_string(root.join("crates/cnx-desktop-review/src/pane_view.rs"))
            .unwrap_or_default();
    for sym in ["pub trait ReviewPaneHost", "pub struct ReviewPaneView"] {
        if !review_pane_src.contains(sym) {
            failures.push(format!(
                "cnx-desktop-review/src/pane_view.rs missing `{sym}`"
            ));
        }
    }
    let review_leaf_src =
        fs::read_to_string(root.join("crates/cnx-desktop-review/src/diff_model.rs"))
            .unwrap_or_default();
    let review_leaf_refs = extract_crate_refs(&review_leaf_src);
    if !review_leaf_refs.is_empty() {
        failures.push(format!(
            "pure-leaf crates/cnx-desktop-review/src/diff_model.rs must contain 0 `crate::` references, found {review_leaf_refs:?}"
        ));
    }

    println!("cnx-protocol SCCs: {proto_sccs}");
    println!("cnx-providers SCCs: {providers_sccs}");
    println!("cnx-sandbox SCCs: {sandbox_sccs}");
    println!("cnx-mcp SCCs: {mcp_sccs}");
    println!("cnx-tools SCCs: {tools_sccs}");
    println!("cnx-policy SCCs: {policy_sccs}");
    println!("cnx-integrations SCCs: {integrations_sccs}");
    println!("cnx-runtime SCCs: {core_sccs}");
    println!("cnx-workspace SCCs: {workspace_sccs}");
    println!("cnx-harness SCCs: {harness_sccs}");
    println!("cnx-app SCCs: {app_sccs}");
    println!("cnx-cli SCCs: {cli_sccs}");
    println!("cnx-oem SCCs: {oem_sccs}");
    println!("cnx-desktop-kernel SCCs: {desktop_kernel_sccs}");
    println!("cnx-desktop-terminal SCCs: {desktop_terminal_sccs}");
    println!("cnx-desktop-settings SCCs: {desktop_settings_sccs}");
    // 25. Stage 4b desktop workspace-tools sub-crate extraction: cdp_canvas pure leaf,
    //     DOMAIN_REVIEW FileDevToolsState/WorkspaceOpsState/DevPreviewState slots, and WorkspaceToolsHost decoupling
    for rel in [
        "crates/cnx-desktop-workspace-tools/src/lib.rs",
        "crates/cnx-desktop-workspace-tools/src/cdp_canvas.rs",
        "crates/cnx-desktop-workspace-tools/src/state.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let ws_tools_state_src =
        fs::read_to_string(root.join("crates/cnx-desktop-workspace-tools/src/state.rs"))
            .unwrap_or_default();
    for sym in [
        "pub struct FileDevToolsState",
        "pub struct OpenFileTab",
        "pub struct WorkspaceOpsState",
        "pub struct DevPreviewInputs",
        "pub struct DevPreviewState",
        "impl StateSlot for FileDevToolsState",
        "impl StateSlot for WorkspaceOpsState",
        "impl StateSlot for DevPreviewState",
        "pub fn dispatch_attach_dom_source",
        "pub fn dispatch_open_or_focus_file_tab",
        "pub fn dispatch_close_file_tab",
        "pub fn dispatch_record_preview_pin_location",
    ] {
        if !ws_tools_state_src.contains(sym) {
            failures.push(format!(
                "cnx-desktop-workspace-tools/src/state.rs missing `{sym}`"
            ));
        }
    }
    let cdp_leaf_src =
        fs::read_to_string(root.join("crates/cnx-desktop-workspace-tools/src/cdp_canvas.rs"))
            .unwrap_or_default();
    let cdp_leaf_refs = extract_crate_refs(&cdp_leaf_src);
    if !cdp_leaf_refs.is_empty() {
        failures.push(format!(
            "pure-leaf crates/cnx-desktop-workspace-tools/src/cdp_canvas.rs must contain 0 `crate::` references, found {cdp_leaf_refs:?}"
        ));
    }

    // 26. Stage 5 desktop workflows sub-crate extraction: AutomationState and SkillPromptState
    //     slots and WorkflowsHost-decoupled dispatchers
    for rel in [
        "crates/cnx-desktop-workflows/src/lib.rs",
        "crates/cnx-desktop-workflows/src/state.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let wf_state_src = fs::read_to_string(root.join("crates/cnx-desktop-workflows/src/state.rs"))
        .unwrap_or_default();
    for sym in [
        "pub struct AutomationState",
        "pub struct AutomationInputs",
        "pub struct SkillPromptState",
        "pub struct SkillPromptInputs",
        "impl StateSlot for AutomationState",
        "impl StateSlot for SkillPromptState",
        "pub fn dispatch_select_automations_tab",
        "pub fn dispatch_set_skills_tab",
        "pub fn dispatch_toggle_skill_disabled",
        "pub fn dispatch_stage_prompt_template",
    ] {
        if !wf_state_src.contains(sym) {
            failures.push(format!(
                "cnx-desktop-workflows/src/state.rs missing `{sym}`"
            ));
        }
    }

    println!("cnx-desktop-review SCCs: {desktop_review_sccs}");
    println!("cnx-desktop-workspace-tools SCCs: {desktop_workspace_tools_sccs}");
    println!("cnx-desktop-workflows SCCs: {desktop_workflows_sccs}");
    println!("cnx-desktop SCCs: {desktop_sccs}");
    println!("cnx-sandboxd SCCs: {daemon_sccs}");
    println!("cnx-relayd SCCs: {relayd_sccs}");
    println!("cnx-mcp/src/lib.rs lines: {mcp_lines}");
    println!("agent/mod.rs run_turn_inner lines: {run_turn_lines}");
    println!("agent/mod.rs non-test lines: {agent_non_test_lines}");
    println!("cnx-desktop/src/settings.rs lines: {settings_lines}");
    println!("cnx-desktop/src/workbench.rs non-test lines: {workbench_non_test_lines}");
    println!("cnx-desktop/src/execution.rs non-test lines: {execution_non_test_lines}");
    println!("cnx-workspace/src/review/mod.rs non-test lines: {review_non_test_lines}");
    println!("cnx-workspace/src/file_browser/mod.rs non-test lines: {fb_non_test_lines}");
    println!("cnx-desktop/src/panels.rs non-test lines: {panels_non_test_lines}");
    println!("cnx-desktop/src/interactions.rs non-test lines: {interactions_non_test_lines}");
    println!("cnx-desktop/src/main.rs lines: {main_lines}");
    println!("cnx-desktop/src/bootstrap/workspace_init.rs lines: {ws_init_lines}");
    println!(
        "cnx-integrations/src/codex_import/mod.rs non-test lines: {codex_import_non_test_lines}"
    );
    println!(
        "cnx-integrations/src/codex_plugins/mod.rs non-test lines: {codex_plugins_non_test_lines}"
    );
    println!("cnx-tools/src/tools/office/mod.rs non-test lines: {office_non_test_lines}");
    println!("cnx-providers/src/auth/mod.rs non-test lines: {auth_non_test_lines}");
    println!(
        "cnx-providers/src/provider_registry/mod.rs non-test lines: {registry_non_test_lines}"
    );
    println!("cnx-desktop/src/panels/review_view.rs lines: {review_view_lines}");
    println!("cnx-desktop/src/panels/github_panel.rs lines: {github_panel_lines}");
    println!("crates/cnx-desktop/src/workbench/views.rs lines: {workbench_views_lines}");
    println!("crates/cnx-desktop/src/workbench/composer.rs lines: {workbench_composer_lines}");
    println!("crates/cnx-desktop/src/panels/files_panel.rs lines: {files_panel_lines}");
    println!("crates/cnx-desktop/src/workbench/sidebar.rs lines: {sidebar_lines}");
    println!("crates/cnx-desktop/src/workbench/message.rs lines: {message_lines}");
    println!(
        "crates/cnx-desktop/src/workflow_view.rs non-test lines: {workflow_view_non_test_lines}"
    );
    println!(
        "crates/cnx-desktop/src/automation_ui.rs non-test lines: {automation_ui_non_test_lines}"
    );
    println!("Tracked baseline -> PiDesktopApp fields: {app_fields}");

    // 27. OEM Vendor-Neutral Cleanliness & Companion Manifest SSOT Guardrails
    let companions_manifest = root.join("oem/companions.toml");
    if !companions_manifest.is_file() {
        failures.push("oem/companions.toml companion SSOT manifest is missing".into());
    }
    let forbidden_vendor_default_tokens =
        ["token.sensenova.cn", "SENSENOVA_API_KEY", "\"sensenova-6.8"];
    for rs_file in &all_crate_rs {
        let rel = rs_file.strip_prefix(&root).unwrap_or(rs_file);
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.contains("/tests/") || rel_str.starts_with("crates/cnx-protocol/tests/") {
            continue;
        }
        let text = fs::read_to_string(rs_file).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let prod_end = lines
            .iter()
            .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
            .unwrap_or(lines.len());
        let prod_text: String = lines[..prod_end]
            .iter()
            .filter(|l| !l.trim_start().starts_with("//"))
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
        for tok in forbidden_vendor_default_tokens {
            if prod_text.contains(tok) {
                failures.push(format!(
                    "{} non-test production code contains forbidden hardcoded vendor token `{tok}`",
                    rel.display()
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "Architecture check FAILED:\n  - {}",
        failures.join("\n  - ")
    );
}
