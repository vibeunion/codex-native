//! Native OS menu bar / system tray companion helper (macOS `NSStatusBar`).
//!
//! Uses a lightweight Swift helper binary cached under `~/.codex-native/helpers/`
//! without adding heavyweight tray crate dependencies to Cargo.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TrayMenuEvent {
    ShowMainWindow,
    OpenQuickAsk,
    OpenApprovals,
    ToggleVoice,
    Quit,
}

struct ActiveTray {
    stdin: Option<ChildStdin>,
    child: Child,
}

impl Drop for ActiveTray {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for NativeTrayController {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Default)]
pub struct NativeTrayController {
    active: Mutex<Option<ActiveTray>>,
    events_rx: Mutex<Option<Receiver<TrayMenuEvent>>>,
    event_seq: Arc<AtomicU64>,
}

impl NativeTrayController {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn is_running(&self) -> bool {
        self.active.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    pub fn event_seq(&self) -> u64 {
        self.event_seq.load(Ordering::Acquire)
    }

    pub fn drain_events(&self) -> Vec<TrayMenuEvent> {
        let mut out = Vec::new();
        let Ok(guard) = self.events_rx.lock() else {
            return out;
        };
        let Some(rx) = guard.as_ref() else {
            return out;
        };
        while let Ok(ev) = rx.try_recv() {
            out.push(ev);
        }
        out
    }

    pub fn start(&self) -> Result<()> {
        if self.is_running() {
            return Ok(());
        }
        let mut child = {
            #[cfg(target_os = "macos")]
            {
                let bin = ensure_macos_tray_helper()?;
                Command::new(&bin)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .with_context(|| {
                        format!("Failed to launch macOS tray helper {}", bin.display())
                    })?
            }
            #[cfg(target_os = "linux")]
            {
                let script = ensure_linux_tray_helper()?;
                Command::new("python3")
                    .arg(&script)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .with_context(|| {
                        format!("Failed to launch Linux tray helper {}", script.display())
                    })?
            }
            #[cfg(target_os = "windows")]
            {
                let script = ensure_windows_tray_helper()?;
                let mut cmd = Command::new("powershell");
                cnx_protocol::process::hide_std_console_window(&mut cmd);
                cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                    .arg(&script)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .with_context(|| {
                        format!("Failed to launch Windows tray helper {}", script.display())
                    })?
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
            {
                anyhow::bail!("Native tray helper is unsupported on this OS; tray status is exported to ~/.codex-native/tray-status.json.")
            }
        };
        let stdin = child.stdin.take().context("Tray helper stdin missing")?;
        let stdout = child.stdout.take().context("Tray helper stdout missing")?;
        let (tx, rx): (Sender<TrayMenuEvent>, Receiver<TrayMenuEvent>) = mpsc::channel();
        let event_seq = Arc::clone(&self.event_seq);
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(ev) = serde_json::from_str::<TrayMenuEvent>(trimmed) {
                    if tx.send(ev).is_ok() {
                        event_seq.fetch_add(1, Ordering::Release);
                    }
                }
            }
        });
        *self.events_rx.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = Some(ActiveTray {
            stdin: Some(stdin),
            child,
        });
        Ok(())
    }

    pub fn update_status(&self, running: usize, pending_approvals: usize) {
        let Ok(mut guard) = self.active.lock() else {
            return;
        };
        let Some(tray) = guard.as_mut() else {
            return;
        };
        let line = format!(
            "{}\n",
            json!({
                "running": running,
                "pending_approvals": pending_approvals,
            })
        );
        let write_ok = tray
            .stdin
            .as_mut()
            .is_some_and(|s| s.write_all(line.as_bytes()).is_ok() && s.flush().is_ok());
        if !write_ok {
            *guard = None;
        }
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.active.lock() {
            drop(guard.take());
        }
    }
}

