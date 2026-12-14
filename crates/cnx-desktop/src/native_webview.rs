//! Native OS interactive browser window (`WKWebView` companion helper on macOS).
//!
//! Avoids adding heavyweight Rust crate dependencies (`wry`) by lazily compiling
//! a tiny self-contained Swift `Cocoa` + `WebKit` helper binary into
//! `~/.codex-native/helpers/` (cached by source hash) and driving it over
//! newline-delimited JSON stdin/stdout.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum WebViewEvent {
    ElementPicked {
        selector: String,
        #[serde(default)]
        tag: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        rect: String,
        #[serde(default)]
        note: String,
    },
    ConsoleError {
        message: String,
    },
    NetworkError {
        url: String,
        #[serde(default)]
        status: u16,
    },
    Navigated {
        url: String,
    },
    Closed,
}

struct ActiveHelper {
    stdin: Option<ChildStdin>,
    child: Child,
}

impl Drop for ActiveHelper {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for NativeWebViewController {
    fn drop(&mut self) {
        self.close();
    }
}

pub(crate) fn validate_webview_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    anyhow::ensure!(
        !trimmed.is_empty() && !raw.chars().any(|c| c.is_control()),
        "WebView URL must be non-empty and free of control characters"
    );
    let parsed = reqwest::Url::parse(trimmed).context("Invalid WebView URL")?;
    anyhow::ensure!(
        matches!(parsed.scheme(), "http" | "https"),
        "Native WebView only permits http:// and https:// URLs (got '{}')",
        parsed.scheme()
    );
    anyhow::ensure!(
        parsed.host_str().is_some(),
        "WebView URL must contain a valid host"
    );
    Ok(parsed.to_string())
}

#[derive(Default)]
pub struct NativeWebViewController {
    active: Mutex<Option<ActiveHelper>>,
    events_rx: Mutex<Option<Receiver<WebViewEvent>>>,
    event_seq: Arc<AtomicU64>,
}

impl NativeWebViewController {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn is_open(&self) -> bool {
        self.active.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    pub fn event_seq(&self) -> u64 {
        self.event_seq.load(Ordering::Acquire)
    }

