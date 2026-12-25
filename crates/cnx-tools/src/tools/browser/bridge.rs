//! Offline built-in MV3 browser bridge, local installer wizard, and browser version probes.
//!
//! The Rust side starts a token-authenticated localhost WebSocket server and ships a tiny
//! MV3 extension (manifest + service worker) embedded into the binary. The extension only
//! relays CDP/Tab commands for the single tab the user explicitly authorizes via its toolbar
//! icon (`ON` badge); no Node.js / npx / network access is required.

use super::ws::CdpWebSocket;
use super::{discover_browser_binaries, CdpTabInfo};
use anyhow::{bail, Context, Result};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use tokio::time::{sleep, timeout, Instant};

pub const BRIDGE_ENDPOINT: &str = "bridge://local";
pub const BRIDGE_WS_PATH: &str = "/bridge";
const BRIDGE_CONFIG_FILE: &str = ".codex-native-bridge-config.json";
const BRIDGE_RUNTIME_JSON_FILE: &str = "bridge-config.json";
const BRIDGE_COMMAND_TIMEOUT: Duration = Duration::from_secs(20);

#[cfg(unix)]
fn restrict_path_permissions(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path)?.permissions();
    perms.set_mode(mode);
    std::fs::set_permissions(path, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_path_permissions(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

fn ensure_bridge_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("Failed to create bridge dir {}", dir.display()))?;
    let _ = restrict_path_permissions(dir, 0o700);
    Ok(())
}

const BRIDGE_MANIFEST_JSON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../plugins/browser-bridge/manifest.json"
));
const BRIDGE_SERVICE_WORKER_JS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../plugins/browser-bridge/service_worker.js"
));
const BRIDGE_README_MD: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../plugins/browser-bridge/README.md"
));

fn rendered_bridge_manifest_json() -> String {
    let brand = cnx_protocol::AppIdentity::from_environment().brand_name;
    if brand == cnx_protocol::identity::DEFAULT_BRAND_NAME {
        return BRIDGE_MANIFEST_JSON.to_string();
    }
    BRIDGE_MANIFEST_JSON
        .replace(
            "Codex Native Browser Bridge",
            &format!("{brand} Browser Bridge"),
        )
        .replace("Codex Native", &brand)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeConfig {
    pub port: u16,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BrowserBridgeStatus {
    pub server_running: bool,
    pub extension_connected: bool,
    pub port: u16,
    pub endpoint: String,
    pub ws_url: String,
    pub extension_dir: String,
    pub extension_version: String,
    pub authorized_tab_id: Option<String>,
    pub authorized_tab_title: String,
    pub authorized_tab_url: String,
    pub debugger_attached: bool,
    pub last_error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BridgeInstallInfo {
    pub extension_dir: String,
    pub endpoint: String,
    pub ws_url: String,
    pub port: u16,
    pub copied_to_clipboard: bool,
    pub extensions_page_opened: bool,
    pub folder_revealed: bool,
    pub notice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrowserNativeDebugInfo {
    pub browser_name: String,
    pub major_version: Option<u32>,
    pub zero_plugin_supported: bool,
    pub notice: String,
}

#[derive(Clone)]
pub(crate) struct BridgeClient {
    inner: Arc<BridgeClientInner>,
}

struct BridgeClientInner {
    next_id: AtomicU64,
    tx: mpsc::Sender<String>,
    pending: StdMutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
}

impl BridgeClient {
    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (resp_tx, resp_rx) = oneshot::channel();
        self.inner
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, resp_tx);
        let payload = json!({ "id": id, "method": method, "params": params }).to_string();
        if self.inner.tx.send(payload).await.is_err() {
            self.inner
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            bail!(
                "Codex Native browser bridge extension is not connected. Install/enable the built-in bridge extension and click its toolbar icon (ON) on the target tab."
            );
        }
        match timeout(BRIDGE_COMMAND_TIMEOUT, resp_rx).await {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(err))) => bail!("{err}"),
            Ok(Err(_)) => bail!("Browser bridge connection closed before responding to '{method}'"),
            Err(_) => {
                self.inner
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                bail!("Browser bridge command '{method}' timed out");
            }
        }
    }

    fn fail_pending(&self, message: &str) {
        let pending =
            std::mem::take(&mut *self.inner.pending.lock().unwrap_or_else(|e| e.into_inner()));
        for (_, tx) in pending {
            let _ = tx.send(Err(message.to_string()));
        }
    }
}

