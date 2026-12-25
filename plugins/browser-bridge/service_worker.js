// Codex Native Browser Bridge — minimal MV3 relay (chrome.debugger + chrome.tabs).
// Only one explicitly authorized tab receives CDP commands. Click the toolbar icon
// to toggle authorization ON/OFF; the badge shows ON only while a tab is shared.
// The local bearer token is sent only in the first WebSocket auth frame (never in the URL).
importScripts("bridge-config.js");

let cfg = Object.assign({ port: 9223, token: "" }, self.CODEX_BRIDGE_CONFIG || {});
const ALARM = "codex-bridge-reconnect";
let ws = null;
let connecting = false;

async function refreshConfig() {
  try {
    const resp = await fetch(chrome.runtime.getURL("bridge-config.json"), { cache: "no-store" });
    if (resp.ok) {
      const next = await resp.json();
      if (next && Number(next.port) > 0 && typeof next.token === "string" && next.token) {
        cfg = { port: Number(next.port), token: next.token };
      }
    }
  } catch (_) {}
}
let reconnectTimer = null;
let authTimer = null;
let authed = false;
let authorizedTabId = null;
let attachedTabId = null;

function send(msg) {
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify(msg));
    return true;
  }
  return false;
}

async function setBadge(on, text) {
  try {
    await chrome.action.setBadgeText({ text: on ? "ON" : (text || "") });
    await chrome.action.setBadgeBackgroundColor({ color: on ? "#22c55e" : "#ef4444" });
    await chrome.action.setTitle({
      title: on
        ? "Codex Native Browser Bridge: ON (click to stop sharing this tab)"
        : "Codex Native Browser Bridge: OFF (click to share current tab)",
    });
  } catch (_) {}
}

async function saveState() {
  try {
    await chrome.storage.session.set({ authorizedTabId, attachedTabId });
  } catch (_) {}
}

async function isTabAttached(tabId) {
  try {
    const targets = await chrome.debugger.getTargets();
    return targets.some((t) => t.tabId === tabId && t.attached);
  } catch (_) {
    return false;
  }
}

async function detachTab(tabId) {
  if (tabId == null) return;
  try {
    await chrome.debugger.detach({ tabId });
  } catch (_) {}
  if (attachedTabId === tabId) attachedTabId = null;
}

async function ensureAttached(tabId) {
  if (await isTabAttached(tabId)) {
    attachedTabId = tabId;
    return;
  }
  if (attachedTabId != null && attachedTabId !== tabId) await detachTab(attachedTabId);
  try {
    await chrome.debugger.attach({ tabId }, "1.3");
  } catch (err) {
    const msg = String((err && err.message) || err);
    if (msg.toLowerCase().includes("already attached")) {
      await detachTab(tabId);
      await chrome.debugger.attach({ tabId }, "1.3");
    } else {
      throw err;
    }
  }
  attachedTabId = tabId;
}

async function tabInfo(tabId) {
  try {
    const tab = await chrome.tabs.get(tabId);
    return { id: String(tab.id), title: tab.title || "", url: tab.url || "" };
  } catch (_) {
    return null;
  }
}

async function notifyAuth() {
  const tab = authorizedTabId != null ? await tabInfo(authorizedTabId) : null;
  const attached =
    authorizedTabId != null && tab != null && (await isTabAttached(authorizedTabId));
  send({
    type: "auth",
    authorizedTabId: authorizedTabId != null ? String(authorizedTabId) : null,
    tab,
    attached,
    version: chrome.runtime.getManifest().version,
  });
}

async function clearAuthorization() {
  const old = authorizedTabId;
  authorizedTabId = null;
  await detachTab(old != null ? old : attachedTabId);
  attachedTabId = null;
  await setBadge(false, "");
  await saveState();
  await notifyAuth();
}

async function toggleAuthorization() {
  const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  if (!tab || tab.id == null) throw new Error("No active tab found");
  if (authorizedTabId === tab.id) {
    await clearAuthorization();
    return;
  }
  const previous = authorizedTabId;
  authorizedTabId = tab.id;
  try {
    if (previous != null && previous !== tab.id) await detachTab(previous);
    await ensureAttached(tab.id);
  } catch (err) {
    authorizedTabId = previous;
    await setBadge(false, "ERR");
    await notifyAuth();
    throw err;
  }
  await setBadge(true);
  await saveState();
  await notifyAuth();
}

