//! Mobile Remote Control state machine, pairing token management, multi-NIC / Tailscale probe,
//! zero-trust E2EE cloud relay client, and notification models.

pub mod e2ee;
pub mod net_probe;
pub mod push_notify;
pub mod pwa_ui;
pub mod qr;
pub mod relay_client;
pub mod ws_http;

use anyhow::{bail, Result};
use rand::RngExt as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use url::Url;

pub use e2ee::{build_relay_pairing_url, default_relay_e2ee_key_path, RelayE2eeKey};
pub use net_probe::{
    probe_network_cached, probe_network_interfaces_now, refresh_network_probe_cache,
    NetworkProbeSnapshot,
};
pub use push_notify::send_remote_webhook_notification;
pub use relay_client::{fetch_relay_quota_http, RelayClientSnapshot, RelayConnectionState};

pub const DEFAULT_REMOTE_CONTROL_PORT: u16 = 8788;
const PAIRING_TTL_SECS: u64 = 300;
const MAX_FAILED_ATTEMPTS_PER_MINUTE: usize = 8;

/// Four zero-manual-typing QR code channel tabs in Desktop Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteQrChannel {
    #[default]
    Lan,
    Tailscale,
    RelayPro,
    Custom,
}

impl RemoteQrChannel {
    pub const ALL: [RemoteQrChannel; 4] = [
        RemoteQrChannel::Lan,
        RemoteQrChannel::Tailscale,
        RemoteQrChannel::RelayPro,
        RemoteQrChannel::Custom,
    ];

    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::Lan => "局域网 Wi-Fi",
            Self::Tailscale => "Tailscale 组网",
            Self::RelayPro => "Pro 云中继",
            Self::Custom => "自定义域名",
        }
    }

    pub fn label_en(&self) -> &'static str {
        match self {
            Self::Lan => "LAN Wi-Fi",
            Self::Tailscale => "Tailscale Mesh",
            Self::RelayPro => "Pro Cloud Relay",
            Self::Custom => "Custom Domain",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteControlConfig {
    pub enabled: bool,
    pub bind_port: u16,
    pub allow_lan_or_tailscale: bool,
    pub advertise_host: String,
    pub qr_channel: RemoteQrChannel,
    pub relay_enabled: bool,
    pub relay_endpoint: String,
    pub relay_upgrade_url: String,
    pub push_webhook_url: String,
    pub push_on_approval: bool,
    pub push_on_completion: bool,
}

impl Default for RemoteControlConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_port: DEFAULT_REMOTE_CONTROL_PORT,
            allow_lan_or_tailscale: true,
            advertise_host: String::new(),
            qr_channel: RemoteQrChannel::Lan,
            relay_enabled: false,
            relay_endpoint: String::new(),
            relay_upgrade_url: String::new(),
            push_webhook_url: String::new(),
            push_on_approval: true,
            push_on_completion: true,
        }
    }
}

pub fn format_custom_advertise_url(raw_host: &str, port: u16) -> Option<String> {
    let host = raw_host.trim().trim_end_matches('/');
    if host.is_empty() {
        return None;
    }
    if host.contains("://") {
        Some(host.to_string())
    } else if host.contains(':') {
        Some(format!("http://{host}"))
    } else {
        Some(format!("http://{host}:{port}"))
    }
}

pub fn detect_reachable_urls(port: u16, allow_lan_or_tailscale: bool) -> ReachableRemoteUrls {
    let p = if port == 0 {
        DEFAULT_REMOTE_CONTROL_PORT
    } else {
        port
    };
    let loopback_url = format!("http://localhost:{p}");
    if !allow_lan_or_tailscale {
        return ReachableRemoteUrls {
            loopback_url,
            lan_url: None,
            tailscale_url: None,
            custom_url: None,
            probe: NetworkProbeSnapshot::default(),
        };
    }
    let probe = net_probe::probe_network_cached();
    let lan_url = probe.primary_lan_url(p);
    let tailscale_url = probe.primary_tailscale_url(p);
    ReachableRemoteUrls {
        loopback_url,
        lan_url,
        tailscale_url,
        custom_url: None,
        probe,
    }
}

impl RemoteControlConfig {
    pub fn effective_port(&self) -> u16 {
        if self.bind_port == 0 {
            DEFAULT_REMOTE_CONTROL_PORT
        } else {
            self.bind_port
        }
    }