#[derive(Default)]
struct HubState {
    client: Option<BridgeClient>,
    generation: u64,
    server_port: u16,
    extension_connected: bool,
    extension_version: String,
    authorized_tab_id: Option<String>,
    authorized_tab_title: String,
    authorized_tab_url: String,
    debugger_attached: bool,
    last_error: String,
}

struct BridgeHub {
    state: StdMutex<HubState>,
    config: StdMutex<Option<BridgeConfig>>,
}

fn hub() -> &'static Arc<BridgeHub> {
    static HUB: OnceLock<Arc<BridgeHub>> = OnceLock::new();
    HUB.get_or_init(|| {
        Arc::new(BridgeHub {
            state: StdMutex::new(HubState::default()),
            config: StdMutex::new(None),
        })
    })
}

fn start_lock() -> &'static AsyncMutex<()> {
    static LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| AsyncMutex::new(()))
}

pub fn bridge_dir() -> PathBuf {
    let slug = cnx_protocol::AppIdentity::compiled_slug();
    let dot_dir = format!(".{slug}");
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(dot_dir)
        .join("browser-bridge")
}

pub fn is_bridge_endpoint(endpoint: &str) -> bool {
    let trimmed = endpoint.trim().trim_end_matches('/');
    trimmed.eq_ignore_ascii_case(BRIDGE_ENDPOINT)
        || trimmed.eq_ignore_ascii_case("bridge://")
        || trimmed.eq_ignore_ascii_case("codex-bridge://local")
        || trimmed.eq_ignore_ascii_case("codex-native-bridge://local")
}

fn generate_token() -> String {
    let mut bytes = [0u8; 24];
    rand::rng().fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn read_config_from_disk(dir: &Path) -> Option<BridgeConfig> {
    let raw = std::fs::read_to_string(dir.join(BRIDGE_CONFIG_FILE)).ok()?;
    let cfg: BridgeConfig = serde_json::from_str(&raw).ok()?;
    if cfg.port == 0 || cfg.token.trim().is_empty() {
        return None;
    }
    Some(cfg)
}

fn write_config_to_disk(dir: &Path, cfg: &BridgeConfig) -> Result<()> {
    ensure_bridge_dir(dir)?;
    let raw = serde_json::to_string_pretty(cfg)?;
    let path = dir.join(BRIDGE_CONFIG_FILE);
    std::fs::write(&path, raw)
        .with_context(|| format!("Failed to write bridge config in {}", dir.display()))?;
    let _ = restrict_path_permissions(&path, 0o600);
    Ok(())
}

fn write_bridge_config_js(dir: &Path, cfg: &BridgeConfig) -> Result<()> {
    ensure_bridge_dir(dir)?;
    let content = format!(
        "// Auto-generated by Codex Native. Safe to overwrite when re-running the install wizard.\nself.CODEX_BRIDGE_CONFIG = {{ port: {}, token: {:?} }};\n",
        cfg.port, cfg.token
    );
    let path = dir.join("bridge-config.js");
    std::fs::write(&path, content)
        .with_context(|| format!("Failed to write bridge-config.js in {}", dir.display()))?;
    let _ = restrict_path_permissions(&path, 0o600);
    let json_raw = serde_json::to_string_pretty(cfg)?;
    let json_path = dir.join(BRIDGE_RUNTIME_JSON_FILE);
    std::fs::write(&json_path, json_raw)
        .with_context(|| format!("Failed to write bridge-config.json in {}", dir.display()))?;
    let _ = restrict_path_permissions(&json_path, 0o600);
    Ok(())
}

fn current_config() -> Option<BridgeConfig> {
    if let Some(cfg) = hub()
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Some(cfg);
    }
    let dir = bridge_dir();
    let cfg = read_config_from_disk(&dir)?;
    *hub().config.lock().unwrap_or_else(|e| e.into_inner()) = Some(cfg.clone());
    Some(cfg)
}