function mapTab(t) {
  return {
    id: String(t.id),
    title: t.title || "",
    url: t.url || "",
    active: !!t.active,
    authorized: t.id === authorizedTabId,
    windowId: t.windowId,
  };
}

async function handleCommand(msg) {
  const id = msg.id;
  const method = msg.method;
  const params = msg.params || {};
  try {
    let result = {};
    if (method === "bridge.ping") {
      result = { pong: true, version: chrome.runtime.getManifest().version };
    } else if (method === "bridge.status") {
      const tab = authorizedTabId != null ? await tabInfo(authorizedTabId) : null;
      result = {
        version: chrome.runtime.getManifest().version,
        authorizedTabId: authorizedTabId != null ? String(authorizedTabId) : null,
        tab,
        attached: authorizedTabId != null && (await isTabAttached(authorizedTabId)),
      };
    } else if (method === "tabs.list") {
      // Privacy boundary: only expose the single explicitly authorized tab.
      if (authorizedTabId == null) {
        result = { tabs: [] };
      } else {
        try {
          const tab = await chrome.tabs.get(authorizedTabId);
          result = { tabs: [mapTab(tab)] };
        } catch (_) {
          result = { tabs: [] };
        }
      }
    } else if (method === "tabs.new") {
      const url = typeof params.url === "string" && params.url ? params.url : "about:blank";
      if (url !== "about:blank" && !/^https?:\/\//i.test(url)) {
        throw new Error("tabs.new only supports about:blank and http/https URLs");
      }
      const tab = await chrome.tabs.create({ url, active: true });
      // Never auto-authorize an agent-created tab; the user must click the
      // toolbar icon (ON) on that tab before any CDP command can target it.
      result = { tab: Object.assign(mapTab(tab), { authorized: false, capability: "unauthorized" }) };
    } else if (method === "tabs.activate") {
      const tabId = Number(params.tabId);
      if (!Number.isFinite(tabId)) throw new Error("tabs.activate requires tabId");
      if (tabId !== authorizedTabId) {
        throw new Error(
          "Tab is not authorized. Click the Codex Native Browser Bridge icon on that tab to share it first.",
        );
      }
      const tab = await chrome.tabs.update(tabId, { active: true });
      if (tab && tab.windowId != null) {
        try { await chrome.windows.update(tab.windowId, { focused: true }); } catch (_) {}
      }
      await ensureAttached(tabId);
      result = { tab: mapTab(tab) };
    } else if (method === "tabs.close") {
      const tabId = Number(params.tabId);
      if (!Number.isFinite(tabId)) throw new Error("tabs.close requires tabId");
      if (tabId !== authorizedTabId) {
        throw new Error("Only the authorized tab can be closed by the agent.");
      }
      await chrome.tabs.remove(tabId);
      await clearAuthorization();
      result = { ok: true };
    } else if (method === "cdp") {
      const cdpMethod = String(params.method || "");
      if (!cdpMethod) throw new Error("cdp command requires method");
      if (authorizedTabId == null) {
        throw new Error(
          "No tab authorized. Click the Codex Native Browser Bridge toolbar icon on the tab you want the agent to use.",
        );
      }
      await ensureAttached(authorizedTabId);
      await saveState();
      const res = await chrome.debugger.sendCommand(
        { tabId: authorizedTabId },
        cdpMethod,
        params.params || {},
      );
      result = res === undefined ? {} : res;
    } else {
      throw new Error("Unknown bridge method: " + method);
    }
    send({ id, result });
  } catch (err) {
    send({ id, error: String((err && err.message) || err) });
  }
}