    pub fn drain_events(&self) -> Vec<WebViewEvent> {
        let mut out = Vec::new();
        let Ok(guard) = self.events_rx.lock() else {
            return out;
        };
        let Some(rx) = guard.as_ref() else {
            return out;
        };
        let mut saw_close = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, WebViewEvent::Closed) {
                saw_close = true;
            }
            out.push(ev);
        }
        drop(guard);
        if saw_close {
            if let Ok(mut active) = self.active.lock() {
                *active = None;
            }
        }
        out
    }

    pub fn open_or_navigate(&self, url: &str, annotate: bool) -> Result<()> {
        let safe_url = validate_webview_url(url)?;
        if self.is_open() {
            self.send_cmd(json!({ "cmd": "navigate", "url": safe_url }))?;
            self.send_cmd(json!({ "cmd": "set_annotate", "enabled": annotate }))?;
            return Ok(());
        }
        let mut child = {
            #[cfg(target_os = "macos")]
            {
                let bin = ensure_macos_webview_helper()?;
                Command::new(&bin)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .with_context(|| format!("Failed to launch WebView helper {}", bin.display()))?
            }
            #[cfg(target_os = "linux")]
            {
                let script = ensure_linux_webview_helper()?;
                Command::new("python3")
                    .arg(&script)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .with_context(|| {
                        format!("Failed to launch Linux WebKit2 helper {}", script.display())
                    })?
            }
            #[cfg(target_os = "windows")]
            {
                let script = ensure_windows_webview_helper()?;
                let mut cmd = Command::new("powershell");
                cnx_protocol::process::hide_std_console_window(&mut cmd);
                cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                    .arg(&script)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .with_context(|| {
                        format!(
                            "Failed to launch Windows WebView helper {}",
                            script.display()
                        )
                    })?
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
            {
                let _ = (url, annotate);
                bail!("Native interactive WebView helper is unsupported on this OS; use CDP Live Preview.")
            }
        };
        let stdin = child.stdin.take().context("WebView helper stdin missing")?;
        let stdout = child
            .stdout
            .take()
            .context("WebView helper stdout missing")?;
        let (tx, rx): (Sender<WebViewEvent>, Receiver<WebViewEvent>) = mpsc::channel();
        let event_seq = Arc::clone(&self.event_seq);
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(ev) = serde_json::from_str::<WebViewEvent>(trimmed) {
                    if tx.send(ev).is_ok() {
                        event_seq.fetch_add(1, Ordering::Release);
                    }
                }
            }
            if tx.send(WebViewEvent::Closed).is_ok() {
                event_seq.fetch_add(1, Ordering::Release);
            }
        });
        *self.events_rx.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = Some(ActiveHelper {
            stdin: Some(stdin),
            child,
        });
        self.send_cmd(json!({ "cmd": "navigate", "url": safe_url }))?;
        self.send_cmd(json!({ "cmd": "set_annotate", "enabled": annotate }))?;
        Ok(())
    }

    pub fn set_annotate(&self, enabled: bool) -> Result<()> {
        if self.is_open() {
            self.send_cmd(json!({ "cmd": "set_annotate", "enabled": enabled }))?;
        }
        Ok(())
    }

    pub fn set_viewport(&self, width: u32, height: u32) -> Result<()> {
        if self.is_open() {
            self.send_cmd(json!({ "cmd": "resize", "width": width, "height": height }))?;
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn reload(&self) -> Result<()> {
        if self.is_open() {
            self.send_cmd(json!({ "cmd": "reload" }))?;
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn go_back(&self) -> Result<()> {
        if self.is_open() {
            self.send_cmd(json!({ "cmd": "back" }))?;
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn go_forward(&self) -> Result<()> {
        if self.is_open() {
            self.send_cmd(json!({ "cmd": "forward" }))?;
        }
        Ok(())
    }

    pub fn close(&self) {
        let _ = self.send_cmd(json!({ "cmd": "close" }));
        if let Ok(mut guard) = self.active.lock() {
            drop(guard.take());
        }
    }

    fn send_cmd(&self, cmd: serde_json::Value) -> Result<()> {
        let mut guard = self
            .active
            .lock()
            .map_err(|_| anyhow::anyhow!("lock poisoned"))?;
        let Some(helper) = guard.as_mut() else {
            bail!("Native WebView is not currently open");
        };
        let Some(stdin) = helper.stdin.as_mut() else {
            bail!("Native WebView stdin is closed");
        };
        let line = format!("{cmd}\n");
        stdin.write_all(line.as_bytes())?;
        stdin.flush()?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn ensure_macos_webview_helper() -> Result<PathBuf> {
    static COMPILE_LOCK: Mutex<()> = Mutex::new(());
    let dir = cnx_runtime::default_managed_data_dir()
        .context("Managed data directory unavailable for WebView helper")?
        .join("helpers");
    std::fs::create_dir_all(&dir)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let hash = MACOS_WEBVIEW_SWIFT
        .bytes()
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        });
    let target_name = format!("codex-webview-{hash:016x}");
    let bin_path = dir.join(&target_name);
    if bin_path.is_file() {
        return Ok(bin_path);
    }
    let _compile_guard = COMPILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if bin_path.is_file() {
        return Ok(bin_path);
    }
    let swift_path = dir.join(format!("{target_name}.swift"));
    let tmp_bin = dir.join(format!("{target_name}.{}.tmp", std::process::id()));
    std::fs::write(&swift_path, MACOS_WEBVIEW_SWIFT)?;
    let mut cmd = Command::new("swiftc");
    cmd.args([
        "-O",
        "-framework",
        "Cocoa",
        "-framework",
        "WebKit",
        swift_path.to_str().unwrap_or_default(),
        "-o",
        tmp_bin.to_str().unwrap_or_default(),
    ]);
    let out = crate::file_browser::run_std_command_bounded(
        &mut cmd,
        "swiftc",
        std::time::Duration::from_secs(60),
        256 * 1024,
    )
    .context("Failed to invoke swiftc for macOS WKWebView helper")?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp_bin);
        bail!(
            "swiftc failed compiling WKWebView helper: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    if let Err(err) = std::fs::rename(&tmp_bin, &bin_path) {
        let _ = std::fs::remove_file(&tmp_bin);
        return Err(err.into());
    }
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with("codex-webview-")
                    && name != target_name
                    && name != format!("{target_name}.swift")
                {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
    Ok(bin_path)
}

#[cfg(target_os = "macos")]
const MACOS_WEBVIEW_SWIFT: &str = r##"import Cocoa
import WebKit

let injectedJS = """
(function() {
  if (window.__codexHooked) return;
  window.__codexHooked = true;
  window.__codexAnnotate = false;
  var origErr = console.error;
  console.error = function() {
    try {
      var msg = Array.from(arguments).map(String).join(' ').slice(0, 400);
      window.webkit.messageHandlers.codex.postMessage({ event: 'console_error', message: msg });
    } catch (_) {}
    return origErr.apply(console, arguments);
  };
  window.addEventListener('error', function(e) {
    try {
      window.webkit.messageHandlers.codex.postMessage({ event: 'console_error', message: String(e.message || 'Uncaught error').slice(0, 400) });
    } catch (_) {}
  });
  var origFetch = window.fetch;
  window.fetch = function() {
    var reqUrl = String(arguments[0] || '');
    return origFetch.apply(this, arguments).then(function(res) {
      if (!res.ok) {
        window.webkit.messageHandlers.codex.postMessage({ event: 'network_error', url: reqUrl, status: res.status });
      }
      return res;
    });
  };
  var hoverBox = document.createElement('div');
  hoverBox.style.cssText = 'position:fixed;pointer-events:none;border:2px solid #3b82f6;background:rgba(59,130,246,0.12);z-index:2147483646;display:none;border-radius:3px;';
  document.documentElement.appendChild(hoverBox);
  var popBox = document.createElement('div');
  popBox.id = '__codex_comment_popover';
  popBox.style.cssText = 'position:fixed;z-index:2147483647;display:none;width:320px;padding:10px;border-radius:8px;background:#18181b;color:#f4f4f5;border:1px solid #3f3f46;box-shadow:0 10px 28px rgba(0,0,0,0.45);font:12px/1.4 -apple-system,BlinkMacSystemFont,sans-serif;';
  var popMeta = document.createElement('div');
  popMeta.style.cssText = 'font-size:11px;color:#93c5fd;margin-bottom:6px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;';
  var popInput = document.createElement('input');
  popInput.type = 'text';
  popInput.placeholder = 'Comment on element for Codex (Enter to send)...';
  popInput.style.cssText = 'width:100%;box-sizing:border-box;padding:6px 8px;border-radius:5px;border:1px solid #52525b;background:#27272a;color:#fafafa;font-size:12px;outline:none;margin-bottom:8px;';
  var popActions = document.createElement('div');
  popActions.style.cssText = 'display:flex;justify-content:flex-end;gap:6px;';
  var cancelBtn = document.createElement('button');
  cancelBtn.type = 'button';
  cancelBtn.textContent = 'Cancel';
  cancelBtn.style.cssText = 'padding:4px 9px;border-radius:5px;border:1px solid #3f3f46;background:#27272a;color:#d4d4d8;font-size:11px;cursor:pointer;';
  var sendBtn = document.createElement('button');
  sendBtn.type = 'button';
  sendBtn.textContent = 'Send to Codex';
  sendBtn.style.cssText = 'padding:4px 10px;border-radius:5px;border:none;background:#2563eb;color:#ffffff;font-size:11px;font-weight:600;cursor:pointer;';
  popActions.appendChild(cancelBtn);
  popActions.appendChild(sendBtn);
  popBox.appendChild(popMeta);
  popBox.appendChild(popInput);
  popBox.appendChild(popActions);
  document.documentElement.appendChild(popBox);
  var pendingPick = null;
  function closePop() {
    pendingPick = null;
    popBox.style.display = 'none';
    popInput.value = '';
  }
  function submitPop() {
    if (!pendingPick) return;
    var payload = pendingPick;
    payload.note = (popInput.value || '').trim().slice(0, 500);
    closePop();
    window.webkit.messageHandlers.codex.postMessage(payload);
  }
  cancelBtn.addEventListener('click', function(ev) { ev.preventDefault(); ev.stopPropagation(); closePop(); });
  sendBtn.addEventListener('click', function(ev) { ev.preventDefault(); ev.stopPropagation(); submitPop(); });
  popInput.addEventListener('keydown', function(ev) {
    ev.stopPropagation();
    if (ev.key === 'Enter') { ev.preventDefault(); submitPop(); }
    else if (ev.key === 'Escape') { ev.preventDefault(); closePop(); }
  });
  function cssPath(el) {
    if (!el || el.nodeType !== 1) return '';
    if (el.id) return '#' + el.id;
    var parts = [];
    while (el && el.nodeType === 1 && parts.length < 5) {
      var tag = el.tagName.toLowerCase();
      var cls = (el.className && typeof el.className === 'string') ? '.' + el.className.trim().split(/\\s+/).slice(0, 2).join('.') : '';
      parts.unshift(tag + (cls === '.' ? '' : cls));
      el = el.parentElement;
    }
    return parts.join(' > ');
  }
  document.addEventListener('mousemove', function(e) {
    if (!window.__codexAnnotate) { hoverBox.style.display = 'none'; closePop(); return; }
    if (popBox.contains(e.target)) return;
    var r = e.target.getBoundingClientRect();
    hoverBox.style.display = 'block';
    hoverBox.style.left = r.left + 'px';
    hoverBox.style.top = r.top + 'px';
    hoverBox.style.width = r.width + 'px';
    hoverBox.style.height = r.height + 'px';
  }, true);
  document.addEventListener('click', function(e) {
    if (!window.__codexAnnotate) return;
    if (popBox.contains(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
    var el = e.target;
    var r = el.getBoundingClientRect();
    var sel = cssPath(el);
    var tag = (el.tagName || '').toLowerCase();
    var rectStr = Math.round(r.left) + ',' + Math.round(r.top) + ' ' + Math.round(r.width) + 'x' + Math.round(r.height);
    pendingPick = {
      event: 'element_picked',
      selector: sel,
      tag: tag,
      text: (el.innerText || '').trim().slice(0, 120),
      rect: rectStr,
      note: ''
    };
    popMeta.textContent = '<' + tag + '> ' + sel;
    var left = Math.max(8, Math.min(window.innerWidth - 344, Math.round(r.left)));
    var top = Math.round(r.bottom + 8);
    if (top + 116 > window.innerHeight) { top = Math.max(8, Math.round(r.top - 116)); }
    popBox.style.left = left + 'px';
    popBox.style.top = top + 'px';
    popBox.style.display = 'block';
    popInput.value = '';
    setTimeout(function() { popInput.focus(); }, 0);
  }, true);
})();
"""

func emit(_ obj: [String: Any]) {
    if let data = try? JSONSerialization.data(withJSONObject: obj),
       let str = String(data: data, encoding: .utf8) {
        print(str)
        fflush(stdout)
    }
}

class Bridge: NSObject, WKScriptMessageHandler, WKNavigationDelegate, NSWindowDelegate {
    var webView: WKWebView!
    var annotateEnabled = false
    func userContentController(_ uc: WKUserContentController, didReceive msg: WKScriptMessage) {
        if let dict = msg.body as? [String: Any] { emit(dict) }
    }
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        let on = annotateEnabled ? "true" : "false"
        webView.evaluateJavaScript("window.__codexAnnotate = \(on);", completionHandler: nil)
        if let u = webView.url?.absoluteString { emit(["event": "navigated", "url": u]) }
    }
    func windowWillClose(_ notification: Notification) {
        emit(["event": "closed"])
        NSApp.terminate(nil)
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let cfg = WKWebViewConfiguration()
let uc = WKUserContentController()
let bridge = Bridge()
uc.add(bridge, name: "codex")
uc.addUserScript(WKUserScript(source: injectedJS, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
cfg.userContentController = uc

let win = NSWindow(contentRect: NSRect(x: 120, y: 120, width: 1120, height: 760),
                   styleMask: [.titled, .closable, .resizable, .miniaturizable],
                   backing: .buffered, defer: false)
win.title = "Codex Native Preview"
let wv = WKWebView(frame: win.contentView!.bounds, configuration: cfg)
wv.autoresizingMask = [.width, .height]
wv.navigationDelegate = bridge
bridge.webView = wv
win.delegate = bridge
win.contentView?.addSubview(wv)
win.makeKeyAndOrderFront(nil)
app.activate(ignoringOtherApps: true)

DispatchQueue.global().async {
    while let line = readLine() {
        guard let data = line.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let cmd = json["cmd"] as? String else { continue }
        DispatchQueue.main.async {
            switch cmd {
            case "navigate":
                if let s = json["url"] as? String,
                   let u = URL(string: s),
                   let scheme = u.scheme?.lowercased(),
                   (scheme == "http" || scheme == "https"),
                   u.host != nil {
                    wv.load(URLRequest(url: u))
                }
            case "reload": wv.reload()
            case "back": wv.goBack()
            case "forward": wv.goForward()
            case "set_annotate":
                let on = (json["enabled"] as? Bool) ?? false
                bridge.annotateEnabled = on
                wv.evaluateJavaScript("window.__codexAnnotate = \(on ? "true" : "false");", completionHandler: nil)
            case "resize":
                let w = (json["width"] as? Double) ?? 1280
                let h = (json["height"] as? Double) ?? 800
                win.setContentSize(NSSize(width: w, height: h))
            case "close":
                win.close()
                NSApp.terminate(nil)
            default: break
            }
        }
    }
    DispatchQueue.main.async { NSApp.terminate(nil) }
}

app.run()
"##;

#[cfg(target_os = "linux")]
fn ensure_linux_webview_helper() -> Result<PathBuf> {
    let dir = cnx_runtime::default_managed_data_dir()
        .context("Managed data directory unavailable for WebView helper")?
        .join("helpers");
    std::fs::create_dir_all(&dir)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let script_path = dir.join("codex-webview-v3.py");
    std::fs::write(&script_path, LINUX_WEBVIEW_PY)?;
    Ok(script_path)
}

#[cfg(target_os = "linux")]
const LINUX_WEBVIEW_PY: &str = r##"#!/usr/bin/env python3
import json, sys, threading
import gi
for ver in ("4.1", "4.0"):
    try:
        gi.require_version("Gtk", "3.0")
        gi.require_version("WebKit2", ver)
        break
    except ValueError:
        continue
from gi.repository import Gtk, WebKit2, GLib

INJECTED_JS = r"""
(function() {
  if (window.__codexHooked) return;
  window.__codexHooked = true;
  window.__codexAnnotate = false;
  var hover = document.createElement('div');
  hover.style.cssText = 'position:fixed;pointer-events:none;border:2px solid #3b82f6;background:rgba(59,130,246,0.12);z-index:2147483646;display:none;border-radius:3px;';
  document.documentElement.appendChild(hover);
  var popBox = document.createElement('div');
  popBox.id = '__codex_comment_popover';
  popBox.style.cssText = 'position:fixed;z-index:2147483647;display:none;width:320px;padding:10px;border-radius:8px;background:#18181b;color:#f4f4f5;border:1px solid #3f3f46;box-shadow:0 10px 28px rgba(0,0,0,0.45);font:12px/1.4 sans-serif;';
  var popMeta = document.createElement('div');
  popMeta.style.cssText = 'font-size:11px;color:#93c5fd;margin-bottom:6px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;';
  var popInput = document.createElement('input');
  popInput.type = 'text';
  popInput.placeholder = 'Comment on element for Codex (Enter to send)...';
  popInput.style.cssText = 'width:100%;box-sizing:border-box;padding:6px 8px;border-radius:5px;border:1px solid #52525b;background:#27272a;color:#fafafa;font-size:12px;outline:none;margin-bottom:8px;';
  var popActions = document.createElement('div');
  popActions.style.cssText = 'display:flex;justify-content:flex-end;gap:6px;';
  var cancelBtn = document.createElement('button');
  cancelBtn.textContent = 'Cancel';
  cancelBtn.style.cssText = 'padding:4px 9px;border-radius:5px;border:1px solid #3f3f46;background:#27272a;color:#d4d4d8;font-size:11px;cursor:pointer;';
  var sendBtn = document.createElement('button');
  sendBtn.textContent = 'Send to Codex';
  sendBtn.style.cssText = 'padding:4px 10px;border-radius:5px;border:none;background:#2563eb;color:#ffffff;font-size:11px;font-weight:600;cursor:pointer;';
  popActions.appendChild(cancelBtn); popActions.appendChild(sendBtn);
  popBox.appendChild(popMeta); popBox.appendChild(popInput); popBox.appendChild(popActions);
  document.documentElement.appendChild(popBox);
  var pendingPick = null;
  function closePop() { pendingPick = null; popBox.style.display = 'none'; popInput.value = ''; }
  function submitPop() {
    if (!pendingPick) return;
    var payload = pendingPick;
    payload.note = (popInput.value || '').trim().slice(0, 500);
    closePop();
    if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.codex) {
      window.webkit.messageHandlers.codex.postMessage(JSON.stringify(payload));
    }
  }
  cancelBtn.addEventListener('click', function(ev) { ev.preventDefault(); ev.stopPropagation(); closePop(); });
  sendBtn.addEventListener('click', function(ev) { ev.preventDefault(); ev.stopPropagation(); submitPop(); });
  popInput.addEventListener('keydown', function(ev) {
    ev.stopPropagation();
    if (ev.key === 'Enter') { ev.preventDefault(); submitPop(); }
    else if (ev.key === 'Escape') { ev.preventDefault(); closePop(); }
  });
  function cssPath(el) {
    if (!el || el.nodeType !== 1) return '';
    if (el.id) return '#' + el.id;
    var parts = [];
    while (el && el.nodeType === 1 && parts.length < 5) {
      parts.unshift(el.tagName.toLowerCase());
      el = el.parentElement;
    }
    return parts.join(' > ');
  }
  document.addEventListener('mousemove', function(e) {
    if (!window.__codexAnnotate) { hover.style.display = 'none'; closePop(); return; }
    if (popBox.contains(e.target)) return;
    var r = e.target.getBoundingClientRect();
    hover.style.display = 'block';
    hover.style.left = r.left + 'px'; hover.style.top = r.top + 'px';
    hover.style.width = r.width + 'px'; hover.style.height = r.height + 'px';
  }, true);
  document.addEventListener('click', function(e) {
    if (!window.__codexAnnotate) return;
    if (popBox.contains(e.target)) return;
    e.preventDefault(); e.stopPropagation();
    var el = e.target, r = el.getBoundingClientRect(), sel = cssPath(el), tag = (el.tagName || '').toLowerCase();
    pendingPick = {
      event: 'element_picked',
      selector: sel,
      tag: tag,
      text: (el.innerText || '').trim().slice(0, 120),
      rect: Math.round(r.left)+','+Math.round(r.top)+' '+Math.round(r.width)+'x'+Math.round(r.height),
      note: ''
    };
    popMeta.textContent = '<' + tag + '> ' + sel;
    var left = Math.max(8, Math.min(window.innerWidth - 344, Math.round(r.left)));
    var top = Math.round(r.bottom + 8);
    if (top + 116 > window.innerHeight) { top = Math.max(8, Math.round(r.top - 116)); }
    popBox.style.left = left + 'px'; popBox.style.top = top + 'px'; popBox.style.display = 'block';
    popInput.value = ''; setTimeout(function() { popInput.focus(); }, 0);
  }, true);
})();
"""

def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

ucm = WebKit2.UserContentManager()
ucm.register_script_message_handler("codex")
ucm.add_script(WebKit2.UserScript(INJECTED_JS, WebKit2.UserContentInjectedFrames.TOP_FRAME, WebKit2.UserScriptInjectionTime.END, None, None))
wv = WebKit2.WebView.new_with_user_content_manager(ucm)

def on_msg(_ucm, js_res):
    try:
        raw = js_res.get_js_value().to_string()
        emit(json.loads(raw))
    except Exception:
        pass
annotate_enabled = [False]
ucm.connect("script-message-received::codex", on_msg)
def on_load_changed(v, ev):
    if ev == WebKit2.LoadEvent.FINISHED:
        on_js = "true" if annotate_enabled[0] else "false"
        v.run_javascript(f"window.__codexAnnotate = {on_js};", None, None, None)
        if v.get_uri():
            emit({"event": "navigated", "url": v.get_uri()})
wv.connect("load-changed", on_load_changed)

win = Gtk.Window(title="Codex Native Preview")
win.set_default_size(1120, 760)
win.add(wv)
win.connect("destroy", lambda *_: (emit({"event": "closed"}), Gtk.main_quit()))
win.show_all()

def reader():
    for line in sys.stdin:
        try:
            msg = json.loads(line)
        except Exception:
            continue
        cmd = msg.get("cmd")
        def apply_cmd():
            if cmd == "navigate" and isinstance(msg.get("url"), str) and msg["url"].startswith(("http://", "https://")):
                wv.load_uri(msg["url"])
            elif cmd == "reload":
                wv.reload()
            elif cmd == "back":
                wv.go_back()
            elif cmd == "forward":
                wv.go_forward()
            elif cmd == "set_annotate":
                annotate_enabled[0] = bool(msg.get("enabled"))
                on = "true" if annotate_enabled[0] else "false"
                wv.run_javascript(f"window.__codexAnnotate = {on};", None, None, None)
            elif cmd == "resize":
                w = int(msg.get("width", 1280))
                h = int(msg.get("height", 800))
                win.resize(w, h)
            elif cmd == "close":
                win.close()
            return False
        GLib.idle_add(apply_cmd)
    GLib.idle_add(Gtk.main_quit)

threading.Thread(target=reader, daemon=True).start()
Gtk.main()
"##;

#[cfg(target_os = "windows")]
fn ensure_windows_webview_helper() -> Result<PathBuf> {
    let dir = cnx_runtime::default_managed_data_dir()
        .context("Managed data directory unavailable for WebView helper")?
        .join("helpers");
    std::fs::create_dir_all(&dir)?;
    let script_path = dir.join("codex-webview-v2.ps1");
    std::fs::write(&script_path, WINDOWS_WEBVIEW_PS1)?;
    Ok(script_path)
}

#[cfg(target_os = "windows")]
const WINDOWS_WEBVIEW_PS1: &str = r##"Add-Type -AssemblyName System.Windows.Forms
$proc = $null
while ($line = [Console]::In.ReadLine()) {
    try { $msg = $line | ConvertFrom-Json } catch { continue }
    if ($msg.cmd -eq "navigate" -and $msg.url -and ($msg.url -match '^https?://[^\s"''`]+$')) {
        if ($proc -and -not $proc.HasExited) { try { $proc.Kill() } catch {} }
        $edge = Get-Command msedge -ErrorAction SilentlyContinue
        if ($edge) {
            $proc = Start-Process -FilePath $edge.Source -ArgumentList "--app=$($msg.url)" -PassThru
        } else {
            $form = New-Object System.Windows.Forms.Form
            $form.Text = "Codex Native Preview"
            $form.Width = 1120; $form.Height = 760
            $wb = New-Object System.Windows.Forms.WebBrowser
            $wb.Dock = 'Fill'; $wb.Navigate($msg.url)
            $form.Controls.Add($wb)
            $form.Show()
        }
        [Console]::Out.WriteLine((@{ event = "navigated"; url = $msg.url } | ConvertTo-Json -Compress))
        [Console]::Out.Flush()
    } elseif ($msg.cmd -eq "close") {
        if ($proc -and -not $proc.HasExited) { try { $proc.Kill() } catch {} }
        [Console]::Out.WriteLine((@{ event = "closed" } | ConvertTo-Json -Compress))
        [Console]::Out.Flush()
        break
    }
}
"##;

#[cfg(test)]
mod tests {
    use super::WebViewEvent;

    #[test]
    fn webview_url_restricts_to_http_and_https() {
        assert!(super::validate_webview_url("http://127.0.0.1:3000/app").is_ok());
        assert!(super::validate_webview_url("https://localhost:5173/").is_ok());
        assert!(super::validate_webview_url("file:///etc/passwd").is_err());
        assert!(super::validate_webview_url("javascript:alert(1)").is_err());
        assert!(super::validate_webview_url("data:text/html,<h1>x</h1>").is_err());
        assert!(super::validate_webview_url("https://example.com/\n").is_err());
    }

    #[test]
    fn element_picked_event_deserializes_inline_comment_note() {
        let raw = r##"{"event":"element_picked","selector":"#hero > button.cta","tag":"button","text":"Deploy","rect":"120,240 96x36","note":"Make primary button padding 14px"}"##;
        let ev: WebViewEvent = serde_json::from_str(raw).expect("parse element_picked");
        assert_eq!(
            ev,
            WebViewEvent::ElementPicked {
                selector: "#hero > button.cta".into(),
                tag: "button".into(),
                text: "Deploy".into(),
                rect: "120,240 96x36".into(),
                note: "Make primary button padding 14px".into(),
            }
        );
        #[cfg(target_os = "macos")]
        {
            assert!(super::MACOS_WEBVIEW_SWIFT.contains("__codex_comment_popover"));
            assert!(super::MACOS_WEBVIEW_SWIFT.contains("Send to Codex"));
        }
    }
}