pub fn browser_bridge_status() -> BrowserBridgeStatus {
    let st = hub().state.lock().unwrap_or_else(|e| e.into_inner());
    let dir = bridge_dir();
    let cfg = current_config();
    let port = if st.server_port != 0 {
        st.server_port
    } else {
        cfg.as_ref().map(|c| c.port).unwrap_or(0)
    };
    BrowserBridgeStatus {
        server_running: st.server_port != 0,
        extension_connected: st.extension_connected,
        port,
        endpoint: BRIDGE_ENDPOINT.to_string(),
        ws_url: if port != 0 {
            format!("ws://127.0.0.1:{port}{BRIDGE_WS_PATH}")
        } else {
            String::new()
        },
        extension_dir: dir.display().to_string(),
        extension_version: st.extension_version.clone(),
        authorized_tab_id: st.authorized_tab_id.clone(),
        authorized_tab_title: st.authorized_tab_title.clone(),
        authorized_tab_url: st.authorized_tab_url.clone(),
        debugger_attached: st.debugger_attached,
        last_error: st.last_error.clone(),
    }
}

async fn bind_bridge_listener(
    existing: Option<BridgeConfig>,
) -> Result<(TcpListener, BridgeConfig)> {
    if let Some(cfg) = existing {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", cfg.port)).await {
            let port = listener.local_addr()?.port();
            return Ok((
                listener,
                BridgeConfig {
                    port,
                    token: cfg.token,
                },
            ));
        }
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .context("Failed to bind local browser bridge WebSocket listener")?;
    let port = listener.local_addr()?.port();
    Ok((
        listener,
        BridgeConfig {
            port,
            token: generate_token(),
        },
    ))
}

pub async fn ensure_bridge_server() -> Result<BridgeConfig> {
    let _guard = start_lock().lock().await;
    {
        let st = hub().state.lock().unwrap_or_else(|e| e.into_inner());
        if st.server_port != 0 {
            drop(st);
            if let Some(cfg) = current_config() {
                return Ok(cfg);
            }
        }
    }
    let dir = bridge_dir();
    ensure_bridge_dir(&dir)?;
    let existing = read_config_from_disk(&dir);
    let (listener, cfg) = bind_bridge_listener(existing).await?;
    write_config_to_disk(&dir, &cfg)?;
    write_bridge_config_js(&dir, &cfg)?;
    {
        let mut st = hub().state.lock().unwrap_or_else(|e| e.into_inner());
        st.server_port = cfg.port;
    }
    *hub().config.lock().unwrap_or_else(|e| e.into_inner()) = Some(cfg.clone());
    tokio::spawn(run_bridge_listener(listener));
    Ok(cfg)
}

