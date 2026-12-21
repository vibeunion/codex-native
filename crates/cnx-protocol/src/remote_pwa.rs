//! Self-contained responsive Mobile PWA HTML & Web App Manifest shared by
//! `RemoteControlGateway` (direct LAN / Tailscale HTTP+WS) and `cnx-relayd`
//! (zero-knowledge E2EE AES-256-GCM WebSocket tunnel via `#room=...&k=...&pair=...`).
//!
//! Zero external CDN scripts so LAN, Tailscale, China mainland cloud nodes, and offline mobile
//! environments load immediately.

pub const MOBILE_PWA_MANIFEST_JSON: &str = r##"{
  "name": "Codex Native Remote",
  "short_name": "Codex Remote",
  "start_url": "/",
  "display": "standalone",
  "background_color": "#0d1117",
  "theme_color": "#0d1117"
}"##;

pub const MOBILE_PWA_HTML: &str = r##"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1,viewport-fit=cover"/>
<meta name="apple-mobile-web-app-capable" content="yes"/>
<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent"/>
<link rel="manifest" href="/manifest.json"/>
<title>Codex Native Remote</title>
<style>
:root {
  color-scheme: dark light;
  --bg: #0d1117; --card: #161b22; --border: #30363d;
  --fg: #e6edf3; --muted: #8b949e; --accent: #2f81f7;
  --green: #238636; --amber: #d29922; --red: #da3633;
}
@media (prefers-color-scheme: light) {
  :root {
    --bg: #f6f8fa; --card: #ffffff; --border: #d0d7de;
    --fg: #1f2328; --muted: #656d76; --accent: #0969da;
    --green: #1a7f37; --amber: #9a6700; --red: #cf222e;
  }
}
* { box-sizing: border-box; -webkit-tap-highlight-color: transparent; }
body {
  margin: 0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  background: var(--bg); color: var(--fg); display: flex; flex-direction: column;
  height: 100dvh; overflow: hidden;
}
header {
  padding: calc(env(safe-area-inset-top, 0px) + 10px) 14px 10px;
  background: var(--card); border-bottom: 1px solid var(--border);
  display: flex; align-items: center; justify-content: space-between; gap: 8px;
}
.host-title { font-size: 14px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.status-dot { width: 8px; height: 8px; border-radius: 50%; display: inline-block; margin-right: 6px; background: var(--muted); }
.status-dot.ok { background: #3fb950; }
.e2ee-tag {
  display: inline-block; margin-left: 6px; padding: 1px 6px; border-radius: 999px;
  font-size: 10px; font-weight: 700; background: rgba(35,134,54,.2); color: #3fb950; vertical-align: middle;
}
.tabs { display: flex; gap: 6px; padding: 8px 12px; overflow-x: auto; border-bottom: 1px solid var(--border); background: var(--card); flex-shrink: 0; }
.pill {
  padding: 5px 11px; border-radius: 999px; border: 1px solid var(--border);
  background: transparent; color: var(--fg); font-size: 12px; white-space: nowrap; cursor: pointer;
}
.pill.active { background: var(--accent); border-color: var(--accent); color: #fff; font-weight: 600; }
.pill.warn { border-color: var(--amber); color: var(--amber); }
.pill.rec { background: var(--red); border-color: var(--red); color: #fff; font-weight: 600; animation: pulse 1.2s infinite; }
@keyframes pulse { 0%, 100% { opacity: 1; } 50% { opacity: .62; } }
main { flex: 1; overflow-y: auto; padding: 12px; display: flex; flex-direction: column; gap: 10px; }
.card { background: var(--card); border: 1px solid var(--border); border-radius: 12px; padding: 12px; }
.approval-card { border-width: 1.5px; border-color: var(--amber); }
.badge { display: inline-block; padding: 2px 7px; border-radius: 6px; font-size: 11px; font-weight: 700; text-transform: uppercase; }
.risk-low { background: rgba(35,134,54,.18); color: #3fb950; }
.risk-medium { background: rgba(210,153,34,.2); color: #e3b341; }
.risk-high, .risk-critical { background: rgba(218,54,51,.22); color: #ff7b72; }
pre, .mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px;
  background: var(--bg); border: 1px solid var(--border); border-radius: 8px;
  padding: 8px; overflow-x: auto; margin: 8px 0; white-space: pre;
}
pre.wrap { white-space: pre-wrap; word-break: break-word; }
.msg-user { align-self: flex-end; max-width: 88%; background: var(--accent); color: #fff; border-radius: 14px 14px 4px 14px; padding: 9px 12px; font-size: 14px; white-space: pre-wrap; word-break: break-word; }
.msg-assistant { background: var(--card); border: 1px solid var(--border); border-radius: 12px; padding: 10px 12px; font-size: 14px; line-height: 1.5; white-space: pre-wrap; word-break: break-word; }
.msg-tool { font-size: 12px; color: var(--muted); border-left: 2px solid var(--border); padding-left: 8px; white-space: pre-wrap; word-break: break-word; }
.msg-img-grid { display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 6px; }
.msg-img-grid.only { margin-bottom: 0; }
.msg-thumb {
  width: 96px; height: 96px; object-fit: cover; border-radius: 8px;
  border: 1px solid rgba(255,255,255,.28); cursor: zoom-in; background: rgba(0,0,0,.18);
}
.tool-img-grid { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 6px; }
.tool-thumb {
  max-width: min(100%, 260px); max-height: 180px; object-fit: contain; border-radius: 8px;
  border: 1px solid var(--border); cursor: zoom-in; background: var(--card); display: block;
}
.att-chip {
  display: inline-block; font-size: 11px; padding: 2px 7px; border-radius: 999px;
  background: rgba(255,255,255,.18); margin-bottom: 4px;
}
.tool-att-chip {
  display: inline-block; font-size: 11px; padding: 2px 8px; border-radius: 999px;
  border: 1px solid var(--border); background: var(--card); color: var(--fg); margin-top: 5px;
}
.row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
button.btn {
  padding: 8px 13px; border-radius: 9px; border: 1px solid var(--border);
  background: var(--card); color: var(--fg); font-size: 13px; font-weight: 600; cursor: pointer;
}
button.primary { background: var(--accent); border-color: var(--accent); color: #fff; }
button.success { background: var(--green); border-color: var(--green); color: #fff; }
button.danger { background: var(--red); border-color: var(--red); color: #fff; }
footer {
  padding: 8px 12px calc(env(safe-area-inset-bottom, 0px) + 10px);
  background: var(--card); border-top: 1px solid var(--border); display: flex; flex-direction: column; gap: 6px;
}
textarea, input {
  width: 100%; border-radius: 10px; border: 1px solid var(--border);
  background: var(--bg); color: var(--fg); padding: 9px 11px; font-size: 14px; resize: none;
}
.img-strip {
  display: flex; gap: 8px; overflow-x: auto; padding: 4px 2px; align-items: center;
}
.stage-item {
  position: relative; width: 60px; height: 60px; flex-shrink: 0;
  border-radius: 9px; overflow: hidden; border: 1px solid var(--border); background: var(--bg);
}
.stage-item img { width: 100%; height: 100%; object-fit: cover; display: block; }
.stage-dim {
  position: absolute; left: 0; right: 0; bottom: 0; font-size: 9px; text-align: center;
  background: rgba(0,0,0,.62); color: #fff; padding: 1px 2px;
}
.stage-rm {
  position: absolute; top: 2px; right: 2px; width: 18px; height: 18px; border-radius: 50%;
  border: none; background: rgba(0,0,0,.72); color: #fff; font-size: 11px; line-height: 18px;
  padding: 0; cursor: pointer; text-align: center;
}
.toast-line { font-size: 12px; color: var(--accent); min-height: 16px; }
.toast-line.err { color: var(--red); }
.modal-backdrop {
  position: fixed; inset: 0; background: rgba(0,0,0,.86); z-index: 50;
  display: flex; align-items: center; justify-content: center; padding: 16px;
}
.modal-backdrop img { max-width: 96vw; max-height: 88dvh; border-radius: 10px; object-fit: contain; }
.diff-add { color: #3fb950; }
.diff-del { color: #ff7b72; }
#pair-screen { max-width: 400px; margin: 40px auto; width: 92%; }
.hidden { display: none !important; }
</style>
</head>
<body>
<div id="pair-screen" class="card hidden">
  <h3 style="margin:0 0 6px;">配对 Codex Native 宿主 <span id="pair-e2ee-badge" class="e2ee-tag hidden">🔒 E2EE</span></h3>
  <p id="pair-desc" style="margin:0 0 12px;font-size:13px;color:var(--muted);">扫描桌面「设置 → 远程连接」二维码，或输入 6 位一次性配对码建立一对一设备令牌。</p>
  <div style="display:flex;flex-direction:column;gap:8px;">
    <input id="pair-code" placeholder="6 位配对码 / Pairing Code" autocomplete="one-time-code"/>
    <input id="pair-name" placeholder="设备名称 (例如 iPhone)" value=""/>
    <button class="btn primary" onclick="submitPair()">验证并配对 / Pair Device</button>
    <div id="pair-err" style="color:var(--red);font-size:12px;"></div>
  </div>
</div>

<div id="img-modal" class="modal-backdrop hidden" onclick="closePreviewModal()">
  <img id="img-modal-pic" src="" alt="preview"/>
</div>

<div id="app-shell" class="hidden" style="display:flex;flex-direction:column;height:100dvh;">
  <header>
    <div class="host-title"><span id="ws-dot" class="status-dot"></span><span id="host-lbl">Codex Host</span><span id="hdr-e2ee-badge" class="e2ee-tag hidden">🔒 E2EE</span></div>
    <div class="row">
      <button class="pill" id="view-toggle-btn" onclick="toggleDiffView()">Diff</button>
      <button class="pill" id="new-thread-btn" onclick="startNewThread()">+ 新建</button>
    </div>
  </header>
  <div id="thread-tabs" class="tabs"></div>
  <main id="main-pane"></main>
  <footer>
    <div class="row" style="justify-content:space-between;">
      <select id="model-sel" onchange="changeModel(this.value)" style="background:var(--bg);color:var(--fg);border:1px solid var(--border);border-radius:7px;padding:4px 8px;font-size:12px;max-width:56%;"></select>
      <span id="run-badge" style="font-size:12px;color:var(--muted);">Idle</span>
    </div>
    <div class="row" style="gap:6px;">
      <input id="cam-in" class="hidden" type="file" accept="image/*" capture="environment" onchange="handleImageFiles(this.files);this.value='';"/>
      <input id="img-in" class="hidden" type="file" accept="image/*" multiple onchange="handleImageFiles(this.files);this.value='';"/>
      <input id="voice-file-in" class="hidden" type="file" accept="audio/*" capture onchange="handleVoiceFile(this.files);this.value='';"/>
      <button class="pill" type="button" onclick="document.getElementById('cam-in').click()">📷 拍照</button>
      <button class="pill" type="button" onclick="document.getElementById('img-in').click()">🖼 相册</button>
      <button id="voice-btn" class="pill" type="button" onclick="toggleVoiceInput()">🎤 语音</button>
      <button id="whisper-btn" class="pill hidden" type="button" onclick="triggerHostWhisperCapture()">🎙 离线转写</button>
      <span id="img-count-lbl" class="hidden" style="font-size:11px;color:var(--muted);margin-left:auto;"></span>
    </div>
    <div id="composer-toast" class="toast-line hidden"></div>
    <div id="img-strip" class="img-strip hidden"></div>
    <div class="row" style="flex-wrap:nowrap;">
      <textarea id="prompt-in" rows="2" placeholder="输入指令、粘贴/拍摄截图，或点击语音输入..."></textarea>
      <div style="display:flex;flex-direction:column;gap:5px;">
        <button id="send-btn" class="btn primary" onclick="sendPromptOrSteer()">发送</button>
        <button id="stop-btn" class="btn danger hidden" onclick="stopActive()">停止</button>
      </div>
    </div>
  </footer>
</div>

<script>
const TOKEN_KEY = "cnx_remote_device_token";
const RELAY_ROOM_KEY = "cnx_relay_room";
const RELAY_E2EE_KEY = "cnx_relay_e2ee_key";
const MAX_IMAGES = 6;
const MAX_IMAGE_EDGE = 1280;
let token = localStorage.getItem(TOKEN_KEY) || "";
let relayRoom = localStorage.getItem(RELAY_ROOM_KEY) || "";
let relayKeyB64 = localStorage.getItem(RELAY_E2EE_KEY) || "";
let relayCryptoKey = null;
let relayWsPromise = null;
let relayRpcSeq = 1;
const relayPendingRpcs = new Map();
let relayReconnectSuspended = false;

let ws = null;
let state = null;
let lastAckSeq = 0;
let clientCmdSeq = 1;

function nextClientCmdId() {
  return "mcmd_" + Date.now().toString(36) + "_" + (clientCmdSeq++);
}

function applyIncomingSnapshotEnvelope(msg) {
  if (!msg) return false;
  if (Array.isArray(msg.replayed_events)) {
    for (let i = 0; i < msg.replayed_events.length; i++) {
      applyIncomingSnapshotEnvelope(msg.replayed_events[i]);
    }
  }
  const hasSeq = typeof msg.seq === "number" && msg.seq > 0;
  if (hasSeq) {
    if (msg.seq <= lastAckSeq && msg.type === "snapshot") {
      return false;
    }
    if (msg.seq > lastAckSeq) {
      lastAckSeq = msg.seq;
    }
  }
  if (msg.snapshot) {
    state = msg.snapshot;
    return true;
  }
  return false;
}
let selectedSessionId = null;
let isNewThreadDraft = false;
let pendingNewThreadPrevIds = null;
let showDiff = false;
let wrapDiff = true;
let pendingImages = [];
let speechRec = null;
let speechActive = false;
let speechBaseText = "";
let mediaRec = null;
let mediaStream = null;
let mediaChunks = [];
let mediaActive = false;
let toastTimer = null;

function isRelayMode() {
  return !!(relayRoom && relayKeyB64);
}

function updateE2eeBadges() {
  const on = isRelayMode();
  document.getElementById("pair-e2ee-badge").classList.toggle("hidden", !on);
  document.getElementById("hdr-e2ee-badge").classList.toggle("hidden", !on);
  if (on) {
    document.getElementById("pair-desc").textContent =
      "端到端加密盲中继通道 (" + relayRoom + ")：主密钥仅存于本机浏览器，云中继无法解密任何代码、图片或语音。";
  }
}

function parseHashFragment(rawHash) {
  const clean = String(rawHash || "").replace(/^#/, "");
  const out = {};
  if (!clean) return out;
  for (const part of clean.split("&")) {
    if (!part) continue;
    const eq = part.indexOf("=");
    if (eq < 0) {
      out[decodeURIComponent(part)] = "";
    } else {
      out[decodeURIComponent(part.slice(0, eq))] = decodeURIComponent(part.slice(eq + 1));
    }
  }
  return out;
}

function base64UrlToBytes(b64url) {
  const padLen = (4 - (b64url.length % 4)) % 4;
  const std = (b64url + "=".repeat(padLen)).replace(/-/g, "+").replace(/_/g, "/");
  const bin = atob(std);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

async function ensureRelayCryptoKey() {
  if (relayCryptoKey) return relayCryptoKey;
  if (!window.crypto || !window.crypto.subtle) {
    throw new Error("当前浏览器环境未启用 WebCrypto (需使用 HTTPS 或 localhost 访问云中继)");
  }
  const raw = base64UrlToBytes(relayKeyB64);
  if (raw.byteLength !== 32) {
    throw new Error("E2EE 主密钥长度无效 (需为 256-bit)");
  }
  relayCryptoKey = await window.crypto.subtle.importKey(
    "raw",
    raw,
    { name: "AES-GCM" },
    false,
    ["encrypt", "decrypt"]
  );
  return relayCryptoKey;
}

async function encryptRelayFrame(obj) {
  const key = await ensureRelayCryptoKey();
  const iv = new Uint8Array(12);
  window.crypto.getRandomValues(iv);
  const pt = new TextEncoder().encode(JSON.stringify(obj));
  const ctBuf = await window.crypto.subtle.encrypt(
    { name: "AES-GCM", iv, tagLength: 128 },
    key,
    pt
  );
  const ct = new Uint8Array(ctBuf);
  const frame = new Uint8Array(12 + ct.byteLength);
  frame.set(iv, 0);
  frame.set(ct, 12);
  return frame.buffer;
}

async function decryptRelayFrame(arrayBuf) {
  const key = await ensureRelayCryptoKey();
  const bytes = new Uint8Array(arrayBuf);
  if (bytes.byteLength < 28) {
    throw new Error("E2EE 密文帧过短");
  }
  const iv = bytes.subarray(0, 12);
  const ct = bytes.subarray(12);
  const ptBuf = await window.crypto.subtle.decrypt(
    { name: "AES-GCM", iv, tagLength: 128 },
    key,
    ct
  );
  return JSON.parse(new TextDecoder().decode(ptBuf));
}

function rejectAllPendingRelayRpcs(reason) {
  for (const [, entry] of relayPendingRpcs.entries()) {
    clearTimeout(entry.timer);
    entry.reject(new Error(reason));
  }
  relayPendingRpcs.clear();
}

function defaultDeviceName() {
  const ua = navigator.userAgent || "";
  if (/iPhone/i.test(ua)) return "iPhone";
  if (/iPad/i.test(ua)) return "iPad";
  if (/Android/i.test(ua)) return "Android";
  if (/Macintosh/i.test(ua)) return "Mac Browser";
  return "Mobile Browser";
}

function showToast(msg, isErr, stickyMs) {
  const el = document.getElementById("composer-toast");
  if (toastTimer) { clearTimeout(toastTimer); toastTimer = null; }
  if (!msg) {
    el.textContent = "";
    el.classList.add("hidden");
    el.classList.remove("err");
    return;
  }
  el.textContent = msg;
  el.classList.toggle("err", !!isErr);
  el.classList.remove("hidden");
  const ms = stickyMs || 3800;
  if (ms > 0) {
    toastTimer = setTimeout(() => {
      el.classList.add("hidden");
    }, ms);
  }
}

async function init() {
  document.getElementById("pair-name").value = defaultDeviceName();
  const promptEl = document.getElementById("prompt-in");
  promptEl.addEventListener("paste", onComposerPaste);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible" && token) {
      if (isRelayMode()) {
        connectRelayWs(true).catch(() => {});
      } else {
        if (!ws || ws.readyState !== WebSocket.OPEN) connectDirectWs();
        else fetchSnapshot();
      }
    }
  });
  window.addEventListener("online", () => {
    if (!token) return;
    if (isRelayMode()) connectRelayWs(true).catch(() => {});
    else connectDirectWs();
  });

  const hashParams = parseHashFragment(location.hash || "");
  if (hashParams.mode === "direct") {
    localStorage.removeItem(RELAY_ROOM_KEY);
    localStorage.removeItem(RELAY_E2EE_KEY);
    relayRoom = "";
    relayKeyB64 = "";
    relayCryptoKey = null;
  }
  if (hashParams.room && hashParams.k) {
    if (relayRoom !== hashParams.room || relayKeyB64 !== hashParams.k) {
      relayCryptoKey = null;
    }
    relayRoom = hashParams.room;
    relayKeyB64 = hashParams.k;
    localStorage.setItem(RELAY_ROOM_KEY, relayRoom);
    localStorage.setItem(RELAY_E2EE_KEY, relayKeyB64);
  }
  if (location.hash) {
    history.replaceState(null, "", location.pathname + location.search);
  }
  updateE2eeBadges();

  if (hashParams.pair) {
    document.getElementById("pair-code").value = hashParams.pair;
    await submitPair();
    return;
  }
  if (!token) {
    showPairScreen("");
    return;
  }
  if (isRelayMode()) {
    try {
      await connectRelayWs(true);
    } catch (e) {
      showPairScreen("云中继连接失败: " + e.message);
    }
    return;
  }
  connectDirectWs();
  await fetchSnapshot();
}

function showPairScreen(err) {
  document.getElementById("app-shell").classList.add("hidden");
  document.getElementById("pair-screen").classList.remove("hidden");
  document.getElementById("pair-err").textContent = err || "";
}

async function connectRelayWs(authenticateAfterOpen) {
  if (ws && ws.readyState === WebSocket.OPEN) {
    if (authenticateAfterOpen && token) {
      await authenticateRelaySession();
    }
    return ws;
  }
  if (relayWsPromise) return relayWsPromise;

  await ensureRelayCryptoKey();
  relayReconnectSuspended = false;

  relayWsPromise = new Promise((resolve, reject) => {
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    const sock = new WebSocket(
      proto + "//" + location.host + "/v1/client?room=" + encodeURIComponent(relayRoom)
    );
    sock.binaryType = "arraybuffer";
    let settled = false;

    sock.onopen = async () => {
      ws = sock;
      relayWsPromise = null;
      settled = true;
      document.getElementById("ws-dot").classList.add("ok");
      if (authenticateAfterOpen && token) {
        try {
          await authenticateRelaySession();
        } catch (err) {
          reject(err);
          return;
        }
      }
      resolve(sock);
    };

    sock.onmessage = async (ev) => {
      if (!(ev.data instanceof ArrayBuffer)) return;
      let msg;
      try {
        msg = await decryptRelayFrame(ev.data);
      } catch (_) {
        showToast("E2EE 解密失败：桌面端可能已轮换主密钥，请重新扫描桌面二维码", true, 6000);
        return;
      }
      if (msg && msg.type === "rpc_res" && msg.req_id != null) {
        const pending = relayPendingRpcs.get(String(msg.req_id));
        if (pending) {
          clearTimeout(pending.timer);
          relayPendingRpcs.delete(String(msg.req_id));
          pending.resolve(msg);
        }
        return;
      }
      if (msg && msg.type === "snapshot" && msg.snapshot) {
        if (applyIncomingSnapshotEnvelope(msg)) {
          document.getElementById("pair-screen").classList.add("hidden");
          document.getElementById("app-shell").classList.remove("hidden");
          render();
        }
      } else if (msg && msg.type === "revoked") {
        localStorage.removeItem(TOKEN_KEY);
        token = "";
        showPairScreen("该设备访问权限已被宿主吊销");
      }
    };

    sock.onerror = () => {
      if (!settled) {
        relayWsPromise = null;
        settled = true;
        reject(new Error("无法建立中继 WebSocket 连接"));
      }
    };

    sock.onclose = (ev) => {
      document.getElementById("ws-dot").classList.remove("ok");
      if (ws === sock) ws = null;
      relayWsPromise = null;
      if (ev.code === 4001) {
        relayReconnectSuspended = true;
        const msg = "该设备访问权限已被吊销 (4001)";
        rejectAllPendingRelayRpcs(msg);
        localStorage.removeItem(TOKEN_KEY);
        token = "";
        showPairScreen(msg);
        return;
      }
      if (ev.code === 4002) {
        relayReconnectSuspended = true;
        const msg = "Pro 云中继流量耗尽或单帧超限 (4002)，请在桌面端升级/续费套餐";
        rejectAllPendingRelayRpcs(msg);
        if (!state) showPairScreen(msg);
        else showToast(msg, true, 8000);
        return;
      }
      if (ev.code === 4003) {
        relayReconnectSuspended = true;
        const msg = "Pro 云中继订阅已到期 (4003)，请在桌面端续费激活码";
        rejectAllPendingRelayRpcs(msg);
        if (!state) showPairScreen(msg);
        else showToast(msg, true, 8000);
        return;
      }
      rejectAllPendingRelayRpcs("中继连接已断开 (" + ev.code + ")");
      if (!settled) {
        settled = true;
        reject(new Error("中继连接关闭 (" + ev.code + ")"));
      }
      if (!relayReconnectSuspended && token && isRelayMode()) {
        setTimeout(() => {
          if (!relayReconnectSuspended && token && isRelayMode()) {
            connectRelayWs(true).catch(() => {});
          }
        }, 2600);
      }
    };
  });

  return relayWsPromise;
}

async function sendRelayRpc(op, payload, timeoutMs) {
  const sock = await connectRelayWs(false);
  const reqId = String(relayRpcSeq++);
  const frameBuf = await encryptRelayFrame(Object.assign({ req_id: reqId, op }, payload || {}));
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      relayPendingRpcs.delete(reqId);
      reject(new Error("宿主未响应 (请确认桌面端已在线并开启 Pro 云中继)"));
    }, timeoutMs || 25000);
    relayPendingRpcs.set(reqId, { resolve, reject, timer });
    try {
      sock.send(frameBuf);
    } catch (err) {
      clearTimeout(timer);
      relayPendingRpcs.delete(reqId);
      reject(err);
    }
  });
}

async function authenticateRelaySession() {
  const authPayload = lastAckSeq > 0 ? { token, last_ack_seq: lastAckSeq } : { token };
  const res = await sendRelayRpc("auth", authPayload, 15000);
  if (!res.ok) {
    if (res.status === 401) {
      localStorage.removeItem(TOKEN_KEY);
      token = "";
      showPairScreen(res.error || "设备凭证无效或已吊销，请重新扫码配对");
      return false;
    }
    throw new Error(res.error || "认证失败");
  }
  if (applyIncomingSnapshotEnvelope(res) || res.snapshot) {
    if (res.snapshot && !state) state = res.snapshot;
    document.getElementById("pair-screen").classList.add("hidden");
    document.getElementById("app-shell").classList.remove("hidden");
    render();
  }
  return true;
}

async function submitPair() {
  const code = document.getElementById("pair-code").value.trim();
  const name = document.getElementById("pair-name").value.trim() || defaultDeviceName();
  if (!code) return;

  if (isRelayMode()) {
    try {
      const res = await sendRelayRpc("pair", { code, device_name: name }, 20000);
      if (!res.ok || !res.token) {
        showPairScreen(res.error || "配对码无效或已过期");
        return;
      }
      token = res.token;
      localStorage.setItem(TOKEN_KEY, token);
      lastAckSeq = 0;
      applyIncomingSnapshotEnvelope(res);
      document.getElementById("pair-screen").classList.add("hidden");
      document.getElementById("app-shell").classList.remove("hidden");
      render();
    } catch (e) {
      showPairScreen("E2EE 云中继配对失败: " + e.message);
    }
    return;
  }

  try {
    const r = await fetch("/api/pair", {
      method: "POST",
      headers: {"Content-Type": "application/json"},
      body: JSON.stringify({ code, device_name: name })
    });
    const data = await r.json();
    if (!r.ok || !data.token) {
      showPairScreen(data.error || "配对码无效或已过期");
      return;
    }
    token = data.token;
    localStorage.setItem(TOKEN_KEY, token);
    document.getElementById("pair-screen").classList.add("hidden");
    document.getElementById("app-shell").classList.remove("hidden");
    connectDirectWs();
    await fetchSnapshot();
  } catch (e) {
    showPairScreen("网络请求失败: " + e.message);
  }
}

async function apiPost(cmd) {
  if (cmd && typeof cmd === "object" && !cmd.client_cmd_id) {
    cmd = Object.assign({ client_cmd_id: nextClientCmdId() }, cmd);
  }
  if (isRelayMode()) {
    try {
      let res;
      try {
        res = await sendRelayRpc("command", { token, command: cmd, client_cmd_id: cmd.client_cmd_id }, 45000);
      } catch (_firstErr) {
        res = await sendRelayRpc("command", { token, command: cmd, client_cmd_id: cmd.client_cmd_id }, 45000);
      }
      if (res.status === 401) {
        localStorage.removeItem(TOKEN_KEY);
        token = "";
        showPairScreen("设备授权已被宿主吊销，请重新配对");
        return false;
      }
      if (!res.ok) {
        showToast(res.error || "指令执行失败", true, 4500);
        return false;
      }
      return true;
    } catch (err) {
      showToast(err.message || "加密传输失败", true, 4500);
      return false;
    }
  }

  const payload = JSON.stringify(cmd);
  if (ws && ws.readyState === WebSocket.OPEN && payload.length <= 262144) {
    ws.send(payload);
    return true;
  }
  let r;
  try {
    r = await fetch("/api/command", {
      method: "POST",
      headers: { "Content-Type": "application/json", "Authorization": "Bearer " + token },
      body: payload
    });
  } catch (_netErr) {
    r = await fetch("/api/command", {
      method: "POST",
      headers: { "Content-Type": "application/json", "Authorization": "Bearer " + token },
      body: payload
    });
  }
  if (r.status === 401) {
    localStorage.removeItem(TOKEN_KEY); token = "";
    showPairScreen("设备授权已被宿主吊销，请重新配对");
    return false;
  }
  if (!r.ok) {
    let errText = "请求失败 (" + r.status + ")";
    try { const d = await r.json(); if (d && d.error) errText = d.error; } catch (_) {}
    showToast(errText, true, 4500);
    return false;
  }
  return true;
}

async function fetchSnapshot() {
  if (isRelayMode()) {
    try {
      await authenticateRelaySession();
    } catch (_) {}
    return;
  }
  try {
    const r = await fetch("/api/snapshot", { headers: { "Authorization": "Bearer " + token } });
    if (r.status === 401) {
      localStorage.removeItem(TOKEN_KEY); token = "";
      showPairScreen("设备凭证无效或已吊销，请重新扫码配对");
      return;
    }
    state = await r.json();
    document.getElementById("pair-screen").classList.add("hidden");
    document.getElementById("app-shell").classList.remove("hidden");
    render();
  } catch (_) {}
}

function connectDirectWs() {
  if (!token || isRelayMode()) return;
  if (ws) { try { ws.close(); } catch (_) {} }
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  const ackParam = lastAckSeq > 0 ? "&last_ack_seq=" + encodeURIComponent(String(lastAckSeq)) : "";
  ws = new WebSocket(proto + "//" + location.host + "/ws?token=" + encodeURIComponent(token) + ackParam);
  ws.onopen = () => document.getElementById("ws-dot").classList.add("ok");
  ws.onclose = (ev) => {
    document.getElementById("ws-dot").classList.remove("ok");
    if (ev.code === 4001) {
      localStorage.removeItem(TOKEN_KEY); token = "";
      showPairScreen("该设备访问权限已被吊销");
      return;
    }
    setTimeout(() => { if (token && !isRelayMode()) connectDirectWs(); }, 2500);
  };
  ws.onmessage = (ev) => {
    try {
      const msg = JSON.parse(ev.data);
      if (msg.type === "snapshot" && msg.snapshot) {
        if (applyIncomingSnapshotEnvelope(msg)) {
          document.getElementById("pair-screen").classList.add("hidden");
          document.getElementById("app-shell").classList.remove("hidden");
          render();
        }
      }
    } catch (_) {}
  };
}

function activeThread() {
  if (isNewThreadDraft) return null;
  if (!state || !state.threads || !state.threads.length) return null;
  if (!selectedSessionId) selectedSessionId = state.active_session_id || state.threads[0].id;
  return state.threads.find(t => t.id === selectedSessionId) || state.threads[0];
}

function toggleDiffView() {
  showDiff = !showDiff;
  document.getElementById("view-toggle-btn").classList.toggle("active", showDiff);
  if (showDiff) apiPost({ action: "request_diff", session_id: selectedSessionId });
  render();
}

function startNewThread() {
  isNewThreadDraft = true;
  pendingNewThreadPrevIds = null;
  selectedSessionId = null;
  showDiff = false;
  document.getElementById("view-toggle-btn").classList.remove("active");
  render();
  document.getElementById("prompt-in").focus();
  showToast("已切换至新对话草稿，可拍照、传图或语音输入后发送", false, 3000);
}

// ── Multimodal Image Compression & Staging ──────────────────────────────────

function onComposerPaste(ev) {
  const items = (ev.clipboardData && ev.clipboardData.items) || [];
  const files = [];
  for (let i = 0; i < items.length; i++) {
    if (items[i].type && items[i].type.indexOf("image/") === 0) {
      const f = items[i].getAsFile();
      if (f) files.push(f);
    }
  }
  if (files.length) {
    ev.preventDefault();
    handleImageFiles(files);
  }
}

function readFileAsDataUrl(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ""));
    reader.onerror = () => reject(new Error("读取文件失败"));
    reader.readAsDataURL(file);
  });
}

function compressImageFile(file) {
  return new Promise(async (resolve, reject) => {
    try {
      const srcUrl = await readFileAsDataUrl(file);
      const img = new Image();
      img.onload = () => {
        let w = img.naturalWidth || img.width || 1;
        let h = img.naturalHeight || img.height || 1;
        const longest = Math.max(w, h);
        if (longest > MAX_IMAGE_EDGE) {
          const scale = MAX_IMAGE_EDGE / longest;
          w = Math.max(1, Math.round(w * scale));
          h = Math.max(1, Math.round(h * scale));
        }
        const canvas = document.createElement("canvas");
        canvas.width = w;
        canvas.height = h;
        const ctx = canvas.getContext("2d");
        ctx.drawImage(img, 0, 0, w, h);
        const keepPng = file.type === "image/png" && file.size <= 1800000;
        const outMime = keepPng ? "image/png" : "image/jpeg";
        const dataUrl = keepPng ? canvas.toDataURL("image/png") : canvas.toDataURL("image/jpeg", 0.84);
        const commaIdx = dataUrl.indexOf(",");
        const b64 = commaIdx >= 0 ? dataUrl.slice(commaIdx + 1) : dataUrl;
        resolve({
          mime_type: outMime,
          data_base64: b64,
          preview_url: dataUrl,
          width: w,
          height: h
        });
      };
      img.onerror = () => reject(new Error("不支持的图片格式 (请使用 JPEG/PNG/WebP)"));
      img.src = srcUrl;
    } catch (err) {
      reject(err);
    }
  });
}

async function handleImageFiles(fileList) {
  if (!fileList || !fileList.length) return;
  const remain = MAX_IMAGES - pendingImages.length;
  if (remain <= 0) {
    showToast("单次最多附带 " + MAX_IMAGES + " 张图片", true, 3500);
    return;
  }
  const picked = Array.from(fileList).slice(0, remain);
  showToast("正在压缩处理 " + picked.length + " 张图片...", false, -1);
  let added = 0;
  for (const f of picked) {
    try {
      const att = await compressImageFile(f);
      pendingImages.push(att);
      added++;
    } catch (err) {
      showToast(err.message || "图片处理失败", true, 4000);
    }
  }
  renderImageStrip();
  if (added > 0) {
    showToast("已添加 " + added + " 张图片 (" + pendingImages.length + "/" + MAX_IMAGES + ")", false, 2600);
  }
}

function removeStagedImage(idx) {
  pendingImages.splice(idx, 1);
  renderImageStrip();
}

function renderImageStrip() {
  const strip = document.getElementById("img-strip");
  const countLbl = document.getElementById("img-count-lbl");
  if (!pendingImages.length) {
    strip.innerHTML = "";
    strip.classList.add("hidden");
    countLbl.textContent = "";
    countLbl.classList.add("hidden");
    return;
  }
  countLbl.textContent = "已选 " + pendingImages.length + "/" + MAX_IMAGES + " 张";
  countLbl.classList.remove("hidden");
  strip.classList.remove("hidden");
  strip.innerHTML = pendingImages.map((img, i) =>
    `<div class="stage-item">
      <img src="${img.preview_url}" onclick="openPreviewModal('${i}', true)" alt="att"/>
      <span class="stage-dim">${img.width}×${img.height}</span>
      <button class="stage-rm" type="button" onclick="removeStagedImage(${i})">✕</button>
    </div>`
  ).join("");
}

function openPreviewModal(srcOrIdx, isStaged) {
  const src = isStaged ? (pendingImages[Number(srcOrIdx)] || {}).preview_url : srcOrIdx;
  if (!src) return;
  document.getElementById("img-modal-pic").src = src;
  document.getElementById("img-modal").classList.remove("hidden");
}

function closePreviewModal() {
  document.getElementById("img-modal").classList.add("hidden");
  document.getElementById("img-modal-pic").src = "";
}

// ── 3-Tier Progressive Mobile Voice Input ───────────────────────────────────

function appendTranscriptToComposer(text) {
  const clean = String(text || "").trim();
  if (!clean) return;
  const box = document.getElementById("prompt-in");
  const cur = box.value.trimEnd();
  box.value = cur ? (cur + (cur.endsWith("\n") ? "" : " ") + clean) : clean;
  box.focus();
}

function updateVoiceButtons() {
  const vBtn = document.getElementById("voice-btn");
  const wBtn = document.getElementById("whisper-btn");
  const hostWhisper = !!(state && state.voice_transcribe_available);
  wBtn.classList.toggle("hidden", !hostWhisper);
  if (speechActive) {
    vBtn.textContent = "⏹ 停止听写";
    vBtn.classList.add("rec");
  } else {
    vBtn.textContent = "🎤 语音";
    vBtn.classList.remove("rec");
  }
  if (mediaActive) {
    wBtn.textContent = "⏹ 完成转写";
    wBtn.classList.add("rec");
  } else {
    wBtn.textContent = "🎙 离线转写";
    wBtn.classList.remove("rec");
  }
}

function toggleVoiceInput() {
  if (speechActive && speechRec) {
    try { speechRec.stop(); } catch (_) {}
    return;
  }
  if (mediaActive) {
    stopMediaRecorderAndTranscribe();
    return;
  }
  const SR = window.SpeechRecognition || window.webkitSpeechRecognition;
  if (SR) {
    startWebSpeechDictation(SR);
    return;
  }
  const hostWhisper = !!(state && state.voice_transcribe_available);
  if (hostWhisper) {
    triggerHostWhisperCapture();
    return;
  }
  showToast("当前浏览器未开放 Web Speech 语音识别，请在宿主开启离线 Whisper 模型或使用输入法麦克风", true, 5000);
}

function startWebSpeechDictation(SR) {
  try {
    const box = document.getElementById("prompt-in");
    speechBaseText = box.value.trimEnd();
    speechRec = new SR();
    speechRec.lang = navigator.language || "zh-CN";
    speechRec.continuous = false;
    speechRec.interimResults = true;
    speechActive = true;
    updateVoiceButtons();
    showToast("正在聆听语音...", false, -1);

    speechRec.onresult = (ev) => {
      let finalChunk = "";
      let interimChunk = "";
      for (let i = 0; i < ev.results.length; i++) {
        const t = ev.results[i][0].transcript || "";
        if (ev.results[i].isFinal) finalChunk += t;
        else interimChunk += t;
      }
      const combined = (finalChunk + interimChunk).trim();
      if (combined) {
        box.value = speechBaseText ? (speechBaseText + " " + combined) : combined;
      }
    };
    speechRec.onerror = (ev) => {
      speechActive = false;
      updateVoiceButtons();
      const code = (ev && ev.error) || "unknown";
      if ((code === "not-allowed" || code === "service-not-allowed") && state && state.voice_transcribe_available) {
        showToast("非 HTTPS 局域网限制浏览器直接听写，请点「🎙 离线转写」调用原生录音转写", true, 5200);
      } else if (code !== "aborted" && code !== "no-speech") {
        showToast("语音识别中断: " + code, true, 4000);
      } else {
        showToast("", false, 1);
      }
    };
    speechRec.onend = () => {
      speechActive = false;
      updateVoiceButtons();
      if (!document.getElementById("composer-toast").classList.contains("err")) {
        showToast("语音听写已完成", false, 2000);
      }
    };
    speechRec.start();
  } catch (err) {
    speechActive = false;
    updateVoiceButtons();
    if (state && state.voice_transcribe_available) {
      triggerHostWhisperCapture();
    } else {
      showToast("启动语音输入失败: " + err.message, true, 4000);
    }
  }
}

async function triggerHostWhisperCapture() {
  if (mediaActive) {
    stopMediaRecorderAndTranscribe();
    return;
  }
  const canLiveMic = !!(window.isSecureContext && navigator.mediaDevices && navigator.mediaDevices.getUserMedia && window.MediaRecorder);
  if (!canLiveMic) {
    document.getElementById("voice-file-in").click();
    return;
  }
  try {
    mediaStream = await navigator.mediaDevices.getUserMedia({ audio: true });
    mediaChunks = [];
    const candidates = ["audio/webm;codecs=opus", "audio/webm", "audio/mp4", "audio/ogg"];
    let chosenMime = "";
    for (const c of candidates) {
      if (MediaRecorder.isTypeSupported && MediaRecorder.isTypeSupported(c)) {
        chosenMime = c;
        break;
      }
    }
    mediaRec = chosenMime ? new MediaRecorder(mediaStream, { mimeType: chosenMime }) : new MediaRecorder(mediaStream);
    mediaRec.ondataavailable = (e) => { if (e.data && e.data.size > 0) mediaChunks.push(e.data); };
    mediaRec.onstop = async () => {
      const mime = (mediaRec && mediaRec.mimeType) || chosenMime || "audio/webm";
      if (mediaStream) {
        mediaStream.getTracks().forEach(t => t.stop());
        mediaStream = null;
      }
      const blob = new Blob(mediaChunks, { type: mime });
      mediaChunks = [];
      if (blob.size > 0) {
        await uploadAudioBlobForTranscribe(blob, "voice_recording");
      }
    };
    mediaRec.start();
    mediaActive = true;
    updateVoiceButtons();
    showToast("正在录音，说完后再次点击「⏹ 完成转写」...", false, -1);
  } catch (_) {
    mediaActive = false;
    updateVoiceButtons();
    document.getElementById("voice-file-in").click();
  }
}

function stopMediaRecorderAndTranscribe() {
  mediaActive = false;
  updateVoiceButtons();
  if (mediaRec && mediaRec.state !== "inactive") {
    try { mediaRec.stop(); } catch (_) {}
  }
}

async function handleVoiceFile(fileList) {
  if (!fileList || !fileList.length) return;
  const file = fileList[0];
  await uploadAudioBlobForTranscribe(file, file.name || "mobile_voice.m4a");
}

async function uploadAudioBlobForTranscribe(blob, fileName) {
  try {
    showToast("正在加密上传音频至宿主 Whisper 离线转写...", false, -1);
    const dataUrl = await readFileAsDataUrl(blob);
    const commaIdx = dataUrl.indexOf(",");
    const b64 = commaIdx >= 0 ? dataUrl.slice(commaIdx + 1) : dataUrl;

    if (isRelayMode()) {
      const data = await sendRelayRpc("transcribe", {
        token,
        mime_type: blob.type || "audio/mp4",
        file_name: fileName || "",
        data_base64: b64
      }, 125000);
      if (data.status === 401) {
        localStorage.removeItem(TOKEN_KEY);
        token = "";
        showPairScreen("设备凭证无效或已吊销");
        return;
      }
      if (!data.ok) {
        showToast(data.error || "语音转写失败", true, 5000);
        return;
      }
      if (data.text && data.text.trim()) {
        appendTranscriptToComposer(data.text);
        showToast("语音转写完成", false, 2200);
      } else {
        showToast("未检测到清晰语音内容", true, 3200);
      }
      return;
    }

    const r = await fetch("/api/transcribe", {
      method: "POST",
      headers: { "Content-Type": "application/json", "Authorization": "Bearer " + token },
      body: JSON.stringify({
        mime_type: blob.type || "audio/mp4",
        file_name: fileName || "",
        data_base64: b64
      })
    });
    const data = await r.json();
    if (r.status === 401) {
      localStorage.removeItem(TOKEN_KEY); token = "";
      showPairScreen("设备凭证无效或已吊销");
      return;
    }
    if (!r.ok) {
      showToast(data.error || "语音转写失败", true, 5000);
      return;
    }
    if (data.text && data.text.trim()) {
      appendTranscriptToComposer(data.text);
      showToast("语音转写完成", false, 2200);
    } else {
      showToast("未检测到清晰语音内容", true, 3200);
    }
  } catch (err) {
    showToast("语音转写请求失败: " + err.message, true, 4500);
  }
}

// ── Turn Submission & Controls ──────────────────────────────────────────────

async function sendPromptOrSteer() {
  const box = document.getElementById("prompt-in");
  const text = box.value.trim();
  if (!text && !pendingImages.length) return;
  const th = activeThread();

  if (th && th.running) {
    if (pendingImages.length > 0) {
      showToast("当前会话正在执行，请等待本轮结束或点击右上角「+ 新建」发送图片", true, 4500);
      return;
    }
    box.value = "";
    await apiPost({ action: "steer_turn", session_id: th.id, instruction: text });
    return;
  }

  const imgsPayload = pendingImages.map(img => ({
    mime_type: img.mime_type,
    data_base64: img.data_base64,
    width: img.width,
    height: img.height
  }));
  const targetSid = isNewThreadDraft ? null : (th ? th.id : null);
  if (isNewThreadDraft) {
    pendingNewThreadPrevIds = new Set(((state && state.threads) || []).map(t => t.id));
  }
  box.value = "";
  pendingImages = [];
  renderImageStrip();
  const ok = await apiPost({
    action: "start_turn",
    session_id: targetSid,
    prompt: text,
    images: imgsPayload
  });
  if (!ok && pendingNewThreadPrevIds) {
    pendingNewThreadPrevIds = null;
  }
  render();
}

function stopActive() {
  const th = activeThread();
  if (th) apiPost({ action: "stop_turn", session_id: th.id });
}

function resolveApproval(sid, decision) {
  apiPost({ action: "resolve_approval", session_id: sid, decision });
}

function answerQuestion(sid, opt) {
  apiPost({ action: "answer_question", session_id: sid, answers: [[opt]], cancelled: false });
}

function changeModel(m) {
  if (!m) return;
  const th = activeThread();
  apiPost({ action: "select_model", session_id: th ? th.id : null, model: m });
}

function esc(s) {
  return String(s || "").replace(/&/g,"&amp;").replace(/</g,"&lt;").replace(/>/g,"&gt;").replace(/"/g,"&quot;");
}

function escJsAttr(s) {
  return esc(String(s || "").replace(/\\/g, "\\\\").replace(/'/g, "\\'"));
}

function selectThread(sid) {
  isNewThreadDraft = false;
  pendingNewThreadPrevIds = null;
  selectedSessionId = sid;
  render();
}

function render() {
  if (!state) return;
  if (pendingNewThreadPrevIds && state.threads) {
    const created = state.threads.find(t => !pendingNewThreadPrevIds.has(t.id));
    if (created) {
      pendingNewThreadPrevIds = null;
      isNewThreadDraft = false;
      selectedSessionId = created.id;
    }
  }
  document.getElementById("host-lbl").textContent = (state.host_name || "Host") + " · " + (state.workspace_name || "");
  const sel = document.getElementById("model-sel");
  const models = state.available_models && state.available_models.length ? state.available_models : [state.active_model || "default"];
  if (sel.options.length !== models.length) {
    sel.innerHTML = models.map(m => `<option value="${esc(m)}">${esc(m)}</option>`).join("");
  }
  if (state.active_model) sel.value = state.active_model;
  updateVoiceButtons();
  updateE2eeBadges();

  const th = activeThread();
  if (th) selectedSessionId = th.id;

  document.getElementById("new-thread-btn").classList.toggle("active", isNewThreadDraft);
  const tabs = document.getElementById("thread-tabs");
  tabs.innerHTML = (state.threads || []).map(t => {
    const cls = ["pill"];
    if (!isNewThreadDraft && th && t.id === th.id) cls.push("active");
    else if (t.needs_approval || t.needs_question) cls.push("warn");
    const prefix = t.needs_approval ? "⚠ " : (t.running ? "● " : "");
    return `<button class="${cls.join(" ")}" onclick="selectThread('${escJsAttr(t.id)}')">${prefix}${esc(t.title || t.id)}</button>`;
  }).join("");

  const running = th ? th.running : false;
  document.getElementById("run-badge").textContent = isNewThreadDraft
    ? "新对话草稿"
    : (running ? "执行中 (可发送纠偏)" : "就绪");
  document.getElementById("send-btn").textContent = running ? "纠偏" : "发送";
  document.getElementById("stop-btn").classList.toggle("hidden", !running);

  const main = document.getElementById("main-pane");
  let html = "";

  for (const ap of (state.pending_approvals || [])) {
    const rCls = "risk-" + (ap.risk_level || "medium");
    const frameHtml = (ap.preview_image_data_url && String(ap.preview_image_data_url).startsWith("data:image/"))
      ? `<div style="margin:8px 0;"><img src="${esc(ap.preview_image_data_url)}" style="max-width:100%;max-height:220px;border-radius:8px;border:1px solid var(--border);display:block;" alt="approval-frame"/></div>`
      : "";
    html += `<div class="card approval-card">
      <div class="row" style="justify-content:space-between;margin-bottom:6px;">
        <strong>需要审批 · ${esc(ap.tool_name)}</strong>
        <span class="badge ${rCls}">${esc(ap.risk_label || ap.risk_level)}</span>
      </div>
      <div style="font-size:12px;color:var(--muted);">${esc(ap.thread_title)} · ${esc(ap.risk_summary || ap.reason)}</div>
      ${frameHtml}
      <pre class="wrap">${esc(ap.arguments_preview)}</pre>
      <div class="row">
        <button class="btn success" onclick="resolveApproval('${escJsAttr(ap.session_id)}','allow_once')">批准一次</button>
        <button class="btn primary" onclick="resolveApproval('${escJsAttr(ap.session_id)}','allow_for_session')">本会话放行</button>
        <button class="btn danger" onclick="resolveApproval('${escJsAttr(ap.session_id)}','deny')">拒绝</button>
      </div>
    </div>`;
  }

  for (const q of (state.pending_questions || [])) {
    const firstQ = (q.questions && q.questions[0]) || { question: "请选择", options: [] };
    const opts = (firstQ.options || []).map(o =>
      `<button class="btn" onclick="answerQuestion('${escJsAttr(q.session_id)}','${escJsAttr(o.label)}')">${esc(o.label)}</button>`
    ).join("");
    html += `<div class="card approval-card">
      <strong>等待确认问题</strong>
      <p style="font-size:13px;margin:6px 0;">${esc(firstQ.question)}</p>
      <div class="row">${opts}</div>
    </div>`;
  }

  if (showDiff) {
    const rawDiff = state.latest_diff || "(当前工作区无未提交 Git Diff)";
    const colored = rawDiff.split("\n").map(line => {
      if (line.startsWith("+") && !line.startsWith("+++")) return `<span class="diff-add">${esc(line)}</span>`;
      if (line.startsWith("-") && !line.startsWith("---")) return `<span class="diff-del">${esc(line)}</span>`;
      return esc(line);
    }).join("\n");
    html += `<div class="card">
      <div class="row" style="justify-content:space-between;">
        <strong>工作区变更 Diff</strong>
        <button class="pill" onclick="wrapDiff=!wrapDiff;render();">${wrapDiff ? "自动折行: 开" : "自动折行: 关"}</button>
      </div>
      <pre class="${wrapDiff ? "wrap" : ""}">${colored}</pre>
    </div>`;
  } else if (isNewThreadDraft) {
    html += `<div style="text-align:center;color:var(--muted);padding:36px 14px;font-size:13px;">正在创建新会话：可点击下方「📷 拍照 / 🖼 相册」附带多模态图片，或点击「🎤 语音」口述任务指令。</div>`;
  } else if (th) {
    const msgs = (state.transcripts && state.transcripts[th.id]) || [];
    if (!msgs.length) {
      html += `<div style="text-align:center;color:var(--muted);padding:32px 12px;font-size:13px;">当前会话暂无消息，可在下方直接派发图文或语音任务。</div>`;
    }
    for (const m of msgs) {
      if (m.role === "user") {
        const imgs = m.images || [];
        const imgCount = m.image_count || imgs.length;
        let mediaHtml = "";
        if (imgs.length) {
          const onlyCls = m.content ? "" : " only";
          mediaHtml += `<div class="msg-img-grid${onlyCls}">` + imgs.map(im =>
            `<img class="msg-thumb" src="${esc(im.data_url)}" onclick="openPreviewModal('${escJsAttr(im.data_url)}', false)" alt="photo"/>`
          ).join("") + `</div>`;
        }
        if (imgCount > imgs.length) {
          mediaHtml += `<div class="att-chip">📎 ${imgCount} 张图片附件</div>`;
          if (m.content) mediaHtml += `\n`;
        }
        html += `<div class="msg-user">${mediaHtml}${esc(m.content)}</div>`;
      } else if (m.role === "tool") {
        const tImgs = m.images || [];
        const tCount = m.image_count || tImgs.length;
        let tMedia = "";
        if (tImgs.length) {
          tMedia += `<div class="tool-img-grid">` + tImgs.map(im =>
            `<img class="tool-thumb" src="${esc(im.data_url)}" onclick="openPreviewModal('${escJsAttr(im.data_url)}', false)" alt="tool-capture"/>`
          ).join("") + `</div>`;
        }
        if (tCount > tImgs.length) {
          tMedia += `<div><span class="tool-att-chip">🖼 ${tCount} 张工具截图</span></div>`;
        }
        const summary = m.content ? ` ${esc(m.content)}` : "";
        html += `<div class="msg-tool">[${esc(m.tool_name || "tool")}]${summary}${tMedia}</div>`;
      } else {
        const aImgs = m.images || [];
        const aCount = m.image_count || aImgs.length;
        let aMedia = "";
        if (aImgs.length) {
          aMedia += `<div class="tool-img-grid" style="margin-bottom:6px;">` + aImgs.map(im =>
            `<img class="tool-thumb" src="${esc(im.data_url)}" onclick="openPreviewModal('${escJsAttr(im.data_url)}', false)" alt="output"/>`
          ).join("") + `</div>`;
        } else if (aCount > 0) {
          aMedia += `<div style="margin-bottom:6px;"><span class="tool-att-chip">🖼 ${aCount} 张图片</span></div>`;
        }
        const thought = m.reasoning ? `<div style="font-size:12px;color:var(--muted);margin-bottom:6px;">💭 ${esc(m.reasoning)}</div>` : "";
        html += `<div class="msg-assistant">${thought}${aMedia}${esc(m.content)}</div>`;
      }
    }
  }
  const nearBottom = main.scrollHeight - main.scrollTop - main.clientHeight < 90;
  main.innerHTML = html;
  if (nearBottom && !showDiff) main.scrollTop = main.scrollHeight;
}

init();
</script>
</body>
</html>
"##;