    pub fn reachable_urls(&self) -> ReachableRemoteUrls {
        let p = self.effective_port();
        let mut urls = detect_reachable_urls(p, self.allow_lan_or_tailscale);
        if self.allow_lan_or_tailscale {
            if let Some(custom) = format_custom_advertise_url(&self.advertise_host, p) {
                if urls.lan_url.is_none() {
                    urls.lan_url = Some(custom.clone());
                }
                urls.custom_url = Some(custom);
            }
        }
        urls
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedRemoteDevice {
    pub device_id: String,
    pub device_name: String,
    pub token_sha256: String,
    pub paired_at: u64,
    pub last_seen_at: u64,
    pub last_ip: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPairingChallenge {
    pub nonce: String,
    pub pin_code: String,
    pub expires_at: u64,
}

impl PendingPairingChallenge {
    pub fn remaining_secs(&self, now_secs: u64) -> u64 {
        self.expires_at.saturating_sub(now_secs)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReachableRemoteUrls {
    pub loopback_url: String,
    pub lan_url: Option<String>,
    pub tailscale_url: Option<String>,
    #[serde(default)]
    pub custom_url: Option<String>,
    #[serde(default)]
    pub probe: NetworkProbeSnapshot,
}

impl ReachableRemoteUrls {
    pub fn preferred_qr_base_url(&self) -> &str {
        self.custom_url
            .as_deref()
            .or(self.tailscale_url.as_deref())
            .or(self.lan_url.as_deref())
            .unwrap_or(&self.loopback_url)
    }

    pub fn direct_url_for_channel(&self, channel: RemoteQrChannel) -> Option<&str> {
        match channel {
            RemoteQrChannel::Lan => self.lan_url.as_deref(),
            RemoteQrChannel::Tailscale => self.tailscale_url.as_deref(),
            RemoteQrChannel::Custom => self.custom_url.as_deref(),
            RemoteQrChannel::RelayPro => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteThreadSummary {
    pub id: String,
    pub title: String,
    pub running: bool,
    pub needs_approval: bool,
    pub needs_question: bool,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteImagePreview {
    pub mime_type: String,
    pub data_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteMessageView {
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub image_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<RemoteImagePreview>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePendingApprovalView {
    pub session_id: String,
    pub thread_title: String,
    pub tool_name: String,
    pub arguments_preview: String,
    pub reason: String,
    pub risk_level: String,
    pub risk_label: String,
    pub risk_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_image_data_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteQuestionOptionView {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteQuestionPromptView {
    pub question: String,
    pub options: Vec<RemoteQuestionOptionView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePendingQuestionView {
    pub session_id: String,
    pub thread_title: String,
    pub questions: Vec<RemoteQuestionPromptView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteHostSnapshot {
    pub host_name: String,
    pub workspace_name: String,
    pub active_session_id: Option<String>,
    pub active_model: String,
    pub available_models: Vec<String>,
    pub threads: Vec<RemoteThreadSummary>,
    pub transcripts: HashMap<String, Vec<RemoteMessageView>>,
    pub pending_approvals: Vec<RemotePendingApprovalView>,
    pub pending_questions: Vec<RemotePendingQuestionView>,
    pub latest_diff: String,
    #[serde(default)]
    pub voice_transcribe_available: bool,
    pub updated_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteApprovalAction {
    AllowOnce,
    AllowForSession,
    Deny,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RemoteInboundCommand {
    StartTurn {
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        prompt: String,
        #[serde(default)]
        images: Vec<cnx_protocol::types::ImageAttachment>,
    },
    SteerTurn {
        session_id: String,
        instruction: String,
    },
    StopTurn {
        session_id: String,
    },
    ResolveApproval {
        session_id: String,
        decision: RemoteApprovalAction,
    },
    AnswerQuestion {
        session_id: String,
        answers: Vec<Vec<String>>,
        #[serde(default)]
        cancelled: bool,
    },
    SelectModel {
        #[serde(default)]
        session_id: Option<String>,
        model: String,
    },
    RequestDiff {
        #[serde(default)]
        session_id: Option<String>,
    },
}

pub const MAX_REMOTE_IMAGES_PER_TURN: usize = 6;
pub const MAX_REMOTE_RAW_IMAGE_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_REMOTE_AUDIO_BYTES: usize = 10 * 1024 * 1024;

pub type RemoteAudioTranscriber = Arc<dyn Fn(&[u8], &str) -> Result<String> + Send + Sync>;

pub(crate) fn strip_data_url_prefix(raw: &str) -> (Option<&str>, &str) {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("data:") {
        if let Some((meta, b64)) = rest.split_once(";base64,") {
            let mime = meta.split(';').next().unwrap_or("").trim();
            let opt_mime = (!mime.is_empty()).then_some(mime);
            return (opt_mime, b64.trim());
        }
    }
    (None, trimmed)
}

pub(crate) fn decode_base64_clean(raw_b64: &str, max_decoded_bytes: usize) -> Result<Vec<u8>> {
    use base64::Engine as _;
    let (_, stripped) = strip_data_url_prefix(raw_b64);
    let max_b64_chars = max_decoded_bytes
        .saturating_mul(4)
        .saturating_div(3)
        .saturating_add(64);
    let cleaned: String = stripped
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    anyhow::ensure!(!cleaned.is_empty(), "Base64 payload must not be empty");
    anyhow::ensure!(
        cleaned.len() <= max_b64_chars,
        "Base64 payload exceeds maximum size ({max_decoded_bytes} bytes)"
    );
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .map_err(|e| anyhow::anyhow!("Invalid Base64 payload: {e}"))?;
    anyhow::ensure!(
        !decoded.is_empty() && decoded.len() <= max_decoded_bytes,
        "Decoded payload size ({}) out of bounds (1..={max_decoded_bytes})",
        decoded.len()
    );
    Ok(decoded)
}

/// Validates, decodes, downscales (max edge 1280px), and normalizes mobile-uploaded image attachments.
pub fn normalize_remote_image_attachments(
    raw_attachments: &[cnx_protocol::types::ImageAttachment],
) -> Result<Vec<cnx_protocol::types::ImageAttachment>> {
    use base64::Engine as _;
    anyhow::ensure!(
        raw_attachments.len() <= MAX_REMOTE_IMAGES_PER_TURN,
        "At most {MAX_REMOTE_IMAGES_PER_TURN} images can be attached per remote turn"
    );
    let mut normalized = Vec::with_capacity(raw_attachments.len());
    for (idx, att) in raw_attachments.iter().enumerate() {
        let (data_url_mime, _) = strip_data_url_prefix(&att.data_base64);
        let effective_mime = data_url_mime.unwrap_or(att.mime_type.as_str()).trim();
        let decoded = decode_base64_clean(&att.data_base64, MAX_REMOTE_RAW_IMAGE_BYTES)
            .map_err(|e| anyhow::anyhow!("Image #{}: {e}", idx + 1))?;
        let target_format = if effective_mime.eq_ignore_ascii_case("image/png") {
            "png"
        } else {
            "jpeg"
        };
        let processed = cnx_tools::tools::image_utils::process_encoded_image(
            &decoded,
            target_format,
            cnx_tools::tools::image_utils::DEFAULT_MAX_IMAGE_EDGE,
            82,
        )
        .map_err(|e| anyhow::anyhow!("Image #{} decode failed: {e}", idx + 1))?;
        normalized.push(cnx_protocol::types::ImageAttachment {
            mime_type: processed.mime_type,
            data_base64: base64::engine::general_purpose::STANDARD.encode(&processed.bytes),
            width: Some(processed.width),
            height: Some(processed.height),
        });
    }
    Ok(normalized)
}

/// Generates a lightweight inline JPEG thumbnail data-URL for mobile chat transcript rendering.
pub fn build_remote_image_thumbnail(
    att: &cnx_protocol::types::ImageAttachment,
    max_edge: u32,
) -> Option<RemoteImagePreview> {
    use base64::Engine as _;
    let decoded = decode_base64_clean(&att.data_base64, MAX_REMOTE_RAW_IMAGE_BYTES).ok()?;
    let processed = cnx_tools::tools::image_utils::process_encoded_image(
        &decoded,
        "jpeg",
        max_edge.clamp(96, 640),
        70,
    )
    .ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&processed.bytes);
    Some(RemoteImagePreview {
        mime_type: processed.mime_type.clone(),
        data_url: format!("data:{};base64,{b64}", processed.mime_type),
        width: att.width.or(Some(processed.original_width)),
        height: att.height.or(Some(processed.original_height)),
    })
}

#[derive(Clone, Debug)]
pub struct QueuedRemoteCommand {
    pub device_id: String,
    pub command: RemoteInboundCommand,
}

pub const OUTBOUND_REPLAY_BUFFER_CAP: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundReplayFrame {
    pub seq: u64,
    pub updated_at: u64,
    pub payload_json: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_stream_key: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct OutboundReplayBuffer {
    next_seq: u64,
    frames: VecDeque<OutboundReplayFrame>,
}

impl OutboundReplayBuffer {
    pub fn record(
        &mut self,
        snapshot: &RemoteHostSnapshot,
        partial_stream_key: Option<String>,
    ) -> (u64, String) {
        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        if let Some(ref key) = partial_stream_key {
            self.frames
                .retain(|f| f.partial_stream_key.as_deref() != Some(key.as_str()));
        } else if let Some(ref sid) = snapshot.active_session_id {
            let prefix = format!("stream:{sid}:");
            self.frames.retain(|f| {
                !f.partial_stream_key
                    .as_deref()
                    .is_some_and(|k| k.starts_with(&prefix))
            });
        }
        let payload_json = serde_json::to_string(&json!({
            "type": "snapshot",
            "seq": seq,
            "snapshot": snapshot,
        }))
        .unwrap_or_default();
        if self.frames.len() >= OUTBOUND_REPLAY_BUFFER_CAP {
            self.frames.pop_front();
        }
        self.frames.push_back(OutboundReplayFrame {
            seq,
            updated_at: snapshot.updated_at,
            payload_json: payload_json.clone(),
            partial_stream_key,
        });
        (seq, payload_json)
    }

    pub fn latest_seq(&self) -> u64 {
        self.next_seq
    }

    pub fn replay_since(&self, last_ack_seq: u64) -> Vec<OutboundReplayFrame> {
        self.frames
            .iter()
            .filter(|f| f.seq > last_ack_seq)
            .cloned()
            .collect()
    }
}

#[derive(Clone, Debug)]
pub(crate) enum GatewayBroadcastEvent {
    Snapshot(String),
    DeviceRevoked(String),
    Shutdown,
}

struct GatewayInner {
    devices_store_path: PathBuf,
    e2ee_key_path: PathBuf,
    e2ee_key: RelayE2eeKey,
    devices: Vec<PairedRemoteDevice>,
    active_challenge: Option<PendingPairingChallenge>,
    failed_attempts: HashMap<String, Vec<u64>>,
    snapshot: RemoteHostSnapshot,
    replay_buffer: OutboundReplayBuffer,
    recent_cmd_ids: VecDeque<String>,
    inbound_queue: VecDeque<QueuedRemoteCommand>,
    audio_transcriber: Option<RemoteAudioTranscriber>,
    listening_addr: Option<SocketAddr>,
    listener_task: Option<JoinHandle<()>>,
    relay_task: Option<JoinHandle<()>>,
    relay_active_spec: Option<(String, String)>,
}

pub struct RemoteControlGateway {
    inner: Mutex<GatewayInner>,
    relay_status: Arc<Mutex<RelayClientSnapshot>>,
    broadcast_tx: broadcast::Sender<GatewayBroadcastEvent>,
}

impl Default for RemoteControlGateway {
    fn default() -> Self {
        Self::new(default_remote_devices_path())
    }
}

pub fn default_remote_devices_path() -> PathBuf {
    cnx_protocol::paths::user_home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("remote_devices.json")
}

pub(crate) fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn restrict_owner_only_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

pub(crate) fn write_text_owner_only(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text.as_bytes())?;
    restrict_owner_only_permissions(&tmp);
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn sha256_hex(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut diff = ab.len() ^ bb.len();
    for i in 0..ab.len().max(bb.len()) {
        let x = *ab.get(i).unwrap_or(&0);
        let y = *bb.get(i).unwrap_or(&0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

fn random_alnum_token(len: usize) -> String {
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rng();
    (0..len)
        .map(|_| {
            let idx = rng.random_range(0..CHARSET.len());
            CHARSET[idx] as char
        })
        .collect()
}

fn persist_devices_atomic(path: &Path, devices: &[PairedRemoteDevice]) -> Result<()> {
    let data = serde_json::to_string_pretty(devices)?;
    write_text_owner_only(path, &data)
}

impl RemoteControlGateway {
    pub fn new(devices_store_path: PathBuf) -> Self {
        let devices: Vec<PairedRemoteDevice> = std::fs::read_to_string(&devices_store_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let e2ee_key_path = devices_store_path
            .with_file_name("relay_e2ee")
            .with_extension("key");
        let e2ee_key = RelayE2eeKey::load_or_create(&e2ee_key_path)
            .unwrap_or_else(|_| RelayE2eeKey::generate());
        let fp = e2ee_key.fingerprint_short();
        let (broadcast_tx, _) = broadcast::channel(64);
        let relay_status = Arc::new(Mutex::new(RelayClientSnapshot {
            e2ee_fingerprint: fp,
            ..Default::default()
        }));
        Self {
            inner: Mutex::new(GatewayInner {
                devices_store_path,
                e2ee_key_path,
                e2ee_key,
                devices,
                active_challenge: None,
                failed_attempts: HashMap::new(),
                snapshot: RemoteHostSnapshot::default(),
                replay_buffer: OutboundReplayBuffer::default(),
                recent_cmd_ids: VecDeque::new(),
                inbound_queue: VecDeque::new(),
                audio_transcriber: None,
                listening_addr: None,
                listener_task: None,
                relay_task: None,
                relay_active_spec: None,
            }),
            relay_status,
            broadcast_tx,
        }
    }

    pub(crate) fn subscribe_events(&self) -> broadcast::Receiver<GatewayBroadcastEvent> {
        self.broadcast_tx.subscribe()
    }

    pub fn e2ee_key(&self) -> RelayE2eeKey {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .e2ee_key
            .clone()
    }

    pub fn e2ee_key_path(&self) -> PathBuf {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .e2ee_key_path
            .clone()
    }

    pub fn rotate_e2ee_key(&self) -> Result<RelayE2eeKey> {
        let key_path = self.e2ee_key_path();
        let next = RelayE2eeKey::rotate_and_save(&key_path)?;
        let fp = next.fingerprint_short();
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.e2ee_key = next.clone();
            guard.active_challenge = Some(new_pairing_challenge(PAIRING_TTL_SECS));
        }
        {
            let mut st = self.relay_status.lock().unwrap_or_else(|e| e.into_inner());
            st.e2ee_fingerprint = fp;
            st.updated_at = unix_now_secs();
        }
        Ok(next)
    }

    pub(crate) fn relay_status_arc(&self) -> Arc<Mutex<RelayClientSnapshot>> {
        Arc::clone(&self.relay_status)
    }

    pub fn relay_status(&self) -> RelayClientSnapshot {
        self.relay_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn stop_relay_tunnel(&self) {
        let prev = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.relay_active_spec = None;
            guard.relay_task.take()
        };
        if let Some(task) = prev {
            task.abort();
        }
        let mut st = self.relay_status.lock().unwrap_or_else(|e| e.into_inner());
        st.state = RelayConnectionState::Disabled;
        st.connected_clients = 0;
        st.last_error = None;
        st.updated_at = unix_now_secs();
    }

    pub fn sync_relay_tunnel(
        self: &Arc<Self>,
        cfg: &RemoteControlConfig,
        license_key: Option<&str>,
    ) {
        if !cfg.enabled || !cfg.relay_enabled {
            self.stop_relay_tunnel();
            return;
        }
        let endpoint = cfg.relay_endpoint.trim().to_string();
        let key = license_key.unwrap_or("").trim().to_string();
        if endpoint.is_empty() || key.is_empty() {
            let prev = {
                let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.relay_active_spec = None;
                guard.relay_task.take()
            };
            if let Some(task) = prev {
                task.abort();
            }
            let mut st = self.relay_status.lock().unwrap_or_else(|e| e.into_inner());
            st.state = RelayConnectionState::Disabled;
            st.endpoint = endpoint.clone();
            st.last_error = Some(if endpoint.is_empty() {
                "请填写 Pro 云中继节点地址".into()
            } else {
                "请填入 cnxp_ 激活码以连接云中继".into()
            });
            st.updated_at = unix_now_secs();
            return;
        }

        let spec = (endpoint.clone(), key.clone());
        let prev = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard.relay_active_spec.as_ref() == Some(&spec)
                && guard
                    .relay_task
                    .as_ref()
                    .is_some_and(|handle| !handle.is_finished())
            {
                if guard
                    .active_challenge
                    .as_ref()
                    .is_none_or(|c| c.expires_at <= unix_now_secs())
                {
                    guard.active_challenge = Some(new_pairing_challenge(PAIRING_TTL_SECS));
                }
                return;
            }
            guard.relay_active_spec = Some(spec);
            if guard
                .active_challenge
                .as_ref()
                .is_none_or(|c| c.expires_at <= unix_now_secs())
            {
                guard.active_challenge = Some(new_pairing_challenge(PAIRING_TTL_SECS));
            }
            guard.relay_task.take()
        };
        if let Some(old_task) = prev {
            old_task.abort();
        }

        let handle = relay_client::spawn_relay_tunnel_loop(
            Arc::clone(self),
            endpoint,
            key,
            Arc::clone(&self.relay_status),
        );
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.relay_task = Some(handle);
    }

    pub fn force_reconnect_relay(
        self: &Arc<Self>,
        cfg: &RemoteControlConfig,
        license_key: Option<&str>,
    ) {
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.relay_active_spec = None;
            if let Some(old) = guard.relay_task.take() {
                old.abort();
            }
        }
        self.sync_relay_tunnel(cfg, license_key);
    }

    pub fn listening_addr(&self) -> Option<SocketAddr> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .listening_addr
    }

    pub fn is_running(&self) -> bool {
        self.listening_addr().is_some()
    }

    pub async fn start_or_rebind(
        self: &Arc<Self>,
        cfg: &RemoteControlConfig,
    ) -> Result<SocketAddr> {
        let port = cfg.effective_port();
        let ip = if cfg.allow_lan_or_tailscale {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        };
        let target_addr = SocketAddr::new(ip, port);

        if self.listening_addr() == Some(target_addr) {
            return Ok(target_addr);
        }
        self.stop_local_listener();

        let (local_addr, handle) =
            ws_http::spawn_gateway_listener(Arc::clone(self), target_addr).await?;
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.listening_addr = Some(local_addr);
        guard.listener_task = Some(handle);
        if guard
            .active_challenge
            .as_ref()
            .is_none_or(|c| c.expires_at <= unix_now_secs())
        {
            guard.active_challenge = Some(new_pairing_challenge(PAIRING_TTL_SECS));
        }
        Ok(local_addr)
    }

    fn stop_local_listener(&self) {
        let prev_task = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.listening_addr = None;
            guard.listener_task.take()
        };
        if let Some(task) = prev_task {
            task.abort();
        }
    }

    pub fn stop(&self) {
        self.stop_local_listener();
        self.stop_relay_tunnel();
        let _ = self.broadcast_tx.send(GatewayBroadcastEvent::Shutdown);
    }

    pub fn issue_pairing_challenge(&self) -> PendingPairingChallenge {
        let challenge = new_pairing_challenge(PAIRING_TTL_SECS);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.active_challenge = Some(challenge.clone());
        challenge
    }

    pub fn active_pairing_challenge(&self) -> Option<PendingPairingChallenge> {
        let now = unix_now_secs();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard
            .active_challenge
            .as_ref()
            .is_some_and(|c| c.expires_at <= now)
        {
            guard.active_challenge = None;
        }
        guard.active_challenge.clone()
    }

    pub fn active_pairing_qr(
        &self,
        base_url: &str,
    ) -> Option<(String, PendingPairingChallenge, qr::QrMatrix)> {
        let challenge = self.active_pairing_challenge()?;
        let clean = base_url.trim().trim_end_matches('/');
        if clean.is_empty() {
            return None;
        }
        let pair_url = format!("{clean}/#pair={}", challenge.nonce);
        let matrix = qr::QrMatrix::encode(pair_url.as_bytes()).ok()?;
        Some((pair_url, challenge, matrix))
    }

    pub fn active_pairing_qr_for_channel(
        &self,
        channel: RemoteQrChannel,
        cfg: &RemoteControlConfig,
        urls: &ReachableRemoteUrls,
    ) -> Option<(String, PendingPairingChallenge, qr::QrMatrix)> {
        let challenge = self.active_pairing_challenge()?;
        let pair_url = match channel {
            RemoteQrChannel::Lan | RemoteQrChannel::Tailscale | RemoteQrChannel::Custom => {
                let base = urls
                    .direct_url_for_channel(channel)?
                    .trim()
                    .trim_end_matches('/');
                if base.is_empty() {
                    return None;
                }
                format!("{base}/#mode=direct&pair={}", challenge.nonce)
            }
            RemoteQrChannel::RelayPro => {
                let relay_snap = self.relay_status();
                let room = relay_snap.quota.as_ref()?.room_slug.as_str();
                let key = self.e2ee_key();
                e2ee::build_relay_pairing_url(&cfg.relay_endpoint, room, &key, &challenge.nonce)?
            }
        };
        let matrix = qr::QrMatrix::encode(pair_url.as_bytes()).ok()?;
        Some((pair_url, challenge, matrix))
    }

    pub fn exchange_pairing_code(
        &self,
        submitted_code: &str,
        device_name: &str,
        peer_ip: Option<IpAddr>,
    ) -> Result<(String, PairedRemoteDevice)> {
        let code = submitted_code.trim();
        anyhow::ensure!(!code.is_empty(), "Pairing code must not be empty");
        let now = unix_now_secs();
        let ip_key = peer_ip
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "local".into());

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());

        {
            let attempts = guard.failed_attempts.entry(ip_key.clone()).or_default();
            attempts.retain(|&ts| now.saturating_sub(ts) < 60);
            if attempts.len() >= MAX_FAILED_ATTEMPTS_PER_MINUTE {
                bail!("Too many failed pairing attempts; wait 60 seconds and regenerate QR code");
            }
        }

        let Some(challenge) = guard.active_challenge.clone() else {
            guard.failed_attempts.entry(ip_key).or_default().push(now);
            bail!("No active pairing code; click Refresh QR in Desktop Settings");
        };
        if challenge.expires_at <= now {
            guard.active_challenge = None;
            guard.failed_attempts.entry(ip_key).or_default().push(now);
            bail!("Pairing code has expired; regenerate QR code in Desktop Settings");
        }

        let matched = constant_time_str_eq(code, &challenge.nonce)
            || constant_time_str_eq(code, &challenge.pin_code);
        if !matched {
            guard.failed_attempts.entry(ip_key).or_default().push(now);
            bail!("Invalid pairing code");
        }

        guard.active_challenge = None;
        guard.failed_attempts.remove(&ip_key);

        let raw_token = format!("cnxr_{}", random_alnum_token(40));
        let token_sha256 = sha256_hex(&raw_token);
        let clean_name: String = device_name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(48)
            .collect();
        let record = PairedRemoteDevice {
            device_id: format!("dev-{}", random_alnum_token(10)),
            device_name: if clean_name.is_empty() {
                "Mobile Device".into()
            } else {
                clean_name
            },
            token_sha256,
            paired_at: now,
            last_seen_at: now,
            last_ip: peer_ip.map(|ip| ip.to_string()),
        };
        guard.devices.push(record.clone());
        let _ = persist_devices_atomic(&guard.devices_store_path, &guard.devices);
        Ok((raw_token, record))
    }

    pub fn authenticate_token(&self, raw_token: &str, peer_ip: Option<IpAddr>) -> Option<String> {
        let trimmed = raw_token.trim();
        if !trimmed.starts_with("cnxr_") {
            return None;
        }
        let candidate_hash = sha256_hex(trimmed);
        let now = unix_now_secs();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for dev in &mut guard.devices {
            if constant_time_str_eq(&dev.token_sha256, &candidate_hash) {
                dev.last_seen_at = now;
                if let Some(ip) = peer_ip {
                    dev.last_ip = Some(ip.to_string());
                }
                return Some(dev.device_id.clone());
            }
        }
        None
    }

    pub fn is_device_active(&self, device_id: &str) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.devices.iter().any(|d| d.device_id == device_id)
    }

    pub fn paired_devices(&self) -> Vec<PairedRemoteDevice> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .devices
            .clone()
    }

    pub fn revoke_device(&self, device_id: &str) -> bool {
        let removed = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let before = guard.devices.len();
            guard.devices.retain(|d| d.device_id != device_id);
            let changed = guard.devices.len() != before;
            if changed {
                let _ = persist_devices_atomic(&guard.devices_store_path, &guard.devices);
            }
            changed
        };
        if removed {
            let _ = self
                .broadcast_tx
                .send(GatewayBroadcastEvent::DeviceRevoked(device_id.to_string()));
        }
        removed
    }

    pub fn publish_snapshot(&self, snapshot: RemoteHostSnapshot) {
        let auto_stream_key = snapshot.active_session_id.as_deref().and_then(|sid| {
            let running = snapshot
                .threads
                .iter()
                .any(|t| t.id == sid && t.running);
            if !running {
                return None;
            }
            let msg_count = snapshot
                .transcripts
                .get(sid)
                .map(|m| m.len())
                .unwrap_or(0);
            Some(format!("stream:{sid}:{msg_count}"))
        });
        self.publish_streaming_snapshot(snapshot, auto_stream_key);
    }

    pub fn publish_streaming_snapshot(
        &self,
        mut snapshot: RemoteHostSnapshot,
        partial_stream_key: Option<String>,
    ) -> u64 {
        snapshot.updated_at = unix_now_secs();
        let (seq, json_str) = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let (seq, payload) = guard.replay_buffer.record(&snapshot, partial_stream_key);
            guard.snapshot = snapshot;
            (seq, payload)
        };
        if !json_str.is_empty() {
            let _ = self
                .broadcast_tx
                .send(GatewayBroadcastEvent::Snapshot(json_str));
        }
        seq
    }

    pub fn latest_seq(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replay_buffer
            .latest_seq()
    }

    pub fn replay_since(&self, last_ack_seq: u64) -> Vec<OutboundReplayFrame> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replay_buffer
            .replay_since(last_ack_seq)
    }

    pub fn latest_snapshot(&self) -> RemoteHostSnapshot {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot
            .clone()
    }

    pub fn enqueue_inbound_command(&self, device_id: &str, command: RemoteInboundCommand) {
        let _ = self.enqueue_inbound_command_idempotent(device_id, None, command);
    }

    pub fn enqueue_inbound_command_idempotent(
        &self,
        device_id: &str,
        client_cmd_id: Option<&str>,
        command: RemoteInboundCommand,
    ) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cid) = client_cmd_id
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 128)
        {
            let dedup_key = format!("{device_id}:{cid}");
            if guard.recent_cmd_ids.iter().any(|k| k == &dedup_key) {
                return false;
            }
            if guard.recent_cmd_ids.len() >= 64 {
                guard.recent_cmd_ids.pop_front();
            }
            guard.recent_cmd_ids.push_back(dedup_key);
        }
        if guard.inbound_queue.len() >= 128 {
            guard.inbound_queue.pop_front();
        }
        guard.inbound_queue.push_back(QueuedRemoteCommand {
            device_id: device_id.to_string(),
            command,
        });
        true
    }

    pub fn drain_inbound_commands(&self) -> Vec<QueuedRemoteCommand> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.inbound_queue.drain(..).collect()
    }

    pub fn set_audio_transcriber(&self, transcriber: Option<RemoteAudioTranscriber>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.audio_transcriber = transcriber;
    }

    pub fn has_audio_transcriber(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .audio_transcriber
            .is_some()
    }

    pub fn transcribe_audio_bytes(&self, audio_bytes: &[u8], hint: &str) -> Result<String> {
        let cb = {
            let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.audio_transcriber.clone()
        };
        let Some(transcriber) = cb else {
            bail!("Host offline Whisper voice transcription is not configured");
        };
        transcriber(audio_bytes, hint)
    }
}

impl Drop for RemoteControlGateway {
    fn drop(&mut self) {
        self.stop();
    }
}

fn new_pairing_challenge(ttl_secs: u64) -> PendingPairingChallenge {
    let mut rng = rand::rng();
    let pin_num: u32 = rng.random_range(100_000..1_000_000);
    PendingPairingChallenge {
        nonce: random_alnum_token(24),
        pin_code: format!("{pin_num:06}"),
        expires_at: unix_now_secs().saturating_add(ttl_secs),
    }
}

pub fn build_webhook_payload(
    endpoint_url: &str,
    event_kind: &str,
    title: &str,
    body: &str,
    console_url: Option<&str>,
) -> Value {
    let path = Url::parse(endpoint_url)
        .ok()
        .map(|u| u.path().to_ascii_lowercase())
        .unwrap_or_default();
    let full_text = match console_url.filter(|u| !u.trim().is_empty()) {
        Some(url) => format!("{title}\n{body}\nConsole: {url}"),
        None => format!("{title}\n{body}"),
    };

    if path.contains("/open-apis/bot/") {
        json!({
            "msg_type": "text",
            "content": { "text": full_text }
        })
    } else if path.contains("/robot/send") {
        json!({
            "msgtype": "text",
            "text": { "content": full_text }
        })
    } else if path.contains("/services/") || path.contains("/hooks/") {
        json!({ "text": full_text })
    } else {
        json!({
            "event": event_kind,
            "title": title,
            "body": body,
            "message": body,
            "text": full_text,
            "content": full_text,
            "url": console_url.unwrap_or(""),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_to_one_pairing_issues_hashed_capability_token_and_revokes_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("remote_devices.json");
        let gw = RemoteControlGateway::new(store.clone());

        let challenge = gw.issue_pairing_challenge();
        assert_eq!(challenge.pin_code.len(), 6);
        let (pair_url, _, matrix) = gw
            .active_pairing_qr("http://localhost:8788")
            .expect("should encode pairing QR");
        assert!(pair_url.contains(&challenge.nonce));
        assert!(matrix.size >= 29);

        assert!(gw
            .exchange_pairing_code("000000", "Attacker", None)
            .is_err());

        let (raw_token, dev) = gw
            .exchange_pairing_code(&challenge.pin_code, "My iPhone", None)
            .unwrap();
        assert!(raw_token.starts_with("cnxr_"));
        assert_ne!(dev.token_sha256, raw_token);

        assert!(gw
            .exchange_pairing_code(&challenge.nonce, "Second Phone", None)
            .is_err());

        let on_disk = std::fs::read_to_string(&store).unwrap();
        assert!(!on_disk.contains(&raw_token));
        assert!(on_disk.contains(&dev.token_sha256));

        assert_eq!(
            gw.authenticate_token(&raw_token, None).as_deref(),
            Some(dev.device_id.as_str())
        );
        assert!(gw.revoke_device(&dev.device_id));
        assert!(gw.authenticate_token(&raw_token, None).is_none());
    }

    #[test]
    fn four_channel_qr_switcher_and_e2ee_key_rotation_work() {
        let dir = tempfile::tempdir().unwrap();
        let gw = RemoteControlGateway::new(dir.path().join("remote_devices.json"));
        let challenge = gw.issue_pairing_challenge();

        let urls = ReachableRemoteUrls {
            loopback_url: "http://localhost:8788".into(),
            lan_url: Some("http://localhost:8788".into()),
            tailscale_url: Some("http://localhost:8789".into()),
            custom_url: Some("http://localhost:9443".into()),
            probe: NetworkProbeSnapshot::default(),
        };
        let cfg = RemoteControlConfig {
            enabled: true,
            relay_enabled: true,
            relay_endpoint: "ws://localhost:8790".into(),
            ..Default::default()
        };

        let (lan_qr, _, _) = gw
            .active_pairing_qr_for_channel(RemoteQrChannel::Lan, &cfg, &urls)
            .unwrap();
        assert!(lan_qr.starts_with("http://localhost:8788/#mode=direct&pair="));
        assert!(lan_qr.contains(&challenge.nonce));

        let (ts_qr, _, _) = gw
            .active_pairing_qr_for_channel(RemoteQrChannel::Tailscale, &cfg, &urls)
            .unwrap();
        assert!(ts_qr.starts_with("http://localhost:8789/#mode=direct&pair="));

        assert!(gw
            .active_pairing_qr_for_channel(RemoteQrChannel::RelayPro, &cfg, &urls)
            .is_none());
        {
            let mut st = gw.relay_status.lock().unwrap();
            st.quota = Some(cnx_protocol::relay_api::RelayQuotaSnapshot {
                key_id: "k1234".into(),
                tier: cnx_protocol::relay_api::RelayTier::Pro,
                room_slug: "rm-fixed99".into(),
                monthly_quota_bytes: 1024 * 1024,
                used_bytes: 0,
                max_frame_bytes: 1024 * 1024,
                expires_at: unix_now_secs() + 3600,
                max_hosts: 2,
                max_clients: 4,
            });
        }
        let (relay_qr, _, _) = gw
            .active_pairing_qr_for_channel(RemoteQrChannel::RelayPro, &cfg, &urls)
            .unwrap();
        assert!(relay_qr.starts_with("http://localhost:8790/#room=rm-fixed99&k="));

        let old_fp = gw.e2ee_key().fingerprint_short();
        let rotated = gw.rotate_e2ee_key().unwrap();
        assert_ne!(rotated.fingerprint_short(), old_fp);
    }

    #[test]
    fn builds_route_adapted_notification_payloads() {
        let bot = build_webhook_payload(
            "http://localhost:9000/open-apis/bot/v2/hook/test",
            "approval_required",
            "Approval Needed",
            "bash: cargo test",
            Some("http://localhost:8788"),
        );
        assert_eq!(bot["msg_type"], "text");

        let generic = build_webhook_payload(
            "http://localhost:9000/notify",
            "approval_required",
            "Approval Needed",
            "bash: cargo test",
            Some("http://localhost:8788"),
        );
        assert_eq!(generic["event"], "approval_required");
        assert!(generic["text"].as_str().unwrap().contains("localhost:8788"));
    }

    #[tokio::test]
    async fn full_duplex_http_and_websocket_pairing_command_and_instant_revocation_e2e() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let dir = tempfile::tempdir().unwrap();
        let gw = Arc::new(RemoteControlGateway::new(dir.path().join("devices.json")));
        let challenge = gw.issue_pairing_challenge();
        gw.publish_snapshot(RemoteHostSnapshot {
            host_name: "Codex Native".into(),
            workspace_name: "demo-repo".into(),
            ..Default::default()
        });
        let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 51234);

        let (mut pair_client, pair_server) = tokio::io::duplex(65536);
        let gw_pair = Arc::clone(&gw);
        let pair_srv_task =
            tokio::spawn(
                async move { ws_http::serve_connection(pair_server, peer, gw_pair).await },
            );

        let pair_body = serde_json::to_vec(&json!({
            "code": challenge.pin_code,
            "device_name": "E2E iPhone",
        }))
        .unwrap();
        let pair_req = format!(
            "POST /api/pair HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            pair_body.len()
        );
        pair_client.write_all(pair_req.as_bytes()).await.unwrap();
        pair_client.write_all(&pair_body).await.unwrap();
        pair_srv_task.await.unwrap().unwrap();
        let mut pair_resp = Vec::new();
        pair_client.read_to_end(&mut pair_resp).await.unwrap();
        let pair_str = String::from_utf8_lossy(&pair_resp);
        assert!(pair_str.starts_with("HTTP/1.1 200 OK"));
        let json_part = pair_str.split("\r\n\r\n").nth(1).unwrap();
        let pair_val: Value = serde_json::from_str(json_part).unwrap();
        let raw_token = pair_val["token"].as_str().unwrap().to_string();
        let device_id = pair_val["device_id"].as_str().unwrap().to_string();

        let (mut ws_client, ws_server) = tokio::io::duplex(65536);
        let gw_ws = Arc::clone(&gw);
        let ws_srv_task =
            tokio::spawn(async move { ws_http::serve_connection(ws_server, peer, gw_ws).await });

        let ws_req = format!(
            "GET /ws?token={raw_token} HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        ws_client.write_all(ws_req.as_bytes()).await.unwrap();
        let mut hdr_buf = [0u8; 256];
        let mut read_len = 0usize;
        while !hdr_buf[..read_len].windows(4).any(|w| w == b"\r\n\r\n") {
            let n = ws_client
                .read(&mut hdr_buf[read_len..read_len + 1])
                .await
                .unwrap();
            assert!(n > 0);
            read_len += n;
        }
        let upgrade_head = String::from_utf8_lossy(&hdr_buf[..read_len]);
        assert!(upgrade_head.contains("101 Switching Protocols"));

        let init_frame = ws_http::read_ws_frame(&mut ws_client)
            .await
            .unwrap()
            .expect("initial snapshot frame");
        assert_eq!(init_frame.opcode, ws_http::WsOpcode::Text);
        let init_json: Value = serde_json::from_slice(&init_frame.payload).unwrap();
        assert_eq!(init_json["snapshot"]["workspace_name"], "demo-repo");

        let (mut cmd_client, cmd_server) = tokio::io::duplex(65536);
        let gw_cmd = Arc::clone(&gw);
        let cmd_srv_task =
            tokio::spawn(async move { ws_http::serve_connection(cmd_server, peer, gw_cmd).await });

        let cmd_body = serde_json::to_vec(&json!({
            "action": "resolve_approval",
            "session_id": "sess-1",
            "decision": "allow_once",
        }))
        .unwrap();
        let cmd_req = format!(
            "POST /api/command HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {raw_token}\r\nContent-Length: {}\r\n\r\n",
            cmd_body.len()
        );
        cmd_client.write_all(cmd_req.as_bytes()).await.unwrap();
        cmd_client.write_all(&cmd_body).await.unwrap();
        cmd_srv_task.await.unwrap().unwrap();
        let mut cmd_resp = Vec::new();
        cmd_client.read_to_end(&mut cmd_resp).await.unwrap();
        assert!(String::from_utf8_lossy(&cmd_resp).starts_with("HTTP/1.1 200 OK"));
        let drained = gw.drain_inbound_commands();
        assert_eq!(drained.len(), 1);
        assert_eq!(
            drained[0].command,
            RemoteInboundCommand::ResolveApproval {
                session_id: "sess-1".into(),
                decision: RemoteApprovalAction::AllowOnce,
            }
        );

        assert!(gw.revoke_device(&device_id));
        let close_frame = ws_http::read_ws_frame(&mut ws_client)
            .await
            .unwrap()
            .expect("revocation close frame");
        assert_eq!(close_frame.opcode, ws_http::WsOpcode::Close);
        let code = u16::from_be_bytes([close_frame.payload[0], close_frame.payload[1]]);
        assert_eq!(code, 4001);
        ws_srv_task.await.unwrap().unwrap();
    }

    fn make_test_png(width: u32, height: u32) -> Vec<u8> {
        use std::io::Write as _;
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in bytes {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    crc = if (crc & 1) != 0 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }
        fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(tag);
            out.extend_from_slice(data);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        }
        let mut raw_rows = Vec::with_capacity((height as usize) * (1 + (width as usize) * 3));
        for y in 0..height {
            raw_rows.push(0u8); // filter type None
            for x in 0..width {
                raw_rows.extend_from_slice(&[(x % 251) as u8, (y % 251) as u8, 128u8]);
            }
        }
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(&raw_rows).unwrap();
        let idat = enc.finish().unwrap();

        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
        push_chunk(&mut png, b"IHDR", &ihdr);
        push_chunk(&mut png, b"IDAT", &idat);
        push_chunk(&mut png, b"IEND", &[]);
        png
    }

    #[tokio::test]
    async fn multimodal_image_normalization_and_voice_transcribe_endpoint_e2e() {
        use base64::Engine as _;
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        // 1. Generate a real 1600x900 PNG image in memory and verify downscaling to 1280x720
        let png_bytes = make_test_png(1600, 900);
        let data_url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png_bytes)
        );
        let raw_att = cnx_protocol::types::ImageAttachment {
            mime_type: "image/png".into(),
            data_base64: data_url,
            width: None,
            height: None,
        };
        let normalized =
            normalize_remote_image_attachments(std::slice::from_ref(&raw_att)).unwrap();
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].mime_type, "image/png");
        assert_eq!(normalized[0].width, Some(1280));
        assert_eq!(normalized[0].height, Some(720));

        let thumb = build_remote_image_thumbnail(&normalized[0], 320).expect("thumbnail");
        assert_eq!(thumb.mime_type, "image/jpeg");
        assert!(thumb.data_url.starts_with("data:image/jpeg;base64,"));

        // Enforce 6-image per-turn cap
        let too_many = vec![raw_att.clone(); MAX_REMOTE_IMAGES_PER_TURN + 1];
        assert!(normalize_remote_image_attachments(&too_many).is_err());

        // 2. Pair a mobile client, register an audio transcriber, and verify POST /api/command
        //    with image-only StartTurn + POST /api/transcribe round-trip over duplex HTTP
        let dir = tempfile::tempdir().unwrap();
        let gw = Arc::new(RemoteControlGateway::new(dir.path().join("devices.json")));
        gw.set_audio_transcriber(Some(Arc::new(|bytes: &[u8], hint: &str| {
            Ok(format!("transcribed {} bytes ({hint})", bytes.len()))
        })));
        let challenge = gw.issue_pairing_challenge();
        let (raw_token, _) = gw
            .exchange_pairing_code(&challenge.pin_code, "Mobile PWA", None)
            .unwrap();
        let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 51235);

        // Image-only StartTurn via POST /api/command
        let (mut img_client, img_server) = tokio::io::duplex(256 * 1024);
        let gw_img = Arc::clone(&gw);
        let img_srv =
            tokio::spawn(async move { ws_http::serve_connection(img_server, peer, gw_img).await });
        let cmd_body = serde_json::to_vec(&json!({
            "action": "start_turn",
            "session_id": null,
            "prompt": "",
            "images": normalized,
        }))
        .unwrap();
        let req_head = format!(
            "POST /api/command HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {raw_token}\r\nContent-Length: {}\r\n\r\n",
            cmd_body.len()
        );
        img_client.write_all(req_head.as_bytes()).await.unwrap();
        img_client.write_all(&cmd_body).await.unwrap();
        img_srv.await.unwrap().unwrap();
        let mut img_resp = Vec::new();
        img_client.read_to_end(&mut img_resp).await.unwrap();
        assert!(String::from_utf8_lossy(&img_resp).starts_with("HTTP/1.1 200 OK"));
        let queued = gw.drain_inbound_commands();
        assert_eq!(queued.len(), 1);
        match &queued[0].command {
            RemoteInboundCommand::StartTurn { prompt, images, .. } => {
                assert!(prompt.is_empty());
                assert_eq!(images.len(), 1);
                assert_eq!(images[0].width, Some(1280));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        // Voice audio upload via POST /api/transcribe
        let (mut aud_client, aud_server) = tokio::io::duplex(65536);
        let gw_aud = Arc::clone(&gw);
        let aud_srv =
            tokio::spawn(async move { ws_http::serve_connection(aud_server, peer, gw_aud).await });
        let fake_audio = b"OggS-simulated-mobile-voice-clip";
        let aud_body = serde_json::to_vec(&json!({
            "mime_type": "audio/ogg",
            "file_name": "voice.ogg",
            "data_base64": base64::engine::general_purpose::STANDARD.encode(fake_audio),
        }))
        .unwrap();
        let aud_head = format!(
            "POST /api/transcribe HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {raw_token}\r\nContent-Length: {}\r\n\r\n",
            aud_body.len()
        );
        aud_client.write_all(aud_head.as_bytes()).await.unwrap();
        aud_client.write_all(&aud_body).await.unwrap();
        aud_srv.await.unwrap().unwrap();
        let mut aud_resp = Vec::new();
        aud_client.read_to_end(&mut aud_resp).await.unwrap();
        let aud_str = String::from_utf8_lossy(&aud_resp);
        assert!(aud_str.starts_with("HTTP/1.1 200 OK"));
        let aud_json: Value =
            serde_json::from_str(aud_str.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(
            aud_json["text"],
            format!(
                "transcribed {} bytes (voice.ogg|audio/ogg)",
                fake_audio.len()
            )
        );
    }

    #[test]
    fn outbound_replay_buffer_deduplicates_superseded_partials_and_replays_missed_seqs() {
        let dir = tempfile::tempdir().unwrap();
        let gw = RemoteControlGateway::new(dir.path().join("devices.json"));

        let mut s1 = RemoteHostSnapshot {
            host_name: "Host".into(),
            workspace_name: "repo".into(),
            active_session_id: Some("sess-1".into()),
            ..Default::default()
        };
        let seq1 = gw.publish_streaming_snapshot(s1.clone(), None);
        assert_eq!(seq1, 1);

        // Two intermediate partial streaming deltas for the same step: seq 2 must be superseded by seq 3
        s1.latest_diff = "partial-1".into();
        let seq2 = gw.publish_streaming_snapshot(s1.clone(), Some("stream:sess-1:2".into()));
        assert_eq!(seq2, 2);

        s1.latest_diff = "partial-2".into();
        let seq3 = gw.publish_streaming_snapshot(s1.clone(), Some("stream:sess-1:2".into()));
        assert_eq!(seq3, 3);

        let missed_while_streaming = gw.replay_since(1);
        assert_eq!(missed_while_streaming.len(), 1);
        assert_eq!(missed_while_streaming[0].seq, 3);
        assert!(missed_while_streaming[0].payload_json.contains("partial-2"));

        // Finalized turn clears superseded partial frames for sess-1
        s1.latest_diff = "final-turn".into();
        let seq4 = gw.publish_streaming_snapshot(s1.clone(), None);
        assert_eq!(seq4, 4);
        let missed_after_final = gw.replay_since(1);
        assert_eq!(missed_after_final.len(), 1);
        assert_eq!(missed_after_final[0].seq, 4);
        assert_eq!(gw.latest_seq(), 4);
    }
}