async fn run_bridge_listener(listener: TcpListener) {
    loop {
        match listener.accept().await {
            Ok((stream, _addr)) => {
                tokio::spawn(async move {
                    if let Err(err) = handle_incoming_connection(stream).await {
                        tracing::debug!("browser bridge connection ended: {err:#}");
                    }
                });
            }
            Err(err) => {
                tracing::warn!("browser bridge accept failed: {err}");
                sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn handle_incoming_connection(stream: tokio::net::TcpStream) -> Result<()> {
    if !stream.peer_addr()?.ip().is_loopback() {
        bail!("rejected non-loopback browser bridge peer");
    }
    let cfg = current_config()
        .or_else(|| read_config_from_disk(&bridge_dir()))
        .ok_or_else(|| anyhow::anyhow!("browser bridge is not configured"))?;
    let (ws, target) = CdpWebSocket::accept(stream).await?;
    let path = target.split('?').next().unwrap_or(target.as_str());
    if path != BRIDGE_WS_PATH {
        let (_, mut writer) = ws.into_parts();
        let _ = writer.close().await;
        bail!("rejected bridge socket on unexpected path '{path}'");
    }
    let (mut reader, mut writer) = ws.into_parts();
    // Authenticate with the first WebSocket text frame so the bearer token never
    // appears in URLs or proxy/access logs.
    let first_raw = match timeout(Duration::from_secs(5), reader.recv_text()).await {
        Ok(Ok(raw)) => raw,
        Ok(Err(err)) => {
            let _ = writer.close().await;
            bail!("bridge client disconnected during auth handshake: {err:#}");
        }
        Err(_) => {
            let _ = writer.close().await;
            bail!("bridge client auth handshake timed out");
        }
    };
    let first_msg: Value = serde_json::from_str(&first_raw).unwrap_or(Value::Null);
    let hello_type = first_msg.get("type").and_then(Value::as_str).unwrap_or("");
    let token = first_msg.get("token").and_then(Value::as_str).unwrap_or("");
    if hello_type != "hello" || !constant_time_eq(token.as_bytes(), cfg.token.as_bytes()) {
        {
            let mut st = hub().state.lock().unwrap_or_else(|e| e.into_inner());
            if !st.extension_connected {
                st.last_error = "Browser bridge extension auth token mismatch — reload the unpacked extension in chrome://extensions/ or wait for auto-refresh.".to_string();
            }
        }
        let _ = writer.close().await;
        bail!("rejected bridge socket: missing/invalid auth frame");
    }
    if let Err(err) = writer.send_text("{\"type\":\"auth_ok\"}").await {
        let _ = writer.close().await;
        bail!("failed to send bridge auth acknowledgement: {err:#}");
    }
    let (out_tx, mut out_rx) = mpsc::channel::<String>(128);
    let writer_task = tokio::spawn(async move {
        while let Some(payload) = out_rx.recv().await {
            if writer.send_text(&payload).await.is_err() {
                break;
            }
        }
        let _ = writer.close().await;
    });
    let client = BridgeClient {
        inner: Arc::new(BridgeClientInner {
            next_id: AtomicU64::new(1),
            tx: out_tx,
            pending: StdMutex::new(HashMap::new()),
        }),
    };
    let generation = {
        let mut st = hub().state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = st.client.take() {
            old.fail_pending("Browser bridge reconnected with a newer extension socket");
        }
        st.generation = st.generation.wrapping_add(1);
        st.client = Some(client.clone());
        st.extension_connected = true;
        st.last_error.clear();
        st.generation
    };
    handle_extension_message(&client, first_raw);

    let result = loop {
        match reader.recv_text().await {
            Ok(raw) => handle_extension_message(&client, raw),
            Err(err) => break Err(err),
        }
    };

    writer_task.abort();
    client.fail_pending("Browser bridge extension disconnected");
    let mut st = hub().state.lock().unwrap_or_else(|e| e.into_inner());
    if st.generation == generation {
        st.client = None;
        st.extension_connected = false;
        st.debugger_attached = false;
        st.authorized_tab_id = None;
        st.authorized_tab_title.clear();
        st.authorized_tab_url.clear();
    }
    result
}

fn handle_extension_message(client: &BridgeClient, raw: String) {
    let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    // Ignore late frames from superseded connections so stale hello/auth events
    // cannot overwrite the current authorized-tab status.
    let is_current = {
        let st = hub().state.lock().unwrap_or_else(|e| e.into_inner());
        st.client
            .as_ref()
            .map(|current| Arc::ptr_eq(&current.inner, &client.inner))
            .unwrap_or(false)
    };
    if !is_current {
        return;
    }
    if let Some(id) = msg.get("id").and_then(Value::as_u64) {
        let pending = client
            .inner
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        if let Some(tx) = pending {
            let outcome = if let Some(error) = msg.get("error") {
                Err(error
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| error.to_string()))
            } else {
                Ok(msg.get("result").cloned().unwrap_or(Value::Null))
            };
            let _ = tx.send(outcome);
        }
        return;
    }
    let msg_type = msg.get("type").and_then(Value::as_str).unwrap_or("");
    let mut st = hub().state.lock().unwrap_or_else(|e| e.into_inner());
    match msg_type {
        "hello" | "auth" => {
            st.extension_version = msg
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or(&st.extension_version)
                .to_string();
            st.debugger_attached = msg
                .get("attached")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let tab_id = msg
                .get("authorizedTabId")
                .and_then(Value::as_str)
                .map(str::to_string);
            st.authorized_tab_id = tab_id;
            if let Some(tab) = msg.get("tab") {
                st.authorized_tab_title = tab
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                st.authorized_tab_url = tab
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
            } else {
                st.authorized_tab_title.clear();
                st.authorized_tab_url.clear();
            }
        }
        "error" => {
            st.last_error = msg
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("extension error")
                .to_string();
        }
        _ => {}
    }
}

/// Writes the embedded unpacked MV3 extension plus the generated localhost config.
pub fn release_bridge_extension(dir: &Path, cfg: &BridgeConfig) -> Result<()> {
    ensure_bridge_dir(dir)?;
    std::fs::write(dir.join("manifest.json"), rendered_bridge_manifest_json())
        .context("Failed to write embedded bridge manifest.json")?;
    std::fs::write(dir.join("service_worker.js"), BRIDGE_SERVICE_WORKER_JS)
        .context("Failed to write embedded bridge service_worker.js")?;
    std::fs::write(dir.join("README.md"), BRIDGE_README_MD)
        .context("Failed to write embedded bridge README.md")?;
    write_bridge_config_js(dir, cfg)?;
    write_config_to_disk(dir, cfg)?;
    Ok(())
}

pub async fn ensure_bridge_runtime() -> Result<BridgeInstallInfo> {
    let cfg = ensure_bridge_server().await?;
    let dir = bridge_dir();
    release_bridge_extension(&dir, &cfg)?;
    Ok(BridgeInstallInfo {
        extension_dir: dir.display().to_string(),
        endpoint: BRIDGE_ENDPOINT.to_string(),
        ws_url: format!("ws://127.0.0.1:{}{BRIDGE_WS_PATH}", cfg.port),
        port: cfg.port,
        ..Default::default()
    })
}

/// Releases the extension files synchronously if a bridge config already exists on disk.
/// Used by launchers that need `--load-extension` path before entering async code.
pub fn ensure_bridge_runtime_sync() -> Result<BridgeInstallInfo> {
    let dir = bridge_dir();
    let cfg = read_config_from_disk(&dir).unwrap_or_else(|| BridgeConfig {
        port: 0,
        token: String::new(),
    });
    if cfg.port != 0 {
        release_bridge_extension(&dir, &cfg)?;
        return Ok(BridgeInstallInfo {
            extension_dir: dir.display().to_string(),
            endpoint: BRIDGE_ENDPOINT.to_string(),
            ws_url: format!("ws://127.0.0.1:{}{BRIDGE_WS_PATH}", cfg.port),
            port: cfg.port,
            ..Default::default()
        });
    }
    ensure_bridge_dir(&dir)?;
    std::fs::write(dir.join("manifest.json"), rendered_bridge_manifest_json())?;
    std::fs::write(dir.join("service_worker.js"), BRIDGE_SERVICE_WORKER_JS)?;
    std::fs::write(dir.join("README.md"), BRIDGE_README_MD)?;
    if !dir.join("bridge-config.js").exists() {
        write_bridge_config_js(
            &dir,
            &BridgeConfig {
                port: 0,
                token: String::new(),
            },
        )?;
    }
    Ok(BridgeInstallInfo {
        extension_dir: dir.display().to_string(),
        endpoint: BRIDGE_ENDPOINT.to_string(),
        ..Default::default()
    })
}

fn connected_client_now() -> Option<BridgeClient> {
    let st = hub().state.lock().unwrap_or_else(|e| e.into_inner());
    if st.server_port != 0 && st.extension_connected {
        st.client.clone()
    } else {
        None
    }
}

pub(crate) async fn connect_bridge_client_wait(wait: Duration) -> Result<BridgeClient> {
    let cfg = ensure_bridge_server().await?;
    let deadline = Instant::now() + wait;
    loop {
        if let Some(client) = connected_client_now() {
            return Ok(client);
        }
        if Instant::now() >= deadline {
            bail!(
                "Codex Native browser bridge extension is not connected yet (ws://127.0.0.1:{}{BRIDGE_WS_PATH}). \
                 Options: launch the dedicated browser (auto-loads the bridge extension), \
                 enable Chrome 144+ native remote debugging, or release the offline extension to {} \
                 and load it as an unpacked extension, then click its toolbar icon (ON).",
                cfg.port,
                bridge_dir().display()
            );
        }
        sleep(Duration::from_millis(100)).await;
    }
}

pub(crate) async fn connect_bridge_client() -> Result<BridgeClient> {
    connect_bridge_client_wait(Duration::from_secs(4)).await
}

pub(crate) fn parse_bridge_tabs(val: &Value) -> Vec<CdpTabInfo> {
    val.get("tabs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|tab| {
                    let id = tab.get("id")?.as_str()?.to_string();
                    let authorized = tab
                        .get("authorized")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    Some(CdpTabInfo {
                        id,
                        title: tab
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        url: tab
                            .get("url")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        active: authorized,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub async fn list_bridge_tabs() -> Result<Vec<CdpTabInfo>> {
    let client = connect_bridge_client_wait(Duration::from_millis(600)).await?;
    let val = client.call("tabs.list", json!({})).await?;
    Ok(parse_bridge_tabs(&val))
}

fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("pbcopy");
        c.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("clip");
        c.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("wl-copy");
        c.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    };
    let Ok(mut child) = cmd.spawn() else {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut c = std::process::Command::new("xclip");
            c.arg("-selection").arg("clipboard");
            c.stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if let Ok(mut child) = c.spawn() {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                return child.wait().map(|s| s.success()).unwrap_or(false);
            }
        }
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

fn reveal_folder_in_file_manager(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(target_os = "windows")]
    {
        let arg = format!("/select,{}", path.display());
        std::process::Command::new("explorer")
            .arg(arg)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }
}

pub fn open_browser_url(url: &str) -> Result<String> {
    let binary = discover_browser_binaries()
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("No Chrome/Chromium/Edge binary found on this machine"))?;
    let mut cmd = std::process::Command::new(&binary.executable_path);
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    cmd.arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .with_context(|| format!("Failed to open {} in {}", url, binary.name))?;
    Ok(binary.name)
}

pub fn open_native_remote_debug_page() -> Result<String> {
    let browser = open_browser_url("chrome://inspect/#remote-debugging")?;
    let brand = cnx_protocol::AppIdentity::from_environment().brand_name;
    Ok(format!(
        "Opened chrome://inspect/#remote-debugging in {browser}. On Chrome 144+, enable the native remote debugging toggle and click Allow once when {brand} connects (paste ws/http endpoint or use :9222)."
    ))
}

pub async fn run_bridge_install_wizard() -> Result<BridgeInstallInfo> {
    let mut info = ensure_bridge_runtime().await?;
    let dir = bridge_dir();
    let brand = cnx_protocol::AppIdentity::from_environment().brand_name;
    info.copied_to_clipboard = copy_to_clipboard(&info.extension_dir);
    info.folder_revealed = reveal_folder_in_file_manager(&dir);
    match open_browser_url("chrome://extensions/") {
        Ok(_) => info.extensions_page_opened = true,
        Err(err) => {
            info.notice =
                format!("Extension files released, but couldn't open chrome://extensions/: {err}");
        }
    }
    if info.notice.is_empty() {
        info.notice = format!(
            "Released {brand} Browser Bridge to {}. Path copied to clipboard{}; chrome://extensions/ opened. Enable Developer mode, click 'Load unpacked', choose this folder, then click the bridge icon (ON) on the tab you want to share.",
            info.extension_dir,
            if info.copied_to_clipboard { "" } else { " (copy failed)" }
        );
    }
    Ok(info)
}

fn parse_leading_major(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok()
}

#[cfg(target_os = "macos")]
fn detect_installed_browser_version() -> (String, Option<u32>) {
    let candidates: &[(&str, &str)] = &[
        (
            "Google Chrome",
            "/Applications/Google Chrome.app/Contents/Info.plist",
        ),
        (
            "Google Chrome Canary",
            "/Applications/Google Chrome Canary.app/Contents/Info.plist",
        ),
        (
            "Microsoft Edge",
            "/Applications/Microsoft Edge.app/Contents/Info.plist",
        ),
        ("Chromium", "/Applications/Chromium.app/Contents/Info.plist"),
    ];
    for (name, plist) in candidates {
        if !Path::new(plist).is_file() {
            continue;
        }
        if let Ok(out) = std::process::Command::new("defaults")
            .args(["read", plist, "CFBundleShortVersionString"])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(major) = parse_leading_major(&text) {
                    return ((*name).to_string(), Some(major));
                }
            }
        }
    }
    (
        discover_browser_binaries()
            .into_iter()
            .next()
            .map(|b| b.name)
            .unwrap_or_else(|| "Google Chrome".into()),
        None,
    )
}

#[cfg(target_os = "windows")]
fn detect_installed_browser_version() -> (String, Option<u32>) {
    let roots: &[(&str, &str)] = &[
        ("Google Chrome", r"Google\Chrome\Application"),
        ("Microsoft Edge", r"Microsoft\Edge\Application"),
        ("Brave Browser", r"BraveSoftware\Brave-Browser\Application"),
    ];
    for (name, rel) in roots {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("PROGRAMFILES(X86)"))
            .or_else(|| std::env::var_os("PROGRAMFILES"))
            .map(PathBuf::from);
        let Some(base) = base else { continue };
        let dir = base.join(rel);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut best: Option<u32> = None;
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let raw = file_name.to_string_lossy();
            if let Some(major) = parse_leading_major(&raw) {
                if best.map(|b| major > b).unwrap_or(true) {
                    best = Some(major);
                }
            }
        }
        if best.is_some() {
            return ((*name).to_string(), best);
        }
    }
    (
        discover_browser_binaries()
            .into_iter()
            .next()
            .map(|b| b.name)
            .unwrap_or_else(|| "Google Chrome".into()),
        None,
    )
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn detect_installed_browser_version() -> (String, Option<u32>) {
    for (name, bin) in [
        ("Google Chrome", "google-chrome"),
        ("Chromium", "chromium"),
        ("Microsoft Edge", "microsoft-edge"),
    ] {
        if let Ok(out) = std::process::Command::new(bin).arg("--version").output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                let version_part = text.split_whitespace().last().unwrap_or("");
                if let Some(major) = parse_leading_major(version_part) {
                    return (name.to_string(), Some(major));
                }
            }
        }
    }
    (
        discover_browser_binaries()
            .into_iter()
            .next()
            .map(|b| b.name)
            .unwrap_or_else(|| "Google Chrome".into()),
        None,
    )
}