#[cfg(target_os = "macos")]
fn ensure_macos_tray_helper() -> Result<PathBuf> {
    static COMPILE_LOCK: Mutex<()> = Mutex::new(());
    let dir = cnx_runtime::default_managed_data_dir()
        .context("Managed data directory unavailable for tray helper")?
        .join("helpers");
    std::fs::create_dir_all(&dir)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let hash = MACOS_TRAY_SWIFT
        .bytes()
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        });
    let target_name = format!("codex-tray-{hash:016x}");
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
    std::fs::write(&swift_path, MACOS_TRAY_SWIFT)?;
    let mut cmd = Command::new("swiftc");
    cmd.args([
        "-O",
        "-framework",
        "Cocoa",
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
    .context("Failed to invoke swiftc for macOS NSStatusBar tray helper")?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp_bin);
        anyhow::bail!(
            "swiftc failed compiling tray helper: {}",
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
                if name.starts_with("codex-tray-")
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
const MACOS_TRAY_SWIFT: &str = r##"import Cocoa

class TrayDelegate: NSObject, NSApplicationDelegate {
    var statusItem: NSStatusItem!
    var statusRow: NSMenuItem!
    func applicationDidFinishLaunching(_ n: Notification) {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        statusItem.button?.title = "✦"
        let menu = NSMenu()
        statusRow = NSMenuItem(title: "Codex Native · Idle", action: nil, keyEquivalent: "")
        statusRow.isEnabled = false
        menu.addItem(statusRow)
        menu.addItem(NSMenuItem.separator())
        menu.addItem(makeItem("Show Codex Native", #selector(onShow)))
        menu.addItem(makeItem("Quick Ask", #selector(onQuickAsk)))
        menu.addItem(makeItem("Pending Approvals", #selector(onApprovals)))
        menu.addItem(makeItem("Voice Dictation", #selector(onVoice)))
        menu.addItem(NSMenuItem.separator())
        menu.addItem(makeItem("Quit Companion", #selector(onQuit)))
        statusItem.menu = menu

        DispatchQueue.global().async {
            while let line = readLine() {
                guard let data = line.data(using: .utf8),
                      let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { continue }
                let running = (obj["running"] as? Int) ?? 0
                let pending = (obj["pending_approvals"] as? Int) ?? 0
                DispatchQueue.main.async {
                    if pending > 0 {
                        self.statusItem.button?.title = "✦ !\(pending)"
                        self.statusRow.title = "Running: \(running) · Approvals: \(pending)"
                    } else if running > 0 {
                        self.statusItem.button?.title = "✦ \(running)"
                        self.statusRow.title = "Running threads: \(running)"
                    } else {
                        self.statusItem.button?.title = "✦"
                        self.statusRow.title = "Codex Native · Idle"
                    }
                }
            }
            DispatchQueue.main.async { NSApp.terminate(nil) }
        }
    }
    func makeItem(_ title: String, _ sel: Selector) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: sel, keyEquivalent: "")
        item.target = self
        return item
    }
    func emit(_ action: String) {
        print("{\"action\":\"\(action)\"}")
        fflush(stdout)
    }
    @objc func onShow() { emit("show_main_window") }
    @objc func onQuickAsk() { emit("open_quick_ask") }
    @objc func onApprovals() { emit("open_approvals") }
    @objc func onVoice() { emit("toggle_voice") }
    @objc func onQuit() { emit("quit"); NSApp.terminate(nil) }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let del = TrayDelegate()
app.delegate = del
app.run()
"##;

#[cfg(target_os = "linux")]
fn ensure_linux_tray_helper() -> Result<PathBuf> {
    let dir = cnx_runtime::default_managed_data_dir()
        .context("Managed data directory unavailable for tray helper")?
        .join("helpers");
    std::fs::create_dir_all(&dir)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let script_path = dir.join("codex-tray-v1.py");
    std::fs::write(&script_path, LINUX_TRAY_PY)?;
    Ok(script_path)
}

#[cfg(target_os = "linux")]
const LINUX_TRAY_PY: &str = r##"#!/usr/bin/env python3
import json, sys, threading
import gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, GLib

AppInd = None
for mod in ("AyatanaAppIndicator3", "AppIndicator3"):
    try:
        gi.require_version(mod, "0.1")
        AppInd = getattr(__import__(f"gi.repository.{mod}", fromlist=[mod]), mod)
        break
    except Exception:
        pass

def emit(action):
    sys.stdout.write(json.dumps({"action": action}) + "\n")
    sys.stdout.flush()

menu = Gtk.Menu()
status_item = Gtk.MenuItem(label="Codex Native · Idle")
status_item.set_sensitive(False)
menu.append(status_item)
menu.append(Gtk.SeparatorMenuItem())
for title, act in [
    ("Show Codex Native", "show_main_window"),
    ("Quick Ask", "open_quick_ask"),
    ("Pending Approvals", "open_approvals"),
    ("Voice Dictation", "toggle_voice"),
]:
    mi = Gtk.MenuItem(label=title)
    mi.connect("activate", lambda _w, a=act: emit(a))
    menu.append(mi)
menu.append(Gtk.SeparatorMenuItem())
quit_item = Gtk.MenuItem(label="Quit Companion")
quit_item.connect("activate", lambda _w: (emit("quit"), Gtk.main_quit()))
menu.append(quit_item)
menu.show_all()

if AppInd is not None:
    ind = AppInd.Indicator.new("codex-native", "applications-development", AppInd.IndicatorCategory.APPLICATION_STATUS)
    ind.set_status(AppInd.IndicatorStatus.ACTIVE)
    ind.set_menu(menu)
else:
    icon = Gtk.StatusIcon()
    icon.set_from_icon_name("applications-development")
    icon.connect("popup-menu", lambda i, b, t: menu.popup(None, None, None, i, b, t))

def reader():
    for line in sys.stdin:
        try:
            obj = json.loads(line)
        except Exception:
            continue
        r = int(obj.get("running", 0))
        p = int(obj.get("pending_approvals", 0))
        def upd():
            if p > 0:
                status_item.set_label(f"Running: {r} · Approvals: {p}")
            elif r > 0:
                status_item.set_label(f"Running threads: {r}")
            else:
                status_item.set_label("Codex Native · Idle")
            return False
        GLib.idle_add(upd)
    GLib.idle_add(Gtk.main_quit)

threading.Thread(target=reader, daemon=True).start()
Gtk.main()
"##;

#[cfg(target_os = "windows")]
fn ensure_windows_tray_helper() -> Result<PathBuf> {
    let dir = cnx_runtime::default_managed_data_dir()
        .context("Managed data directory unavailable for tray helper")?
        .join("helpers");
    std::fs::create_dir_all(&dir)?;
    let script_path = dir.join("codex-tray-v1.ps1");
    std::fs::write(&script_path, WINDOWS_TRAY_PS1)?;
    Ok(script_path)
}

#[cfg(target_os = "windows")]
const WINDOWS_TRAY_PS1: &str = r##"Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$icon = New-Object System.Windows.Forms.NotifyIcon
$icon.Icon = [System.Drawing.SystemIcons]::Information
$icon.Text = "Codex Native · Idle"
$icon.Visible = $true

$menu = New-Object System.Windows.Forms.ContextMenuStrip
function Emit-Act($act) {
    [Console]::Out.WriteLine((@{ action = $act } | ConvertTo-Json -Compress))
    [Console]::Out.Flush()
}
$items = @(
    @("Show Codex Native", "show_main_window"),
    @("Quick Ask", "open_quick_ask"),
    @("Pending Approvals", "open_approvals"),
    @("Voice Dictation", "toggle_voice")
)
foreach ($pair in $items) {
    $mi = $menu.Items.Add($pair[0])
    $act = $pair[1]
    $mi.Add_Click({ Emit-Act $act }.GetNewClosure())
}
$q = $menu.Items.Add("Quit Companion")
$q.Add_Click({ Emit-Act "quit"; $icon.Visible = $false; [System.Windows.Forms.Application]::Exit() })
$icon.ContextMenuStrip = $menu

[System.Threading.Tasks.Task]::Run([Action]{
    while ($line = [Console]::In.ReadLine()) {
        try { $obj = $line | ConvertFrom-Json } catch { continue }
        $r = [int]$obj.running; $p = [int]$obj.pending_approvals
        if ($p -gt 0) { $icon.Text = "Running: $r · Approvals: $p" }
        elseif ($r -gt 0) { $icon.Text = "Running threads: $r" }
        else { $icon.Text = "Codex Native · Idle" }
    }
    [System.Windows.Forms.Application]::Exit()
}) | Out-Null

[System.Windows.Forms.Application]::Run()
"##;
