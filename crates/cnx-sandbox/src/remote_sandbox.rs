use anyhow::{bail, Context, Result};
use async_trait::async_trait;
pub use cnx_protocol::sandbox_api::{
    CreateRemoteSandboxRequest, RemoteSandboxDiffSnapshot, RemoteSandboxInfo,
};
use cnx_protocol::tool::{Tool, ToolRegistry};
use cnx_providers::proxy::{
    read_response_text_bounded, stream_response_to_staged_file, ProxyConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const REMOTE_SANDBOX_PLUGIN_ID: &str = "remote-sandbox";
pub const MIMOSA_SECURITY_PLUGIN_ID: &str = "mimosa-security-guard";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCatalogItem {
    pub id: String,
    pub name: String,
    pub name_zh: String,
    pub version: String,
    pub description: String,
    pub description_zh: String,
    pub download_url: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstalledPluginState {
    pub id: String,
    pub version: String,
    pub enabled: bool,
    pub installed_at: u64,
    pub install_dir: String,
}

impl Default for InstalledPluginState {
    fn default() -> Self {
        Self {
            id: String::new(),
            version: "0.2.0".into(),
            enabled: false,
            installed_at: 0,
            install_dir: String::new(),
        }
    }
}

pub fn builtin_plugin_catalog() -> Vec<PluginCatalogItem> {
    vec![
        PluginCatalogItem {
            id: REMOTE_SANDBOX_PLUGIN_ID.into(),
            name: "Remote Sandbox Client Plugin (Self-Hosted Codex Cloud)".into(),
            name_zh: "远程容器沙箱客户端插件（自托管 Codex Cloud）".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            description: "Optional execution plugin that forwards bash, file edits, grep, find, and git diff over HTTPS/Bearer Auth to your self-hosted cnx-sandboxd Docker/Podman server (supports closing laptop while container runs).".into(),
            description_zh: "按需下载安装的可选插件：通过 HTTPS + Token 将代码执行、文件读写与 diff 转发到用户自建的 cnx-sandboxd 容器服务端，支持本地关机后远端继续运行。".into(),
            download_url: String::new(),
            sha256: String::new(),
        },
        PluginCatalogItem {
            id: MIMOSA_SECURITY_PLUGIN_ID.into(),
            name: "Mimosa Local Security Guard Pack (Pre-Write, DLP & Git Gate)".into(),
            name_zh: "Mimosa 本地安全护栏包（写前检查 / 凭据脱敏 / Git 提交门禁）".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            description: "Optional soft-guardrail hook & skill pack inspired by Mimosa: blocks automated writes to .git/hooks, .ssh, and private keys, rejects hardcoded API tokens/PEM keys, warns on sensitive prompt tokens, and gates git commit --no-verify / force-push to main.".into(),
            description_zh: "互补于 cnx-sandboxd 硬隔离的可选开发流软护栏插件：拦截对 .git/hooks、.ssh 与私钥路径的自动覆写，阻断硬编码密钥写入，提供提示词凭据脱敏提醒与 Git 提交/强推门禁。".into(),
            download_url: String::new(),
            sha256: String::new(),
        },
    ]
}

pub fn default_plugins_root() -> PathBuf {
    cnx_protocol::paths::user_home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("plugins")
}

pub async fn install_plugin_package(
    item: &PluginCatalogItem,
    plugins_root: &Path,
    proxy: &ProxyConfig,
) -> Result<InstalledPluginState> {
    let clean_id: String = item
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    anyhow::ensure!(
        !clean_id.is_empty() && clean_id == item.id,
        "Invalid plugin id '{}' (allowed: [A-Za-z0-9_-])",
        item.id
    );
    let dir = plugins_root.join(&clean_id);
    tokio::fs::create_dir_all(&dir).await?;

    if !item.download_url.trim().is_empty() {
        let expected_sha = item.sha256.trim();
        anyhow::ensure!(
            expected_sha.len() == 64 && expected_sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "Plugin package requires a valid 64-hex SHA-256 checksum"
        );
        let url_trimmed = item.download_url.trim();
        anyhow::ensure!(
            url_trimmed.starts_with("https://"),
            "Plugin download URL must use https://"
        );
        let client = proxy.build_reqwest_client_with_connect_timeout(60, 8)?;
        let candidates = proxy.github_url_candidates_prioritized(url_trimmed);
        let out_path = dir.join("package.bin");
        let mut errors = Vec::new();
        let mut downloaded = false;
        for url in &candidates {
            match client.get(url).send().await {
                Ok(resp) => {
                    if !resp.status().is_success() {
                        cnx_providers::proxy::record_candidate_outcome(url_trimmed, url, false);
                        errors.push(format!("{url}: HTTP {}", resp.status()));
                        continue;
                    }
                    match stream_response_to_staged_file(
                        resp,
                        &dir,
                        "package.bin",
                        1,
                        512 * 1024 * 1024,
                    )
                    .await
                    {
                        Ok(staged) => {
                            if !staged.sha256_hex.eq_ignore_ascii_case(expected_sha) {
                                cnx_providers::proxy::record_candidate_outcome(
                                    url_trimmed,
                                    url,
                                    false,
                                );
                                errors.push(format!("{url}: SHA-256 verification failed"));
                                continue;
                            }
                            staged.commit(&out_path).await?;
                            cnx_providers::proxy::record_candidate_outcome(url_trimmed, url, true);
                            downloaded = true;
                            break;
                        }
                        Err(err) => {
                            cnx_providers::proxy::record_candidate_outcome(url_trimmed, url, false);
                            errors.push(format!("{url}: {err}"));
                        }
                    }
                }
                Err(err) => {
                    cnx_providers::proxy::record_candidate_outcome(url_trimmed, url, false);
                    errors.push(format!("{url}: {err}"));
                }
            }
        }
        if !downloaded {
            bail!(
                "Download plugin package failed across {} endpoint(s): {}",
                candidates.len(),
                errors.join(" | ")
            );
        }
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let state = InstalledPluginState {
        id: item.id.clone(),
        version: item.version.clone(),
        enabled: true,
        installed_at: now,
        install_dir: dir.display().to_string(),
    };
    let manifest_json = serde_json::to_string_pretty(&json!({
        "plugin": item,
        "installed": state,
    }))?;
    tokio::fs::write(dir.join("plugin.json"), manifest_json).await?;
    Ok(state)
}

pub fn uninstall_plugin_package(plugin_id: &str, plugins_root: &Path) -> Result<()> {
    let clean: String = plugin_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if clean.is_empty() {
        return Ok(());
    }
    let dir = plugins_root.join(clean);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSandboxConfig {
    pub endpoint_url: String,
    pub default_image: String,
    pub allow_network: bool,
    pub memory_limit_mb: u32,
    pub cpu_limit: String,
}

impl Default for RemoteSandboxConfig {
    fn default() -> Self {
        Self {
            endpoint_url: "http://127.0.0.1:7433".into(),
            default_image: "ubuntu:24.04".into(),
            allow_network: false,
            memory_limit_mb: 2048,
            cpu_limit: "2".into(),
        }
    }
}

fn validate_sandbox_id(sandbox_id: &str) -> Result<&str> {
    let trimmed = sandbox_id.trim();
    anyhow::ensure!(
        !trimmed.is_empty()
            && trimmed.len() <= 128
            && trimmed != "."
            && trimmed != ".."
            && trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')),
        "Invalid sandbox id '{sandbox_id}'"
    );
    Ok(trimmed)
}

#[derive(Clone)]
pub struct RemoteSandboxClient {
    http: reqwest::Client,
    endpoint_url: String,
    bearer_token: String,
}

impl RemoteSandboxClient {
    pub fn new(
        endpoint_url: impl Into<String>,
        bearer_token: impl Into<String>,
        proxy: &ProxyConfig,
    ) -> Result<Self> {
        let ep = endpoint_url.into().trim().trim_end_matches('/').to_string();
        anyhow::ensure!(
            !ep.is_empty(),
            "Remote sandbox endpoint URL must not be empty"
        );
        let parsed = reqwest::Url::parse(&ep).context("Invalid remote sandbox endpoint URL")?;
        anyhow::ensure!(
            matches!(parsed.scheme(), "http" | "https"),
            "Remote sandbox endpoint must use http:// or https://"
        );
        let http = proxy.build_reqwest_client(120)?;
        Ok(Self {
            http,
            endpoint_url: ep,
            bearer_token: bearer_token.into().trim().to_string(),
        })
    }

    async fn send_json(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let url = format!("{}{}", self.endpoint_url, path);
        let mut req = self.http.request(method, &url);
        if !self.bearer_token.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.bearer_token));
        }
        if let Some(payload) = body {
            req = req.json(&payload);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("Remote sandbox request to {url} failed"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = read_response_text_bounded(resp, 4 * 1024 * 1024)
                .await
                .unwrap_or_default();
            bail!(
                "Remote sandbox {path} returned {status}: {}",
                text.chars().take(400).collect::<String>()
            );
        }
        let text = read_response_text_bounded(resp, 4 * 1024 * 1024)
            .await
            .with_context(|| format!("Failed reading remote sandbox response for {path}"))?;
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text)
            .with_context(|| format!("Invalid JSON from remote sandbox {path}"))
    }

    pub async fn health(&self) -> Result<Value> {
        self.send_json(reqwest::Method::GET, "/v1/health", None)
            .await
    }

    pub async fn list_sandboxes(&self) -> Result<Vec<RemoteSandboxInfo>> {
        let v = self
            .send_json(reqwest::Method::GET, "/v1/sandboxes", None)
            .await?;
        let arr = v.get("sandboxes").cloned().unwrap_or(v);
        Ok(serde_json::from_value(arr).unwrap_or_default())
    }

    pub async fn create_sandbox(
        &self,
        req: CreateRemoteSandboxRequest,
    ) -> Result<RemoteSandboxInfo> {
        let v = self
            .send_json(
                reqwest::Method::POST,
                "/v1/sandboxes",
                Some(serde_json::to_value(req)?),
            )
            .await?;
        serde_json::from_value(v).context("Invalid create_sandbox response")
    }

    pub async fn destroy_sandbox(&self, sandbox_id: &str) -> Result<()> {
        let sid = validate_sandbox_id(sandbox_id)?;
        let _ = self
            .send_json(
                reqwest::Method::DELETE,
                &format!("/v1/sandboxes/{sid}"),
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn git_diff(&self, sandbox_id: &str) -> Result<String> {
        Ok(self.git_diff_snapshot(sandbox_id).await?.diff)
    }

    pub async fn git_diff_snapshot(&self, sandbox_id: &str) -> Result<RemoteSandboxDiffSnapshot> {
        let sid = validate_sandbox_id(sandbox_id)?;
        let v = self
            .send_json(
                reqwest::Method::GET,
                &format!("/v1/sandboxes/{sid}/diff"),
                None,
            )
            .await?;
        let diff = v
            .get("diff")
            .and_then(|d| d.as_str())
            .unwrap_or("")
            .to_string();
        let branch = v
            .get("branch")
            .and_then(|b| b.as_str())
            .unwrap_or("HEAD")
            .to_string();
        let files = v
            .get("files")
            .and_then(|f| f.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Ok(RemoteSandboxDiffSnapshot {
            diff,
            files,
            branch,
        })
    }

    pub async fn list_files(&self, sandbox_id: &str) -> Result<Vec<String>> {
        let sid = validate_sandbox_id(sandbox_id)?;
        let v = self
            .send_json(
                reqwest::Method::GET,
                &format!("/v1/sandboxes/{sid}/files"),
                None,
            )
            .await?;
        Ok(v.get("files")
            .and_then(|f| f.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn read_file(&self, sandbox_id: &str, path: &str) -> Result<String> {
        self.call_sandbox_action(
            sandbox_id,
            "read_file",
            json!({ "path": path, "offset": 1, "limit": 800 }),
        )
        .await
    }

    pub async fn git_commit(&self, sandbox_id: &str, message: &str, push: bool) -> Result<String> {
        let sid = validate_sandbox_id(sandbox_id)?;
        let v = self
            .send_json(
                reqwest::Method::POST,
                &format!("/v1/sandboxes/{sid}/git_commit"),
                Some(json!({ "message": message, "push": push })),
            )
            .await?;
        Ok(v.get("output")
            .and_then(|o| o.as_str())
            .unwrap_or("")
            .to_string())
    }

    pub async fn git_create_pr(&self, sandbox_id: &str, title: &str, body: &str) -> Result<String> {
        let sid = validate_sandbox_id(sandbox_id)?;
        let v = self
            .send_json(
                reqwest::Method::POST,
                &format!("/v1/sandboxes/{sid}/git_pr"),
                Some(json!({ "title": title, "body": body })),
            )
            .await?;
        Ok(v.get("url")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .to_string())
    }

    async fn call_sandbox_action(
        &self,
        sandbox_id: &str,
        action: &str,
        args: Value,
    ) -> Result<String> {
        let sid = validate_sandbox_id(sandbox_id)?;
        let act = validate_sandbox_id(action)?;
        let v = self
            .send_json(
                reqwest::Method::POST,
                &format!("/v1/sandboxes/{sid}/{act}"),
                Some(args),
            )
            .await?;
        if let Some(err) = v
            .get("error")
            .and_then(|e| e.as_str())
            .filter(|s| !s.is_empty())
        {
            bail!("{err}");
        }
        Ok(v.get("output")
            .and_then(|o| o.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| v.to_string()))
    }
}

struct RemoteToolProxy {
    name: &'static str,
    action: &'static str,
    description: &'static str,
    schema: Value,
    client: Arc<RemoteSandboxClient>,
    sandbox_id: String,
}

#[async_trait]
impl Tool for RemoteToolProxy {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        self.description
    }

    fn parameters_schema(&self) -> Value {
        self.schema.clone()
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        self.client
            .call_sandbox_action(&self.sandbox_id, self.action, arguments)
            .await
    }
}

/// Slice a multi-file unified git diff output down to a single relative file path.
pub fn extract_file_diff(full_diff: &str, file_path: &str) -> String {
    let norm = file_path.trim().trim_start_matches("./");
    if norm.is_empty() {
        return full_diff.to_string();
    }
    let header_a = format!("diff --git a/{norm} ");
    let header_b = format!(" b/{norm}");
    let plus_b = format!("+++ b/{norm}");
    let mut sections: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in full_diff.lines() {
        if line.starts_with("diff --git ") && !current.is_empty() {
            sections.push(std::mem::take(&mut current));
        }
        current.push_str(line);
        current.push('\n');
    }
    if !current.is_empty() {
        sections.push(current);
    }
    for sec in sections {
        let first = sec.lines().next().unwrap_or("");
        if first.starts_with(&header_a)
            || first.ends_with(&header_b)
            || sec.lines().any(|l| l == plus_b)
        {
            return sec;
        }
    }
    String::new()
}

pub fn register_remote_sandbox_tools(
    registry: &mut ToolRegistry,
    client: Arc<RemoteSandboxClient>,
    sandbox_id: String,
) {
    // Strip host-local tools (and local `apply_patch`) so the model never splits edits between
    // the local machine and the remote sandbox container.
    for local_only in crate::ssh_bridge::LOCAL_ONLY_HOST_TOOLS {
        registry.remove(local_only);
    }
    registry.remove("apply_patch");

    let specs: [(&'static str, &'static str, &'static str, Value); 6] = [
        (
            "bash",
            "exec",
            "[Remote Sandbox] Run a shell command inside the remote self-hosted sandbox container.",
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "timeout_secs": { "type": "integer" }
                },
                "required": ["command"]
            }),
        ),
        (
            "read_file",
            "read_file",
            "[Remote Sandbox] Read a file inside the remote sandbox workspace.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "offset": { "type": "integer" },
                    "limit": { "type": "integer" }
                },
                "required": ["path"]
            }),
        ),
        (
            "write_file",
            "write_file",
            "[Remote Sandbox] Create or overwrite a file inside the remote sandbox workspace.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["path", "content"]
            }),
        ),
        (
            "edit_file",
            "edit_file",
            "[Remote Sandbox] Replace exact text inside a file in the remote sandbox workspace.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "old_text": { "type": "string" },
                    "new_text": { "type": "string" },
                    "target_content": { "type": "string" },
                    "replacement_content": { "type": "string" }
                },
                "required": ["path"]
            }),
        ),
        (
            "grep",
            "grep",
            "[Remote Sandbox] Search for text or regex pattern inside the remote sandbox workspace.",
            json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "path": { "type": "string" }
                },
                "required": ["pattern"]
            }),
        ),
        (
            "find",
            "find",
            "[Remote Sandbox] Find files matching a glob/substring inside the remote sandbox workspace.",
            json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string" },
                    "path": { "type": "string" }
                }
            }),
        ),
    ];

    for (name, action, description, schema) in specs {
        registry.register(Arc::new(RemoteToolProxy {
            name,
            action,
            description,
            schema,
            client: client.clone(),
            sandbox_id: sandbox_id.clone(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn installs_and_uninstalls_remote_sandbox_plugin_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = builtin_plugin_catalog();
        assert_eq!(catalog[0].id, REMOTE_SANDBOX_PLUGIN_ID);
        let state = install_plugin_package(&catalog[0], dir.path(), &ProxyConfig::default())
            .await
            .unwrap();
        assert!(state.enabled);
        let manifest = dir
            .path()
            .join(REMOTE_SANDBOX_PLUGIN_ID)
            .join("plugin.json");
        assert!(manifest.exists());

        uninstall_plugin_package(REMOTE_SANDBOX_PLUGIN_ID, dir.path()).unwrap();
        assert!(!manifest.exists());
    }

    #[test]
    fn extract_file_diff_slices_matching_section() {
        let multi = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1 +1 @@
-old
+new
diff --git a/src/b.rs b/src/b.rs
--- a/src/b.rs
+++ b/src/b.rs
@@ -1 +1 @@
-foo
+bar
";
        let only_b = extract_file_diff(multi, "src/b.rs");
        assert!(only_b.contains("+bar"));
        assert!(!only_b.contains("+new"));
    }
}