pub fn detect_browser_native_debug_support() -> BrowserNativeDebugInfo {
    let (browser_name, major_version) = detect_installed_browser_version();
    let zero_plugin_supported = major_version.map(|m| m >= 144).unwrap_or(false);
    let notice = match major_version {
        Some(major) if major >= 144 => format!(
            "{browser_name} {major} supports zero-plugin native remote debugging: open chrome://inspect/#remote-debugging and click Allow when connecting."
        ),
        Some(major) => format!(
            "{browser_name} {major} is older than 144; use the dedicated persistent browser auto-mount or the offline unpacked extension wizard."
        ),
        None => format!(
            "Could not detect {browser_name} major version; if you run Chrome 144+, open chrome://inspect/#remote-debugging, otherwise use the built-in extension channels."
        ),
    };
    BrowserNativeDebugInfo {
        browser_name,
        major_version,
        zero_plugin_supported,
        notice,
    }
}

fn find_ui_node<'a>(
    nodes: &'a [crate::tools::desktop::UiNode],
    needles: &[&str],
) -> Option<&'a crate::tools::desktop::UiNode> {
    nodes.iter().find(|node| {
        let name = node.name.to_lowercase();
        let value = node.value.as_deref().unwrap_or("").to_lowercase();
        needles
            .iter()
            .any(|needle| name.contains(needle) || value.contains(needle))
    })
}

