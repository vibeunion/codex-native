use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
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
        "crates/pi-protocol",
        "pi-protocol",
        &[
            "reqwest",
            "rusqlite",
            "gpui",
            "pi-providers",
            "pi-sandbox",
            "pi-mcp",
            "pi-agent-core",
            "pi-desktop",
        ],
        &mut failures,
    );
    let providers_sccs = check_crate_isolation(
        &root,
        "crates/pi-providers",
        "pi-providers",
        &[
            "pi-sandbox",
            "pi-mcp",
            "pi-agent-core",
            "pi-desktop",
            "gpui",
            "rusqlite",
        ],
        &mut failures,
    );
    let sandbox_sccs = check_crate_isolation(
        &root,
        "crates/pi-sandbox",
        "pi-sandbox",
        &["pi-mcp", "pi-agent-core", "pi-desktop", "gpui", "rusqlite"],
        &mut failures,
    );
    let mcp_sccs = check_crate_isolation(
        &root,
        "crates/pi-mcp",
        "pi-mcp",
        &[
            "pi-sandbox",
            "pi-agent-core",
            "pi-desktop",
            "gpui",
            "rusqlite",
        ],
        &mut failures,
    );

    let tools_sccs = check_crate_isolation(
        &root,
        "crates/pi-tools",
        "pi-tools",
        &[
            "pi-integrations",
            "pi-mcp",
            "pi-agent-core",
            "pi-desktop",
            "gpui",
        ],
        &mut failures,
    );
    let policy_sccs = check_crate_isolation(
        &root,
        "crates/pi-policy",
        "pi-policy",
        &[
            "pi-integrations",
            "pi-agent-core",
            "pi-app",
            "pi-cli",
            "pi-desktop",
            "gpui",
            "rusqlite",
            "reqwest",
        ],
        &mut failures,
    );
    let integrations_sccs = check_crate_isolation(
        &root,
        "crates/pi-integrations",
        "pi-integrations",
        &["pi-agent-core", "pi-desktop", "gpui"],
        &mut failures,
    );

    // 2. Application & CLI layer crates (`pi-app`, `pi-cli`) and `pi-agent-core`: 0 SCCs & strict boundaries
    let core_sccs = check_crate_isolation(
        &root,
        "crates/pi-agent-core",
        "pi-agent-core",
        &["gpui", "rusqlite", "xcap", "image", "nsh-core"],
        &mut failures,
    );
    let workspace_sccs = check_crate_isolation(
        &root,
        "crates/pi-workspace",
        "pi-workspace",
        &[
            "pi-agent-core",
            "pi-harness",
            "pi-app",
            "pi-cli",
            "pi-desktop",
            "pi-tools",
            "pi-mcp",
            "gpui",
        ],
        &mut failures,
    );
    let harness_sccs = check_crate_isolation(
        &root,
        "crates/pi-harness",
        "pi-harness",
        &["pi-app", "pi-cli", "pi-desktop", "gpui", "rusqlite"],
        &mut failures,
    );
    let app_sccs = check_crate_isolation(
        &root,
        "crates/pi-app",
        "pi-app",
        &[
            "gpui",
            "gpui-kit",
            "pi-harness",
            "pi-desktop",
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
        "crates/pi-cli",
        "pi-cli",
        &["gpui", "gpui-kit", "pi-desktop"],
        &mut failures,
    );
    let daemon_sccs = check_crate_isolation(
        &root,
        "crates/codex-sandbox-daemon",
        "codex-sandbox-daemon",
        &["gpui", "gpui-kit", "pi-desktop", "pi-app"],
        &mut failures,
    );
    for legacy_rel in [
        "crates/pi-agent-core/src/audit_log.rs",
        "crates/pi-agent-core/src/auth.rs",
        "crates/pi-agent-core/src/cli_handoff.rs",
        "crates/pi-agent-core/src/codex_plugins.rs",
        "crates/pi-agent-core/src/codex_rules.rs",
        "crates/pi-agent-core/src/dlp.rs",
        "crates/pi-agent-core/src/harness.rs",
        "crates/pi-agent-core/src/headless.rs",
        "crates/pi-agent-core/src/hooks.rs",
        "crates/pi-agent-core/src/mcp_server.rs",
        "crates/pi-agent-core/src/output_spool.rs",
        "crates/pi-agent-core/src/pi_harness.rs",
        "crates/pi-agent-core/src/provider.rs",
        "crates/pi-agent-core/src/runtime.rs",
        "crates/pi-agent-core/src/sandbox.rs",
        "crates/pi-agent-core/src/mcp/mod.rs",
        "crates/pi-agent-core/src/session.rs",
        "crates/pi-agent-core/src/tools/mod.rs",
        "crates/pi-agent-core/src/agent_config.rs",
        "crates/pi-agent-core/src/bin",
        "crates/pi-app/src/file_browser",
        "crates/pi-app/src/github",
        "crates/pi-app/src/review",
        "crates/pi-desktop/src/agentconfig_links.rs",
        "crates/pi-desktop/src/agentconfig_sources.rs",
        "crates/pi-desktop/src/codex_import.rs",
        "crates/pi-desktop/src/desktop_state.rs",
        "crates/pi-desktop/src/file_browser.rs",
        "crates/pi-desktop/src/fts_index.rs",
        "crates/pi-desktop/src/github.rs",
        "crates/pi-desktop/src/i18n.rs",
        "crates/pi-desktop/src/review.rs",
        "crates/pi-desktop/src/session_store.rs",
        "crates/pi-desktop/src/task_state.rs",
        "crates/pi-desktop/src/workspace_trust.rs",
        "crates/pi-desktop/src/workspace_watch.rs",
    ] {
        if root.join(legacy_rel).exists() {
            failures.push(format!(
                "legacy path {legacy_rel} still exists after crate extraction"
            ));
        }
    }

    // 3. pi-desktop: 0 SCCs and no direct rusqlite persistence dependency
    let desktop_sccs = check_crate_isolation(
        &root,
        "crates/pi-desktop",
        "pi-desktop",
        &["rusqlite", "pi-harness"],
        &mut failures,
    );

    // 4. pi-mcp facade line cap
    let mcp_src = fs::read_to_string(root.join("crates/pi-mcp/src/lib.rs"))
        .expect("crates/pi-mcp/src/lib.rs");
    let mcp_lines = mcp_src.lines().count();
    if mcp_lines > 200 {
        failures.push(format!(
            "crates/pi-mcp/src/lib.rs is {mcp_lines} lines (expected <= 200)"
        ));
    }

    // 5. codex-sandbox-daemon uses pi_protocol::sandbox_api without duplicate CreateSandboxBody
    let daemon_src = fs::read_to_string(root.join("crates/codex-sandbox-daemon/src/lib.rs"))
        .expect("codex-sandbox-daemon lib.rs");
    if daemon_src.contains("struct CreateSandboxBody") {
        failures
            .push("codex-sandbox-daemon still defines duplicate struct CreateSandboxBody".into());
    }
    if !daemon_src.contains("pi_protocol::sandbox_api") {
        failures.push("codex-sandbox-daemon does not import pi_protocol::sandbox_api".into());
    }

    // 6. WireProvider & WireStreamDecoder traits in pi-providers and removal of legacy stream decoders
    let wire_path = root.join("crates/pi-providers/src/provider/wire.rs");
    if !wire_path.exists() {
        failures.push("crates/pi-providers/src/provider/wire.rs is missing".into());
    } else {
        let wire_src = fs::read_to_string(&wire_path).expect("provider/wire.rs");
        for sym in ["pub trait WireProvider", "pub trait WireStreamDecoder"] {
            if !wire_src.contains(sym) {
                failures.push(format!("pi-providers/src/provider/wire.rs missing `{sym}`"));
            }
        }
    }
    let provider_src = fs::read_to_string(root.join("crates/pi-providers/src/provider/mod.rs"))
        .expect("pi-providers/src/provider/mod.rs");
    for legacy in [
        "fn read_stream(",
        "fn read_responses_stream(",
        "fn read_anthropic_stream(",
        "fn read_gemini_stream(",
    ] {
        if provider_src.contains(legacy) {
            failures.push(format!(
                "pi-providers/src/provider/mod.rs still contains legacy `{legacy}`"
            ));
        }
    }

    // 7. TurnMiddleware pipeline & slim agent/mod.rs
    if root.join("crates/pi-agent-core/src/agent.rs").exists() {
        failures
            .push("legacy crates/pi-agent-core/src/agent.rs still exists alongside agent/".into());
    }
    let agent_mod_path = root.join("crates/pi-agent-core/src/agent/mod.rs");
    let mut run_turn_lines = 0usize;
    let mut agent_non_test_lines = 0usize;
    if !agent_mod_path.exists() {
        failures.push("crates/pi-agent-core/src/agent/mod.rs is missing".into());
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
        "crates/pi-agent-core/src/agent/prompt.rs",
        "crates/pi-agent-core/src/agent/tool_exec.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let mw_path = root.join("crates/pi-agent-core/src/agent/middleware/mod.rs");
    if !mw_path.exists() {
        failures.push("crates/pi-agent-core/src/agent/middleware/mod.rs is missing".into());
    } else {
        let mw_src = fs::read_to_string(&mw_path).expect("middleware/mod.rs");
        if !mw_src.contains("pub trait TurnMiddleware") {
            failures.push("agent/middleware/mod.rs missing `pub trait TurnMiddleware`".into());
        }
    }

    // 8. SQ/EQ SessionRuntime, AgentAssembler, and CLI deduplication
    let runtime_path = root.join("crates/pi-agent-core/src/session_runtime.rs");
    if !runtime_path.exists() {
        failures.push("crates/pi-agent-core/src/session_runtime.rs is missing".into());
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
        "crates/pi-cli/src/bin/codex_cli.rs",
        "crates/pi-cli/src/bin/codex_exec.rs",
    ] {
        let src = fs::read_to_string(root.join(bin_rel)).expect("bin source");
        if src.contains("fn resolve_model_config(") {
            failures.push(format!(
                "{bin_rel} still defines duplicate fn resolve_model_config("
            ));
        }
    }

    // 9. Phase 3 intra-crate modularization (pi-app & pi-desktop/settings)
    for (legacy_rel, mod_rel) in [
        (
            "crates/pi-app/src/desktop_state.rs",
            "crates/pi-app/src/desktop_state/mod.rs",
        ),
        (
            "crates/pi-app/src/github.rs",
            "crates/pi-workspace/src/github/mod.rs",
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
        "crates/pi-desktop/src/settings/general.rs",
        "crates/pi-desktop/src/settings/capabilities.rs",
        "crates/pi-desktop/src/settings/integrations.rs",
        "crates/pi-desktop/src/settings/activity.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let settings_path = root.join("crates/pi-desktop/src/settings.rs");
    let settings_lines = fs::read_to_string(&settings_path)
        .expect("settings.rs")
        .lines()
        .count();
    if settings_lines > 2000 {
        failures.push(format!(
            "crates/pi-desktop/src/settings.rs is {settings_lines} lines (expected <= 2000)"
        ));
    }

    // 10. Phase 4 desktop workbench & execution modularization
    for sub_rel in [
        "crates/pi-desktop/src/workbench/sidebar.rs",
        "crates/pi-desktop/src/workbench/header.rs",
        "crates/pi-desktop/src/workbench/chat.rs",
        "crates/pi-desktop/src/workbench/message.rs",
        "crates/pi-desktop/src/workbench/composer.rs",
        "crates/pi-desktop/src/workbench/views.rs",
        "crates/pi-desktop/src/workbench/presentation.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let workbench_src =
        fs::read_to_string(root.join("crates/pi-desktop/src/workbench.rs")).expect("workbench.rs");
    let workbench_lines: Vec<&str> = workbench_src.lines().collect();
    let workbench_non_test_lines = workbench_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(workbench_lines.len());
    if workbench_non_test_lines > 2000 {
        failures.push(format!(
            "crates/pi-desktop/src/workbench.rs non-test lines are {workbench_non_test_lines} (expected <= 2000)"
        ));
    }

    for sub_rel in [
        "crates/pi-desktop/src/execution/dispatch.rs",
        "crates/pi-desktop/src/execution/turn.rs",
        "crates/pi-desktop/src/execution/events.rs",
        "crates/pi-desktop/src/execution/mentions.rs",
        "crates/pi-desktop/src/execution/rewind.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let execution_src =
        fs::read_to_string(root.join("crates/pi-desktop/src/execution.rs")).expect("execution.rs");
    let execution_non_test_lines = execution_src
        .lines()
        .position(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or_else(|| execution_src.lines().count());
    if execution_non_test_lines > 1400 {
        failures.push(format!(
            "crates/pi-desktop/src/execution.rs non-test lines are {execution_non_test_lines} (expected <= 1400)"
        ));
    }

    // 11. Phase 5/12 pi-workspace review & file_browser modularization
    for (legacy_rel, mod_rel) in [
        (
            "crates/pi-app/src/review.rs",
            "crates/pi-workspace/src/review/mod.rs",
        ),
        (
            "crates/pi-app/src/file_browser.rs",
            "crates/pi-workspace/src/file_browser/mod.rs",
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
        "crates/pi-workspace/src/review/conflicts.rs",
        "crates/pi-workspace/src/review/diff.rs",
        "crates/pi-workspace/src/review/git_ops.rs",
        "crates/pi-workspace/src/review/history.rs",
        "crates/pi-workspace/src/review/analysis.rs",
        "crates/pi-workspace/src/file_browser/env.rs",
        "crates/pi-workspace/src/file_browser/devops.rs",
        "crates/pi-workspace/src/file_browser/workspace_ops.rs",
        "crates/pi-workspace/src/file_browser/code_inspect.rs",
        "crates/pi-workspace/src/file_browser/data_preview.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let review_src = fs::read_to_string(root.join("crates/pi-workspace/src/review/mod.rs"))
        .expect("review/mod.rs");
    let review_lines: Vec<&str> = review_src.lines().collect();
    let review_non_test_lines = review_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(review_lines.len());
    if review_non_test_lines > 600 {
        failures.push(format!(
            "crates/pi-workspace/src/review/mod.rs non-test lines are {review_non_test_lines} (expected <= 600)"
        ));
    }

    let fb_src = fs::read_to_string(root.join("crates/pi-workspace/src/file_browser/mod.rs"))
        .expect("file_browser/mod.rs");
    let fb_lines: Vec<&str> = fb_src.lines().collect();
    let fb_non_test_lines = fb_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(fb_lines.len());
    if fb_non_test_lines > 550 {
        failures.push(format!(
            "crates/pi-workspace/src/file_browser/mod.rs non-test lines are {fb_non_test_lines} (expected <= 550)"
        ));
    }

    // 12. Phase 6 desktop panels & interactions modularization
    for sub_rel in [
        "crates/pi-desktop/src/panels/review_view.rs",
        "crates/pi-desktop/src/panels/files_panel.rs",
        "crates/pi-desktop/src/panels/github_panel.rs",
        "crates/pi-desktop/src/panels/preview_search.rs",
        "crates/pi-desktop/src/panels/workspace_panels.rs",
        "crates/pi-desktop/src/panels/review_diff.rs",
        "crates/pi-desktop/src/panels/drawers.rs",
        "crates/pi-desktop/src/interactions/import_config.rs",
        "crates/pi-desktop/src/interactions/composer_workspace.rs",
        "crates/pi-desktop/src/interactions/automations_settings.rs",
        "crates/pi-desktop/src/interactions/github_files.rs",
        "crates/pi-desktop/src/interactions/workspace_tools.rs",
        "crates/pi-desktop/src/interactions/ecosystem_review.rs",
        "crates/pi-desktop/src/interactions/git_mcp_arena.rs",
        "crates/pi-desktop/src/interactions/terminal_voice_swarm.rs",
        "crates/pi-desktop/src/interactions/lsp_ops.rs",
        "crates/pi-desktop/src/interactions/gh_devops_actions.rs",
        "crates/pi-desktop/src/interactions/thread_ext_actions.rs",
    ] {
        if !root.join(sub_rel).exists() {
            failures.push(format!("{sub_rel} is missing"));
        }
    }
    let panels_src =
        fs::read_to_string(root.join("crates/pi-desktop/src/panels.rs")).expect("panels.rs");
    let panels_lines: Vec<&str> = panels_src.lines().collect();
    let panels_non_test_lines = panels_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(panels_lines.len());
    if panels_non_test_lines > 1200 {
        failures.push(format!(
            "crates/pi-desktop/src/panels.rs non-test lines are {panels_non_test_lines} (expected <= 1200)"
        ));
    }

    let interactions_src = fs::read_to_string(root.join("crates/pi-desktop/src/interactions.rs"))
        .expect("interactions.rs");
    let interactions_lines: Vec<&str> = interactions_src.lines().collect();
    let interactions_non_test_lines = interactions_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(interactions_lines.len());
    if interactions_non_test_lines > 1200 {
        failures.push(format!(
            "crates/pi-desktop/src/interactions.rs non-test lines are {interactions_non_test_lines} (expected <= 1200)"
        ));
    }

    // 13. Phase 7-9 PiDesktopApp state decomposition & slim main.rs / ui_state / bootstrap/
    if root.join("crates/pi-desktop/src/bootstrap.rs").exists() {
        failures.push(
            "legacy crates/pi-desktop/src/bootstrap.rs still exists alongside bootstrap/".into(),
        );
    }
    for rel in [
        "crates/pi-desktop/src/app_state.rs",
        "crates/pi-desktop/src/ui_state.rs",
        "crates/pi-desktop/src/bootstrap/mod.rs",
        "crates/pi-desktop/src/bootstrap/caches.rs",
        "crates/pi-desktop/src/bootstrap/state_init.rs",
        "crates/pi-desktop/src/bootstrap/subscriptions.rs",
        "crates/pi-desktop/src/bootstrap/startup_tasks.rs",
        "crates/pi-desktop/src/bootstrap/workspace_init.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let main_src = fs::read_to_string(root.join("crates/pi-desktop/src/main.rs")).expect("main.rs");
    let main_lines = main_src.lines().count();
    if main_lines > 550 {
        failures.push(format!(
            "crates/pi-desktop/src/main.rs is {main_lines} lines (expected <= 550)"
        ));
    }

    let ws_init_src =
        fs::read_to_string(root.join("crates/pi-desktop/src/bootstrap/workspace_init.rs"))
            .expect("bootstrap/workspace_init.rs");
    let ws_init_lines = ws_init_src.lines().count();
    if ws_init_lines > 650 {
        failures.push(format!(
            "crates/pi-desktop/src/bootstrap/workspace_init.rs is {ws_init_lines} lines (expected <= 650)"
        ));
    }

    let app_fields = count_struct_fields(&root, "crates/pi-desktop/src/main.rs", "PiDesktopApp");
    if app_fields > 90 {
        failures.push(format!(
            "PiDesktopApp has {app_fields} fields (expected <= 90)"
        ));
    }

    // 14. Phase 9 pi-integrations codex_import modularization
    if root
        .join("crates/pi-integrations/src/codex_import.rs")
        .exists()
    {
        failures.push(
            "legacy crates/pi-integrations/src/codex_import.rs still exists alongside codex_import/".into(),
        );
    }
    for rel in [
        "crates/pi-integrations/src/codex_import/mod.rs",
        "crates/pi-integrations/src/codex_import/paths.rs",
        "crates/pi-integrations/src/codex_import/discovery.rs",
        "crates/pi-integrations/src/codex_import/loader.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let codex_import_src =
        fs::read_to_string(root.join("crates/pi-integrations/src/codex_import/mod.rs"))
            .expect("codex_import/mod.rs");
    let codex_import_lines: Vec<&str> = codex_import_src.lines().collect();
    let codex_import_non_test_lines = codex_import_lines
        .iter()
        .rposition(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .unwrap_or(codex_import_lines.len());
    if codex_import_non_test_lines > 200 {
        failures.push(format!(
            "crates/pi-integrations/src/codex_import/mod.rs non-test lines are {codex_import_non_test_lines} (expected <= 200)"
        ));
    }

    // 15. Phase 10 backend office/auth/provider_registry & desktop review/github panel modularization
    for (legacy_rel, mod_rel) in [
        (
            "crates/pi-tools/src/tools/office.rs",
            "crates/pi-tools/src/tools/office/mod.rs",
        ),
        (
            "crates/pi-providers/src/auth.rs",
            "crates/pi-providers/src/auth/mod.rs",
        ),
        (
            "crates/pi-providers/src/provider_registry.rs",
            "crates/pi-providers/src/provider_registry/mod.rs",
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
        "crates/pi-tools/src/tools/office/table.rs",
        "crates/pi-tools/src/tools/office/docx.rs",
        "crates/pi-tools/src/tools/office/slides.rs",
        "crates/pi-tools/src/tools/office/pdf.rs",
        "crates/pi-providers/src/auth/oauth.rs",
        "crates/pi-providers/src/auth/jwt.rs",
        "crates/pi-providers/src/auth/store.rs",
        "crates/pi-providers/src/provider_registry/mutations.rs",
        "crates/pi-providers/src/provider_registry/resolution.rs",
        "crates/pi-providers/src/provider_registry/import.rs",
        "crates/pi-providers/src/provider_registry/store.rs",
        "crates/pi-desktop/src/panels/review_toolbar.rs",
        "crates/pi-desktop/src/panels/review_file_pane.rs",
        "crates/pi-desktop/src/panels/review_git_footer.rs",
        "crates/pi-desktop/src/panels/review_git_tools.rs",
        "crates/pi-desktop/src/panels/github_prs.rs",
        "crates/pi-desktop/src/panels/github_actions.rs",
        "crates/pi-desktop/src/panels/github_tools.rs",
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
    let office_non_test_lines = non_test_line_count("crates/pi-tools/src/tools/office/mod.rs");
    if office_non_test_lines > 500 {
        failures.push(format!(
            "crates/pi-tools/src/tools/office/mod.rs non-test lines are {office_non_test_lines} (expected <= 500)"
        ));
    }
    let auth_non_test_lines = non_test_line_count("crates/pi-providers/src/auth/mod.rs");
    if auth_non_test_lines > 400 {
        failures.push(format!(
            "crates/pi-providers/src/auth/mod.rs non-test lines are {auth_non_test_lines} (expected <= 400)"
        ));
    }
    let registry_non_test_lines =
        non_test_line_count("crates/pi-providers/src/provider_registry/mod.rs");
    if registry_non_test_lines > 450 {
        failures.push(format!(
            "crates/pi-providers/src/provider_registry/mod.rs non-test lines are {registry_non_test_lines} (expected <= 450)"
        ));
    }
    let review_view_lines =
        fs::read_to_string(root.join("crates/pi-desktop/src/panels/review_view.rs"))
            .expect("panels/review_view.rs")
            .lines()
            .count();
    if review_view_lines > 400 {
        failures.push(format!(
            "crates/pi-desktop/src/panels/review_view.rs is {review_view_lines} lines (expected <= 400)"
        ));
    }
    let github_panel_lines =
        fs::read_to_string(root.join("crates/pi-desktop/src/panels/github_panel.rs"))
            .expect("panels/github_panel.rs")
            .lines()
            .count();
    if github_panel_lines > 350 {
        failures.push(format!(
            "crates/pi-desktop/src/panels/github_panel.rs is {github_panel_lines} lines (expected <= 350)"
        ));
    }

    // 16. Phase 11: pi-policy crate extraction, codex_plugins submodule split, and workbench views/composer splits
    for rel in [
        "crates/pi-policy/src/lib.rs",
        "crates/pi-policy/src/audit_log.rs",
        "crates/pi-policy/src/codex_rules.rs",
        "crates/pi-policy/src/dlp.rs",
        "crates/pi-policy/src/hooks.rs",
        "crates/pi-policy/src/output_spool.rs",
        "crates/pi-policy/src/runtime.rs",
        "crates/pi-integrations/src/cli_handoff.rs",
        "crates/pi-integrations/src/codex_plugins/mod.rs",
        "crates/pi-integrations/src/codex_plugins/discovery.rs",
        "crates/pi-integrations/src/codex_plugins/sync.rs",
        "crates/pi-integrations/src/codex_plugins/migration.rs",
        "crates/pi-desktop/src/workbench/skills_view.rs",
        "crates/pi-desktop/src/workbench/automations_view.rs",
        "crates/pi-desktop/src/workbench/composer_banners.rs",
        "crates/pi-desktop/src/workbench/composer_attachments.rs",
        "crates/pi-desktop/src/workbench/composer_footer.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let codex_plugins_non_test_lines =
        non_test_line_count("crates/pi-integrations/src/codex_plugins/mod.rs");
    if codex_plugins_non_test_lines > 280 {
        failures.push(format!(
            "crates/pi-integrations/src/codex_plugins/mod.rs non-test lines are {codex_plugins_non_test_lines} (expected <= 280)"
        ));
    }
    let workbench_views_lines =
        fs::read_to_string(root.join("crates/pi-desktop/src/workbench/views.rs"))
            .expect("workbench/views.rs")
            .lines()
            .count();
    if workbench_views_lines > 680 {
        failures.push(format!(
            "crates/pi-desktop/src/workbench/views.rs is {workbench_views_lines} lines (expected <= 680)"
        ));
    }
    let workbench_composer_lines =
        fs::read_to_string(root.join("crates/pi-desktop/src/workbench/composer.rs"))
            .expect("workbench/composer.rs")
            .lines()
            .count();
    if workbench_composer_lines > 450 {
        failures.push(format!(
            "crates/pi-desktop/src/workbench/composer.rs is {workbench_composer_lines} lines (expected <= 450)"
        ));
    }

    // 17. Phase 12: pi-harness & pi-workspace crates and promoted protocol primitives
    for rel in [
        "crates/pi-harness/src/lib.rs",
        "crates/pi-harness/src/harness.rs",
        "crates/pi-harness/src/pi_harness.rs",
        "crates/pi-harness/src/headless.rs",
        "crates/pi-harness/src/mcp_server.rs",
        "crates/pi-workspace/src/lib.rs",
        "crates/pi-workspace/src/file_browser/mod.rs",
        "crates/pi-workspace/src/review/mod.rs",
        "crates/pi-workspace/src/review/ai_review.rs",
        "crates/pi-workspace/src/github/mod.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let proto_util_src = fs::read_to_string(root.join("crates/pi-protocol/src/util.rs"))
        .expect("pi-protocol/util.rs");
    if !proto_util_src.contains("pub fn validate_json_against_schema") {
        failures.push("pi-protocol/src/util.rs missing pub fn validate_json_against_schema".into());
    }
    let proto_types_src = fs::read_to_string(root.join("crates/pi-protocol/src/types.rs"))
        .expect("pi-protocol/types.rs");
    if !proto_types_src.contains("pub enum AutomationTriggerKind") {
        failures.push("pi-protocol/src/types.rs missing pub enum AutomationTriggerKind".into());
    }

    // 18. Phase 13: desktop files_panel, sidebar, message, workflow_view, and automation_ui splits
    for rel in [
        "crates/pi-desktop/src/panels/files_tree.rs",
        "crates/pi-desktop/src/panels/files_preview.rs",
        "crates/pi-desktop/src/panels/files_tools.rs",
        "crates/pi-desktop/src/workbench/sidebar_projects.rs",
        "crates/pi-desktop/src/workbench/sidebar_search.rs",
        "crates/pi-desktop/src/workbench/message_content.rs",
        "crates/pi-desktop/src/workbench/message_actions.rs",
        "crates/pi-desktop/src/workbench/message_parts.rs",
        "crates/pi-desktop/src/workflow_view/timeline.rs",
        "crates/pi-desktop/src/workflow_view/nodes.rs",
        "crates/pi-desktop/src/workflow_view/badges.rs",
        "crates/pi-desktop/src/automation_ui/permissions.rs",
        "crates/pi-desktop/src/automation_ui/mcp_extensions.rs",
    ] {
        if !root.join(rel).exists() {
            failures.push(format!("{rel} is missing"));
        }
    }
    let files_panel_lines =
        fs::read_to_string(root.join("crates/pi-desktop/src/panels/files_panel.rs"))
            .expect("panels/files_panel.rs")
            .lines()
            .count();
    if files_panel_lines > 200 {
        failures.push(format!(
            "crates/pi-desktop/src/panels/files_panel.rs is {files_panel_lines} lines (expected <= 200)"
        ));
    }
    let sidebar_lines = fs::read_to_string(root.join("crates/pi-desktop/src/workbench/sidebar.rs"))
        .expect("workbench/sidebar.rs")
        .lines()
        .count();
    if sidebar_lines > 600 {
        failures.push(format!(
            "crates/pi-desktop/src/workbench/sidebar.rs is {sidebar_lines} lines (expected <= 600)"
        ));
    }
    let message_lines = fs::read_to_string(root.join("crates/pi-desktop/src/workbench/message.rs"))
        .expect("workbench/message.rs")
        .lines()
        .count();
    if message_lines > 350 {
        failures.push(format!(
            "crates/pi-desktop/src/workbench/message.rs is {message_lines} lines (expected <= 350)"
        ));
    }
    let workflow_view_non_test_lines =
        non_test_line_count("crates/pi-desktop/src/workflow_view.rs");
    if workflow_view_non_test_lines > 580 {
        failures.push(format!(
            "crates/pi-desktop/src/workflow_view.rs non-test lines are {workflow_view_non_test_lines} (expected <= 580)"
        ));
    }
    let automation_ui_non_test_lines =
        non_test_line_count("crates/pi-desktop/src/automation_ui.rs");
    if automation_ui_non_test_lines > 480 {
        failures.push(format!(
            "crates/pi-desktop/src/automation_ui.rs non-test lines are {automation_ui_non_test_lines} (expected <= 480)"
        ));
    }

    // 19. Phase 14: final PiDesktopApp domain state structs in ui_state.rs
    let ui_state_src = fs::read_to_string(root.join("crates/pi-desktop/src/ui_state.rs"))
        .expect("crates/pi-desktop/src/ui_state.rs");
    for sym in [
        "struct ScrollUiState",
        "struct OverlayUiState",
        "struct TranscriptUiState",
        "struct NativePlatformState",
        "struct WorkspaceIndexState",
        "struct PersistenceState",
    ] {
        if !ui_state_src.contains(sym) {
            failures.push(format!("crates/pi-desktop/src/ui_state.rs missing `{sym}`"));
        }
    }

    println!("pi-protocol SCCs: {proto_sccs}");
    println!("pi-providers SCCs: {providers_sccs}");
    println!("pi-sandbox SCCs: {sandbox_sccs}");
    println!("pi-mcp SCCs: {mcp_sccs}");
    println!("pi-tools SCCs: {tools_sccs}");
    println!("pi-policy SCCs: {policy_sccs}");
    println!("pi-integrations SCCs: {integrations_sccs}");
    println!("pi-agent-core SCCs: {core_sccs}");
    println!("pi-workspace SCCs: {workspace_sccs}");
    println!("pi-harness SCCs: {harness_sccs}");
    println!("pi-app SCCs: {app_sccs}");
    println!("pi-cli SCCs: {cli_sccs}");
    println!("pi-desktop SCCs: {desktop_sccs}");
    println!("codex-sandbox-daemon SCCs: {daemon_sccs}");
    println!("pi-mcp/src/lib.rs lines: {mcp_lines}");
    println!("agent/mod.rs run_turn_inner lines: {run_turn_lines}");
    println!("agent/mod.rs non-test lines: {agent_non_test_lines}");
    println!("pi-desktop/src/settings.rs lines: {settings_lines}");
    println!("pi-desktop/src/workbench.rs non-test lines: {workbench_non_test_lines}");
    println!("pi-desktop/src/execution.rs non-test lines: {execution_non_test_lines}");
    println!("pi-workspace/src/review/mod.rs non-test lines: {review_non_test_lines}");
    println!("pi-workspace/src/file_browser/mod.rs non-test lines: {fb_non_test_lines}");
    println!("pi-desktop/src/panels.rs non-test lines: {panels_non_test_lines}");
    println!("pi-desktop/src/interactions.rs non-test lines: {interactions_non_test_lines}");
    println!("pi-desktop/src/main.rs lines: {main_lines}");
    println!("pi-desktop/src/bootstrap/workspace_init.rs lines: {ws_init_lines}");
    println!(
        "pi-integrations/src/codex_import/mod.rs non-test lines: {codex_import_non_test_lines}"
    );
    println!(
        "pi-integrations/src/codex_plugins/mod.rs non-test lines: {codex_plugins_non_test_lines}"
    );
    println!("pi-tools/src/tools/office/mod.rs non-test lines: {office_non_test_lines}");
    println!("pi-providers/src/auth/mod.rs non-test lines: {auth_non_test_lines}");
    println!("pi-providers/src/provider_registry/mod.rs non-test lines: {registry_non_test_lines}");
    println!("pi-desktop/src/panels/review_view.rs lines: {review_view_lines}");
    println!("pi-desktop/src/panels/github_panel.rs lines: {github_panel_lines}");
    println!("crates/pi-desktop/src/workbench/views.rs lines: {workbench_views_lines}");
    println!("crates/pi-desktop/src/workbench/composer.rs lines: {workbench_composer_lines}");
    println!("crates/pi-desktop/src/panels/files_panel.rs lines: {files_panel_lines}");
    println!("crates/pi-desktop/src/workbench/sidebar.rs lines: {sidebar_lines}");
    println!("crates/pi-desktop/src/workbench/message.rs lines: {message_lines}");
    println!(
        "crates/pi-desktop/src/workflow_view.rs non-test lines: {workflow_view_non_test_lines}"
    );
    println!(
        "crates/pi-desktop/src/automation_ui.rs non-test lines: {automation_ui_non_test_lines}"
    );
    println!("Tracked baseline -> PiDesktopApp fields: {app_fields}");

    assert!(
        failures.is_empty(),
        "Architecture check FAILED:\n  - {}",
        failures.join("\n  - ")
    );
}