async function connect() {
  if (connecting || (ws && (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING))) return;
  connecting = true;
  try {
    await refreshConfig();
  } finally {
    connecting = false;
  }
  if (ws && (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING)) return;
  if (!cfg.token || !cfg.port) {
    scheduleReconnect();
    return;
  }
  const activeToken = cfg.token;
  const url = "ws://127.0.0.1:" + encodeURIComponent(cfg.port) + "/bridge";
  authed = false;
  try {
    ws = new WebSocket(url);
  } catch (_) {
    scheduleReconnect();
    return;
  }
  ws.onopen = async () => {
    if (reconnectTimer) { clearTimeout(reconnectTimer); reconnectTimer = null; }
    try { await chrome.alarms.clear(ALARM); } catch (_) {}
    if (authTimer) clearTimeout(authTimer);
    authTimer = setTimeout(() => {
      if (!authed) {
        try { ws && ws.close(); } catch (_) {}
      }
    }, 5000);
    const tab = authorizedTabId != null ? await tabInfo(authorizedTabId) : null;
    const attachedNow =
      authorizedTabId != null && tab != null && (await isTabAttached(authorizedTabId));
    attachedTabId = attachedNow ? authorizedTabId : null;
    send({
      type: "hello",
      token: activeToken,
      version: chrome.runtime.getManifest().version,
      authorizedTabId: authorizedTabId != null ? String(authorizedTabId) : null,
      tab,
      attached: attachedNow,
    });
  };
  ws.onmessage = (ev) => {
    try {
      const msg = JSON.parse(String(ev.data));
      if (msg && msg.type === "auth_ok") {
        authed = true;
        if (authTimer) { clearTimeout(authTimer); authTimer = null; }
        notifyAuth().catch(() => {});
        return;
      }
      if (!authed) {
        try { ws && ws.close(); } catch (_) {}
        return;
      }
      if (msg && msg.method) handleCommand(msg);
    } catch (_) {}
  };
  ws.onclose = () => {
    ws = null;
    authed = false;
    if (authTimer) { clearTimeout(authTimer); authTimer = null; }
    scheduleReconnect();
  };
  ws.onerror = () => {
    try { ws && ws.close(); } catch (_) {}
  };
}

function scheduleReconnect() {
  if (reconnectTimer) return;
  reconnectTimer = setTimeout(() => {
    reconnectTimer = null;
    connect();
  }, 1500);
  try {
    chrome.alarms.create(ALARM, { periodInMinutes: 0.5 });
  } catch (_) {}
}

chrome.action.onClicked.addListener(() => {
  toggleAuthorization().catch((err) => {
    console.warn("[Codex Bridge] authorize failed:", err);
    send({ type: "error", error: String((err && err.message) || err) });
  });
});

chrome.debugger.onDetach.addListener(async (source, reason) => {
  const tabId = source && source.tabId;
  if (tabId == null) return;
  if (tabId === attachedTabId) attachedTabId = null;
  if (tabId !== authorizedTabId) return;
  if (reason === "canceled_by_user") {
    await clearAuthorization();
    return;
  }
  const tab = await tabInfo(tabId);
  if (!tab) {
    await clearAuthorization();
    return;
  }
  // Transient detach (service-worker sleep, devtools conflict, browser restart):
  // keep the explicit authorization and try to reattach, instead of silently
  // discarding the user's ON consent.
  await saveState();
  await notifyAuth();
  setTimeout(async () => {
    if (authorizedTabId !== tabId) return;
    try {
      await ensureAttached(tabId);
      attachedTabId = tabId;
      await setBadge(true);
      await saveState();
      await notifyAuth();
    } catch (_) {}
  }, 600);
  console.warn("[Codex Bridge] debugger detached:", reason);
});

chrome.tabs.onRemoved.addListener(async (tabId) => {
  if (tabId === authorizedTabId) {
    authorizedTabId = null;
    attachedTabId = null;
    await setBadge(false, "");
    await saveState();
    await notifyAuth();
  }
});

chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === ALARM) connect();
});

async function init() {
  try {
    const stored = await chrome.storage.session.get(["authorizedTabId", "attachedTabId"]);
    authorizedTabId = stored.authorizedTabId != null ? stored.authorizedTabId : null;
    attachedTabId = stored.attachedTabId != null ? stored.attachedTabId : null;
  } catch (_) {}
  if (authorizedTabId != null) {
    const tab = await tabInfo(authorizedTabId);
    if (!tab) {
      authorizedTabId = null;
      attachedTabId = null;
      await setBadge(false, "");
    } else {
      attachedTabId = (await isTabAttached(authorizedTabId)) ? authorizedTabId : null;
      await setBadge(true);
      await saveState();
      await notifyAuth();
    }
  }
  connect();
}

chrome.runtime.onInstalled.addListener(() => { init(); });
chrome.runtime.onStartup.addListener(() => { init(); });
init();