async fn click_ui_node(
    backend: &Arc<dyn crate::tools::desktop::DesktopBackend>,
    app: &str,
    node: &crate::tools::desktop::UiNode,
) -> Result<()> {
    let x = node.x as f64 + node.width as f64 / 2.0;
    let y = node.y as f64 + node.height as f64 / 2.0;
    backend
        .click(crate::tools::desktop::ClickRequest {
            x,
            y,
            button: crate::tools::desktop::MouseButton::Left,
            double_click: false,
            background: false,
            app: Some(app.to_string()),
            target_node: Some(node.clone()),
        })
        .await?;
    Ok(())
}

/// Optional Accessibility-driven assistant for the offline unpacked-extension wizard.
/// Requires the user to have granted Accessibility permission to Codex Native.
pub async fn auto_guide_bridge_extension_install() -> Result<String> {
    let info = ensure_bridge_runtime().await?;
    let dir = bridge_dir();
    let copied = copy_to_clipboard(&info.extension_dir);
    let _ = open_browser_url("chrome://extensions/");
    sleep(Duration::from_millis(700)).await;

    let backend = crate::tools::desktop::default_backend();
    let windows = backend.list_windows().await.unwrap_or_default();
    let app = windows
        .iter()
        .find(|w| {
            let a = w.app.to_lowercase();
            a.contains("chrome")
                || a.contains("edge")
                || a.contains("chromium")
                || a.contains("brave")
        })
        .map(|w| w.app.clone())
        .unwrap_or_else(|| "Google Chrome".to_string());
    backend.focus_app(&app).await?;
    sleep(Duration::from_millis(400)).await;

    let nodes = backend.ui_tree(Some(&app), 10, 900).await?;
    let Some(dev_node) = find_ui_node(&nodes, &["developer mode", "开发者模式"]) else {
        bail!(
            "Could not find Chrome's Developer mode toggle in the Accessibility tree. Enable Accessibility permission for Codex Native, or install manually: chrome://extensions/ -> Developer mode -> Load unpacked -> {} (path {}).",
            dir.display(),
            if copied { "copied to clipboard" } else { "copy manually" }
        );
    };
    let dev_value = dev_node.value.as_deref().unwrap_or("").to_lowercase();
    let already_on = matches!(dev_value.as_str(), "1" | "true" | "on" | "yes" | "checked")
        || dev_value.contains("checked");
    if !already_on {
        click_ui_node(&backend, &app, dev_node).await?;
        sleep(Duration::from_millis(500)).await;
    }

    let nodes = backend.ui_tree(Some(&app), 10, 900).await?;
    let Some(load_node) = find_ui_node(
        &nodes,
        &[
            "load unpacked",
            "加载已解压的扩展程序",
            "加载已解压",
            "load unzipped",
        ],
    ) else {
        bail!(
            "Developer mode may now be enabled, but the 'Load unpacked' button was not found. Click Load unpacked manually and select {}.",
            dir.display()
        );
    };
    click_ui_node(&backend, &app, load_node).await?;
    sleep(Duration::from_millis(900)).await;

    #[cfg(target_os = "macos")]
    let goto_keys = vec!["cmd".to_string(), "shift".to_string(), "g".to_string()];
    #[cfg(not(target_os = "macos"))]
    let goto_keys = vec!["ctrl".to_string(), "l".to_string()];
    let _ = backend.hotkey_with_options(&goto_keys, None, false).await;
    sleep(Duration::from_millis(650)).await;
    let _ = backend
        .type_text_with_options(&info.extension_dir, None, None, false)
        .await;
    sleep(Duration::from_millis(450)).await;
    let enter_keys = vec!["return".to_string()];
    let _ = backend.hotkey(&enter_keys).await;
    sleep(Duration::from_millis(500)).await;
    let _ = backend.hotkey(&enter_keys).await;
    sleep(Duration::from_millis(500)).await;

    let brand = cnx_protocol::AppIdentity::from_environment().brand_name;
    Ok(format!(
        "Auto-guided Chrome extension install: Developer mode enabled, Load unpacked opened, and folder {} selected{}. Confirm the native dialog if it is still open, then click the {brand} Browser Bridge toolbar icon (ON) on the tab to share.",
        info.extension_dir,
        if copied { " (path copied to clipboard)" } else { "" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_bridge_endpoints_and_parses_tabs() {
        assert!(is_bridge_endpoint("bridge://local"));
        assert!(is_bridge_endpoint("bridge://local/"));
        assert!(is_bridge_endpoint("codex-bridge://local"));
        assert!(!is_bridge_endpoint("http://127.0.0.1:9222"));
        let tabs = parse_bridge_tabs(&json!({
            "tabs": [
                {"id": "11", "title": "SSO", "url": "https://intra.example", "active": false, "authorized": true},
                {"id": "12", "title": "Docs", "url": "https://docs.example", "active": true, "authorized": false}
            ]
        }));
        assert_eq!(tabs.len(), 2);
        assert!(tabs[0].active);
        assert_eq!(tabs[0].id, "11");
        assert!(!tabs[1].active);
    }

    #[test]
    fn constant_time_eq_works() {
        assert!(constant_time_eq(b"token-123", b"token-123"));
        assert!(!constant_time_eq(b"token-123", b"token-124"));
        assert!(!constant_time_eq(b"short", b"longer"));
    }

    #[test]
    fn embedded_extension_release_writes_manifest_worker_and_token_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = BridgeConfig {
            port: 9456,
            token: "random-token-value".into(),
        };
        release_bridge_extension(dir.path(), &cfg).unwrap();
        let manifest = std::fs::read_to_string(dir.path().join("manifest.json")).unwrap();
        assert!(manifest.contains("\"manifest_version\": 3"));
        assert!(manifest.contains("debugger"));
        let worker = std::fs::read_to_string(dir.path().join("service_worker.js")).unwrap();
        assert!(worker.contains("chrome.debugger"));
        assert!(worker.contains("tabs.list"));
        assert!(worker.contains("bridge.ping"));
        assert!(
            worker.len() < 20 * 1024,
            "bridge extension must stay under 20 KB"
        );
        let config_js = std::fs::read_to_string(dir.path().join("bridge-config.js")).unwrap();
        assert!(config_js.contains("port: 9456"));
        assert!(config_js.contains("random-token-value"));
        let runtime_json: BridgeConfig = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join("bridge-config.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(runtime_json.port, 9456);
        assert_eq!(runtime_json.token, "random-token-value");
        let loaded = read_config_from_disk(dir.path()).unwrap();
        assert_eq!(loaded.port, 9456);
        assert_eq!(loaded.token, "random-token-value");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("bridge-config.js"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }
}
