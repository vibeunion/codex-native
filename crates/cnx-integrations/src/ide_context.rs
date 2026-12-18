//! Local IDE live context bridge (active file, selection, open files & LSP diagnostics).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeDiagnostic {
    pub file: String,
    #[serde(default)]
    pub line: usize,
    #[serde(default)]
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeContextSnapshot {
    #[serde(default)]
    pub editor: String,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub active_file: Option<String>,
    #[serde(default)]
    pub cursor_line: Option<usize>,
    #[serde(default)]
    pub selection_start_line: Option<usize>,
    #[serde(default)]
    pub selection_end_line: Option<usize>,
    #[serde(default)]
    pub selection_text: Option<String>,
    #[serde(default)]
    pub open_files: Vec<String>,
    #[serde(default)]
    pub diagnostics: Vec<IdeDiagnostic>,
    #[serde(default)]
    pub updated_at: u64,
}

pub fn default_ide_context_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    match home {
        Some(dir) => dir.join(".codex-native").join("ide_context.json"),
        None => std::env::temp_dir().join("codex-native-ide-context.json"),
    }
}

pub fn write_ide_context_snapshot(path: &Path, snapshot: &IdeContextSnapshot) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create dir {}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(snapshot)?;
    std::fs::write(path, json)
        .with_context(|| format!("Failed to write IDE context {}", path.display()))?;
    Ok(())
}

pub fn read_ide_context_snapshot(path: &Path) -> Option<IdeContextSnapshot> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<IdeContextSnapshot>(&raw).ok()
}

/// Formats active editor file, selection, and diagnostics for prepending to user prompts.
pub fn format_ide_context_prompt(
    snapshot: &IdeContextSnapshot,
    workspace: &Path,
) -> Option<String> {
    let active = snapshot
        .active_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let selection = snapshot
        .selection_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if active.is_none() && selection.is_none() && snapshot.diagnostics.is_empty() {
        return None;
    }

    let mut lines = vec![format!(
        "<ide_context editor=\"{}\" workspace=\"{}\">",
        if snapshot.editor.is_empty() {
            "IDE"
        } else {
            &snapshot.editor
        },
        workspace.display()
    )];
    if let Some(file) = active {
        match snapshot.cursor_line {
            Some(line) if line > 0 => lines.push(format!("Active file: {file}:{line}")),
            _ => lines.push(format!("Active file: {file}")),
        }
    }
    if let Some(sel) = selection {
        let range = match (snapshot.selection_start_line, snapshot.selection_end_line) {
            (Some(a), Some(b)) => format!(" (L{a}-L{b})"),
            _ => String::new(),
        };
        let clipped: String = sel.chars().take(4000).collect();
        lines.push(format!("Selected code{range}:\n```\n{clipped}\n```"));
    }
    if !snapshot.diagnostics.is_empty() {
        lines.push("Active diagnostics:".into());
        for d in snapshot.diagnostics.iter().take(12) {
            lines.push(format!(
                "- [{}] {}:{} — {}",
                if d.severity.is_empty() {
                    "error"
                } else {
                    &d.severity
                },
                d.file,
                d.line,
                d.message
            ));
        }
    }
    lines.push("</ide_context>".into());
    Some(lines.join("\n"))
}

pub fn generate_vscode_companion_snippet() -> &'static str {
    r#"// VS Code / Cursor companion extension snippet (writes ~/.codex-native/ide_context.json)
const fs = require('fs');
const os = require('os');
const path = require('path');
const vscode = require('vscode');
function pushContext() {
  const ed = vscode.window.activeTextEditor;
  const diags = vscode.languages.getDiagnostics().flatMap(([uri, list]) =>
    list.slice(0, 8).map(d => ({ file: uri.fsPath, line: d.range.start.line + 1, severity: 'error', message: d.message }))
  );
  const payload = {
    editor: vscode.env.appName,
    workspace: vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || null,
    active_file: ed?.document.uri.fsPath || null,
    cursor_line: ed ? ed.selection.active.line + 1 : null,
    selection_start_line: ed && !ed.selection.isEmpty ? ed.selection.start.line + 1 : null,
    selection_end_line: ed && !ed.selection.isEmpty ? ed.selection.end.line + 1 : null,
    selection_text: ed && !ed.selection.isEmpty ? ed.document.getText(ed.selection) : null,
    open_files: vscode.window.visibleTextEditors.map(e => e.document.uri.fsPath),
    diagnostics: diags,
    updated_at: Math.floor(Date.now() / 1000)
  };
  const out = path.join(os.homedir(), '.codex-native', 'ide_context.json');
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, JSON.stringify(payload, null, 2));
}
"#
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdeExtensionTarget {
    VsCode,
    Cursor,
}

impl IdeExtensionTarget {
    pub const ALL: [Self; 2] = [Self::VsCode, Self::Cursor];

    pub const fn label(self) -> &'static str {
        match self {
            Self::VsCode => "VS Code",
            Self::Cursor => "Cursor",
        }
    }

    pub const fn home_subdir(self) -> &'static str {
        match self {
            Self::VsCode => ".vscode",
            Self::Cursor => ".cursor",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdeExtensionStatus {
    pub target: IdeExtensionTarget,
    pub installed: bool,
    pub path: PathBuf,
}

const IDE_EXT_FOLDER: &str = "codex-native.ide-bridge-0.1.0";

fn extension_dir_in(base_home: &Path, target: IdeExtensionTarget) -> PathBuf {
    base_home
        .join(target.home_subdir())
        .join("extensions")
        .join(IDE_EXT_FOLDER)
}

fn default_user_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

pub fn inspect_ide_bridge_extensions_in(base_home: &Path) -> Vec<IdeExtensionStatus> {
    IdeExtensionTarget::ALL
        .into_iter()
        .map(|target| {
            let dir = extension_dir_in(base_home, target);
            IdeExtensionStatus {
                target,
                installed: dir.join("package.json").is_file() && dir.join("extension.js").is_file(),
                path: dir,
            }
        })
        .collect()
}

pub fn inspect_ide_bridge_extensions() -> Vec<IdeExtensionStatus> {
    inspect_ide_bridge_extensions_in(&default_user_home())
}

/// Installs a zero-build pure-JS VS Code / Cursor companion extension with a live `codex-harness` sidebar.
pub fn install_ide_bridge_extension_in(
    base_home: &Path,
    target: IdeExtensionTarget,
) -> Result<PathBuf> {
    let dir = extension_dir_in(base_home, target);
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create extension dir {}", dir.display()))?;
    let pkg = serde_json::json!({
        "name": "codex-native-ide-bridge",
        "displayName": "Codex Native IDE Bridge",
        "description": "Live Codex Native sidebar, approval workflow, diff viewer, and IDE context bridge.",
        "version": "0.2.0",
        "publisher": "codex-native",
        "engines": { "vscode": "^1.75.0" },
        "activationEvents": ["onStartupFinished", "onView:codexNative.sidebarView"],
        "contributes": {
            "viewsContainers": {
                "activitybar": [
                    {
                        "id": "codex-native",
                        "title": "Codex Native",
                        "icon": "$(sparkle)"
                    }
                ]
            },
            "views": {
                "codex-native": [
                    {
                        "type": "webview",
                        "id": "codexNative.sidebarView",
                        "name": "Codex Native"
                    }
                ]
            },
            "commands": [
                { "command": "codexNative.showBridgeInfo", "title": "Codex Native: Show App-Server Bridge Info" },
                { "command": "codexNative.openSidebar", "title": "Codex Native: Focus Sidebar" },
                { "command": "codexNative.sendSelection", "title": "Codex Native: Send Selection to Sidebar" },
                { "command": "codexNative.reviewDiff", "title": "Codex Native: Review Current Diff" }
            ],
            "configuration": {
                "title": "Codex Native",
                "properties": {
                    "codexNative.harnessPath": {
                        "type": "string",
                        "default": "",
                        "description": "Optional explicit path to the codex-harness or cnx-harness binary."
                    }
                }
            }
        },
        "main": "./extension.js"
    });
    std::fs::write(
        dir.join("package.json"),
        serde_json::to_string_pretty(&pkg)?,
    )?;

    let (primary_harness, fallback_harness) = match cnx_protocol::types::EngineKind::default() {
        cnx_protocol::types::EngineKind::PiNative => ("cnx-harness", "codex-harness"),
        cnx_protocol::types::EngineKind::CodexCompatible => ("codex-harness", "cnx-harness"),
    };
    let ext_js = r##"'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const cp = require('child_process');
const vscode = require('vscode');

let timer = null;
let latestPayload = null;

function collectIdePayload() {
  const ed = vscode.window.activeTextEditor;
  const diags = [];
  for (const [uri, list] of vscode.languages.getDiagnostics()) {
    for (const d of list) {
      if (diags.length >= 24) break;
      const sev = d.severity === vscode.DiagnosticSeverity.Error ? 'error'
        : d.severity === vscode.DiagnosticSeverity.Warning ? 'warning' : 'info';
      diags.push({
        file: uri.fsPath,
        line: (d.range?.start?.line || 0) + 1,
        severity: sev,
        message: d.message
      });
    }
  }
  return {
    editor: vscode.env.appName || 'VS Code',
    workspace: vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || null,
    active_file: ed?.document.uri.fsPath || null,
    cursor_line: ed ? ed.selection.active.line + 1 : null,
    selection_start_line: ed && !ed.selection.isEmpty ? ed.selection.start.line + 1 : null,
    selection_end_line: ed && !ed.selection.isEmpty ? ed.selection.end.line + 1 : null,
    selection_text: ed && !ed.selection.isEmpty ? ed.document.getText(ed.selection).slice(0, 4000) : null,
    open_files: vscode.window.visibleTextEditors.map((e) => e.document.uri.fsPath),
    diagnostics: diags,
    updated_at: Math.floor(Date.now() / 1000)
  };
}

function writeSnapshot() {
  try {
    latestPayload = collectIdePayload();
    const out = path.join(os.homedir(), '.codex-native', 'ide_context.json');
    fs.mkdirSync(path.dirname(out), { recursive: true });
    fs.writeFileSync(out, JSON.stringify(latestPayload, null, 2));
    if (harnessClient && harnessClient.isConnected()) {
      harnessClient.notify('ide/context', latestPayload);
    }
  } catch (_) {}
}

function scheduleWrite() {
  if (timer) clearTimeout(timer);
  timer = setTimeout(writeSnapshot, 180);
}

function resolveHarnessBinary() {
  const cfgPath = (vscode.workspace.getConfiguration('codexNative').get('harnessPath') || '').trim();
  if (cfgPath && fs.existsSync(cfgPath)) return cfgPath;
  const ext = process.platform === 'win32' ? '.exe' : '';
  const candidates = ['__PRIMARY_HARNESS__', '__FALLBACK_HARNESS__'];
  for (const name of candidates) {
    for (const root of ['.pi-native', '.codex-native']) {
      const binLocal = path.join(os.homedir(), root, 'bin', name + ext);
      if (fs.existsSync(binLocal)) return binLocal;
    }
  }
  return '__PRIMARY_HARNESS__';
}

class HarnessClient {
  constructor(onEvent) {
    this.proc = null;
    this.nextId = 1;
    this.pending = new Map();
    this.buffer = '';
    this.threadId = null;
    this.onEvent = onEvent;
  }

  isConnected() {
    return !!this.proc && !this.proc.killed;
  }

  async ensureStarted() {
    if (this.isConnected()) return;
    const bin = resolveHarnessBinary();
    const cwd = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || os.homedir();
    this.proc = cp.spawn(bin, [], { cwd, stdio: ['pipe', 'pipe', 'pipe'] });
    if (this.proc.stderr) {
      this.proc.stderr.setEncoding('utf8');
      this.proc.stderr.on('data', () => {});
    }
    this.proc.stdout.setEncoding('utf8');
    this.proc.stdout.on('data', (chunk) => {
      this.buffer += chunk;
      let nl;
      while ((nl = this.buffer.indexOf('\n')) >= 0) {
        const line = this.buffer.slice(0, nl).trim();
        this.buffer = this.buffer.slice(nl + 1);
        if (!line) continue;
        try {
          const msg = JSON.parse(line);
          if (msg.id !== undefined && this.pending.has(msg.id)) {
            const { resolve, reject } = this.pending.get(msg.id);
            this.pending.delete(msg.id);
            if (msg.error) reject(new Error(msg.error.message || 'RPC error'));
            else resolve(msg.result);
          } else {
            this.onEvent(msg);
          }
        } catch (_) {}
      }
    });
    this.proc.on('exit', () => {
      this.proc = null;
      this.buffer = '';
      for (const { reject } of this.pending.values()) {
        reject(new Error('harness process exited'));
      }
      this.pending.clear();
      this.onEvent({ method: 'status', params: { connected: false } });
    });
    await this.request('initialize', { clientInfo: { name: 'codex-native-vscode', version: '0.2.0' } });
    const thread = await this.request('thread/start', { cwd });
    this.threadId = thread?.threadId || thread?.id || 'default';
    await this.request('model/list', {}).catch(() => null);
    this.onEvent({ method: 'status', params: { connected: true, threadId: this.threadId } });
  }

  request(method, params) {
    if (!this.proc) return Promise.reject(new Error('harness not running'));
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.proc.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
    });
  }

  notify(method, params) {
    if (!this.proc) return;
    this.proc.stdin.write(JSON.stringify({ jsonrpc: '2.0', method, params }) + '\n');
  }

  dispose() {
    if (this.proc) {
      try { this.proc.kill(); } catch (_) {}
      this.proc = null;
    }
    this.buffer = '';
    for (const { reject } of this.pending.values()) {
      reject(new Error('harness disposed'));
    }
    this.pending.clear();
  }
}

let harnessClient = null;
let sidebarProvider = null;

class CodexSidebarProvider {
  constructor() {
    this.view = null;
  }

  resolveWebviewView(webviewView) {
    this.view = webviewView;
    webviewView.webview.options = { enableScripts: true };
    webviewView.webview.html = this.getHtml();
    webviewView.webview.onDidReceiveMessage(async (msg) => {
      try {
        await harnessClient.ensureStarted();
        if (msg.type === 'sendPrompt' && msg.text) {
          this.post({ type: 'log', role: 'user', text: msg.text });
          await harnessClient.request('turn/start', {
            threadId: harnessClient.threadId,
            input: msg.text,
            ideContext: latestPayload || collectIdePayload()
          });
        } else if (msg.type === 'reviewDiff') {
          const res = await harnessClient.request('review/start', { threadId: harnessClient.threadId });
          this.post({ type: 'log', role: 'assistant', text: JSON.stringify(res, null, 2) });
        } else if (msg.type === 'turnDiff') {
          const res = await harnessClient.request('turn/diff', { threadId: harnessClient.threadId });
          this.post({ type: 'log', role: 'assistant', text: JSON.stringify(res, null, 2) });
        } else if (msg.type === 'approval') {
          await harnessClient.request('approval/respond', { requestId: msg.requestId, allow: !!msg.allow });
        } else if (msg.type === 'openFile' && msg.file) {
          const doc = await vscode.workspace.openTextDocument(vscode.Uri.file(msg.file));
          const ed = await vscode.window.showTextDocument(doc);
          if (msg.line) {
            const pos = new vscode.Position(Math.max(0, msg.line - 1), 0);
            ed.selection = new vscode.Selection(pos, pos);
            ed.revealRange(new vscode.Range(pos, pos));
          }
        }
      } catch (err) {
        this.post({ type: 'log', role: 'error', text: String(err.message || err) });
      }
    });
  }

  post(data) {
    if (this.view) {
      this.view.webview.postMessage(data);
    }
  }

  getHtml() {
    return `<!DOCTYPE html><html><body style="font-family:var(--vscode-font-family);padding:8px;color:var(--vscode-foreground);">
      <div style="display:flex;gap:4px;margin-bottom:8px;">
        <button id="rev">Review Diff</button>
        <button id="tdiff">Turn Diff</button>
      </div>
      <div id="approvals"></div>
      <div id="feed" style="font-size:12px;white-space:pre-wrap;max-height:62vh;overflow:auto;margin-bottom:8px;"></div>
      <textarea id="prompt" rows="3" style="width:100%;box-sizing:border-box;" placeholder="Ask Codex Native..."></textarea>
      <button id="send" style="margin-top:4px;width:100%;">Send</button>
      <script>
        const vscode = acquireVsCodeApi();
        const feed = document.getElementById('feed');
        const approvals = document.getElementById('approvals');
        let activeStreamNode = null;
        document.getElementById('send').onclick = () => {
          const el = document.getElementById('prompt');
          const text = el.value.trim();
          if (!text) return;
          el.value = '';
          vscode.postMessage({ type: 'sendPrompt', text });
        };
        document.getElementById('rev').onclick = () => vscode.postMessage({ type: 'reviewDiff' });
        document.getElementById('tdiff').onclick = () => vscode.postMessage({ type: 'turnDiff' });
        window.addEventListener('message', (e) => {
          const m = e.data;
          if (m.type === 'log') {
            activeStreamNode = null;
            const d = document.createElement('div');
            d.textContent = '[' + m.role + '] ' + m.text;
            feed.appendChild(d);
            feed.scrollTop = feed.scrollHeight;
          } else if (m.type === 'rpc') {
            const msg = m.payload;
            if (msg.method === 'approval/request') {
              activeStreamNode = null;
              const card = document.createElement('div');
              card.style.cssText = 'border:1px solid var(--vscode-focusBorder);padding:6px;margin-bottom:6px;';
              card.innerText = 'Approval: ' + JSON.stringify(msg.params || {});
              const allow = document.createElement('button');
              allow.textContent = 'Approve';
              allow.onclick = () => { vscode.postMessage({ type: 'approval', requestId: msg.params?.requestId || msg.id, allow: true }); card.remove(); };
              const deny = document.createElement('button');
              deny.textContent = 'Deny';
              deny.onclick = () => { vscode.postMessage({ type: 'approval', requestId: msg.params?.requestId || msg.id, allow: false }); card.remove(); };
              card.appendChild(allow);
              card.appendChild(deny);
              approvals.appendChild(card);
            } else if (msg.params?.delta) {
              if (!activeStreamNode) {
                activeStreamNode = document.createElement('div');
                activeStreamNode.className = 'stream';
                feed.appendChild(activeStreamNode);
              }
              activeStreamNode.textContent += msg.params.delta;
              feed.scrollTop = feed.scrollHeight;
            }
          }
        });
      </script></body></html>`;
  }
}

exports.activate = function activate(context) {
  sidebarProvider = new CodexSidebarProvider();
  harnessClient = new HarnessClient((rpcMsg) => {
    sidebarProvider.post({ type: 'rpc', payload: rpcMsg });
  });
  scheduleWrite();
  context.subscriptions.push(
    vscode.window.registerWebviewViewProvider('codexNative.sidebarView', sidebarProvider),
    vscode.window.onDidChangeActiveTextEditor(scheduleWrite),
    vscode.window.onDidChangeTextEditorSelection(scheduleWrite),
    vscode.languages.onDidChangeDiagnostics(scheduleWrite),
    vscode.commands.registerCommand('codexNative.showBridgeInfo', () => {
      vscode.window.showInformationMessage(
        'Codex Native Bridge v0.2.0 active (~/.codex-native/ide_context.json + codex-harness sidebar).'
      );
    }),
    vscode.commands.registerCommand('codexNative.openSidebar', () => {
      vscode.commands.executeCommand('codexNative.sidebarView.focus');
    }),
    vscode.commands.registerCommand('codexNative.sendSelection', async () => {
      writeSnapshot();
      await vscode.commands.executeCommand('codexNative.sidebarView.focus');
      if (latestPayload?.selection_text) {
        sidebarProvider.post({ type: 'log', role: 'selection', text: latestPayload.selection_text });
      }
    }),
    vscode.commands.registerCommand('codexNative.reviewDiff', async () => {
      await vscode.commands.executeCommand('codexNative.sidebarView.focus');
      try {
        await harnessClient.ensureStarted();
        const res = await harnessClient.request('review/start', { threadId: harnessClient.threadId });
        sidebarProvider.post({ type: 'log', role: 'review', text: JSON.stringify(res, null, 2) });
      } catch (err) {
        sidebarProvider.post({ type: 'log', role: 'error', text: String(err.message || err) });
      }
    })
  );
};
exports.deactivate = function deactivate() {
  if (timer) clearTimeout(timer);
  if (harnessClient) harnessClient.dispose();
};
"##;
    std::fs::write(
        dir.join("extension.js"),
        ext_js
            .replace("__PRIMARY_HARNESS__", primary_harness)
            .replace("__FALLBACK_HARNESS__", fallback_harness),
    )?;
    Ok(dir)
}

pub fn install_ide_bridge_extension(target: IdeExtensionTarget) -> Result<PathBuf> {
    install_ide_bridge_extension_in(&default_user_home(), target)
}

pub fn uninstall_ide_bridge_extension_in(
    base_home: &Path,
    target: IdeExtensionTarget,
) -> Result<bool> {
    let dir = extension_dir_in(base_home, target);
    if !dir.exists() {
        return Ok(false);
    }
    std::fs::remove_dir_all(&dir)
        .with_context(|| format!("Failed to remove extension dir {}", dir.display()))?;
    Ok(true)
}

pub fn uninstall_ide_bridge_extension(target: IdeExtensionTarget) -> Result<bool> {
    uninstall_ide_bridge_extension_in(&default_user_home(), target)
}

fn shell_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\"'\"'"))
}

pub fn build_ide_context_snapshot_from_args(args: &[String]) -> IdeContextSnapshot {
    let non_empty = |idx: usize| args.get(idx).filter(|value| !value.is_empty()).cloned();
    let cursor_line = args
        .get(2)
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|line| *line > 0)
        .or(Some(1));
    let updated_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    IdeContextSnapshot {
        editor: "JetBrains IDE".into(),
        workspace: non_empty(0),
        active_file: non_empty(1),
        cursor_line,
        selection_start_line: None,
        selection_end_line: None,
        selection_text: non_empty(3),
        open_files: Vec::new(),
        diagnostics: Vec::new(),
        updated_at,
    }
}

/// Writes the IDE context snapshot from `codex-native --write-ide-context` args.
pub fn write_ide_context_from_args(args: &[String]) -> Result<()> {
    let path = std::env::var_os("CODEX_IDE_CTX_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(default_ide_context_path);
    let snapshot = build_ide_context_snapshot_from_args(args);
    write_ide_context_snapshot(&path, &snapshot)
}

pub fn jetbrains_bridge_script_with_exe(executable: &Path) -> String {
    let ctx_path = default_ide_context_path();
    let escaped_ctx = shell_single_quote(&ctx_path.display().to_string());
    let exe = shell_single_quote(&executable.display().to_string());
    format!(
        "#!/usr/bin/env bash\n# JetBrains External Tool arguments: $ProjectFileDir$ $FilePath$ $LineNumber$ \"$SelectedText$\"\nset -euo pipefail\nCODEX_IDE_CTX_PATH={escaped_ctx}\nexport CODEX_IDE_CTX_PATH\nDEFAULT_CODEX_NATIVE_EXE={exe}\nCODEX_NATIVE_EXE=\"${{CODEX_NATIVE_EXE:-$DEFAULT_CODEX_NATIVE_EXE}}\"\nexec \"$CODEX_NATIVE_EXE\" --write-ide-context \"${{1:-}}\" \"${{2:-}}\" \"${{3:-}}\" \"${{4:-}}\"\n"
    )
}

pub fn jetbrains_bridge_script() -> String {
    let executable = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("codex-native"));
    jetbrains_bridge_script_with_exe(&executable)
}

/// Builds the CLI command and arguments to open `file_path` at an optional 1-based `line` and `column`
/// in the user's preferred external editor (`VS Code`, `Cursor`, `Windsurf`, `Zed`, `JetBrains`, `Sublime`, or OS default).
pub fn build_external_editor_open_command(
    preferred_editor: Option<&str>,
    file_path: &Path,
    line: Option<usize>,
    column: Option<usize>,
) -> (String, Vec<String>) {
    let path_str = file_path.to_string_lossy().into_owned();
    let ln = line.filter(|l| *l > 0);
    let col = column.filter(|c| *c > 0).unwrap_or(1);
    let loc_spec = match ln {
        Some(l) => format!("{path_str}:{l}:{col}"),
        None => path_str.clone(),
    };

    let norm = preferred_editor.unwrap_or("").trim().to_ascii_lowercase();
    match norm.as_str() {
        "cursor" => ("cursor".into(), vec!["--goto".into(), loc_spec]),
        "windsurf" => ("windsurf".into(), vec!["--goto".into(), loc_spec]),
        "zed" => ("zed".into(), vec![loc_spec]),
        "sublime" | "subl" | "sublime text" => ("subl".into(), vec![loc_spec]),
        "jetbrains" | "idea" | "intellij" | "rustrover" | "pycharm" | "webstorm" | "goland"
        | "clion" => {
            let bin = match norm.as_str() {
                "rustrover" => "rustrover",
                "pycharm" => "pycharm",
                "webstorm" => "webstorm",
                "goland" => "goland",
                "clion" => "clion",
                _ => "idea",
            };
            let mut args = Vec::new();
            if let Some(l) = ln {
                args.push("--line".into());
                args.push(l.to_string());
                args.push("--column".into());
                args.push(col.to_string());
            }
            args.push(path_str);
            (bin.into(), args)
        }
        "code" | "vscode" | "vs code" | "visual studio code" => {
            ("code".into(), vec!["--goto".into(), loc_spec])
        }
        _ => {
            // Default to `code --goto` when blank or unrecognized, with OS fallback in `open_file_in_external_editor`.
            ("code".into(), vec!["--goto".into(), loc_spec])
        }
    }
}

/// Launches the user's external editor at `file_path:line:column`, falling back cleanly to the OS file opener
/// (`open` on macOS, `xdg-open` on Linux, `cmd /C start` on Windows) if the editor CLI is not on `PATH`.
pub fn open_file_in_external_editor(
    preferred_editor: Option<&str>,
    file_path: &Path,
    line: Option<usize>,
    column: Option<usize>,
) -> Result<String> {
    let (program, args) =
        build_external_editor_open_command(preferred_editor, file_path, line, column);
    let mut cmd = std::process::Command::new(&program);
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cnx_protocol::process::hide_std_console_window(&mut cmd);
    if cmd.spawn().is_ok() {
        return Ok(format!("{program} {}", args.join(" ")));
    }

    // Fallback: try `cursor --goto`, `zed`, or OS default file launcher.
    for fallback_prog in ["cursor", "zed"] {
        if fallback_prog == program {
            continue;
        }
        let (fb_bin, fb_args) =
            build_external_editor_open_command(Some(fallback_prog), file_path, line, column);
        let mut fb = std::process::Command::new(&fb_bin);
        fb.args(&fb_args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        cnx_protocol::process::hide_std_console_window(&mut fb);
        if fb.spawn().is_ok() {
            return Ok(format!("{fb_bin} {}", fb_args.join(" ")));
        }
    }

    #[cfg(target_os = "macos")]
    let mut os_cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(file_path);
        c
    };
    #[cfg(target_os = "linux")]
    let mut os_cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(file_path);
        c
    };
    #[cfg(target_os = "windows")]
    let mut os_cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]).arg(file_path);
        c
    };
    os_cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cnx_protocol::process::hide_std_console_window(&mut os_cmd);
    os_cmd.spawn().with_context(|| {
        format!(
            "Failed to launch external editor for {}",
            file_path.display()
        )
    })?;
    Ok(format!("os-open {}", file_path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_and_uninstalls_zero_build_vscode_cursor_extensions() {
        let tmp = tempfile::tempdir().unwrap();
        let installed =
            install_ide_bridge_extension_in(tmp.path(), IdeExtensionTarget::VsCode).unwrap();
        assert!(installed.join("package.json").is_file());
        assert!(installed.join("extension.js").is_file());
        let pkg = std::fs::read_to_string(installed.join("package.json")).unwrap();
        let ext = std::fs::read_to_string(installed.join("extension.js")).unwrap();
        assert!(pkg.contains("codexNative.sidebarView"));
        assert!(pkg.contains("codexNative.harnessPath"));
        assert!(ext.contains("codex-harness"));
        assert!(ext.contains("cnx-harness"));
        let expected_primary = match cnx_protocol::types::EngineKind::default() {
            cnx_protocol::types::EngineKind::PiNative => "return 'cnx-harness';",
            cnx_protocol::types::EngineKind::CodexCompatible => "return 'codex-harness';",
        };
        assert!(ext.contains(expected_primary));
        assert!(ext.contains("approval/respond"));
        assert!(ext.contains("review/start"));
        assert!(ext.contains("turn/diff"));

        let statuses = inspect_ide_bridge_extensions_in(tmp.path());
        assert!(statuses
            .iter()
            .any(|s| s.target == IdeExtensionTarget::VsCode && s.installed));
        assert!(statuses
            .iter()
            .any(|s| s.target == IdeExtensionTarget::Cursor && !s.installed));

        assert!(uninstall_ide_bridge_extension_in(tmp.path(), IdeExtensionTarget::VsCode).unwrap());
        assert!(
            !uninstall_ide_bridge_extension_in(tmp.path(), IdeExtensionTarget::VsCode).unwrap()
        );
    }

    #[test]
    fn roundtrips_ide_context_snapshot_and_formats_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ide_context.json");
        let snap = IdeContextSnapshot {
            editor: "VS Code".into(),
            workspace: Some("/repo".into()),
            active_file: Some("src/lib.rs".into()),
            cursor_line: Some(18),
            selection_start_line: Some(16),
            selection_end_line: Some(20),
            selection_text: Some("let x = 1;".into()),
            open_files: vec!["src/lib.rs".into()],
            diagnostics: vec![IdeDiagnostic {
                file: "src/lib.rs".into(),
                line: 18,
                severity: "error".into(),
                message: "unused variable".into(),
            }],
            updated_at: 123,
        };
        write_ide_context_snapshot(&path, &snap).unwrap();
        let read_back = read_ide_context_snapshot(&path).unwrap();
        assert_eq!(read_back, snap);
        let prompt = format_ide_context_prompt(&read_back, Path::new("/repo")).unwrap();
        assert!(prompt.contains("src/lib.rs:18"));
        assert!(prompt.contains("let x = 1;"));
        assert!(prompt.contains("unused variable"));
    }
    #[test]
    fn jetbrains_bridge_script_uses_rust_cli_not_python() {
        let script = jetbrains_bridge_script_with_exe(Path::new(
            "/Applications/Codex Native.app/Contents/MacOS/codex-native",
        ));
        assert!(script.contains("--write-ide-context"));
        assert!(!script.contains("python"));
        assert!(script.contains("CODEX_NATIVE_EXE"));
        assert!(script.contains(
            "DEFAULT_CODEX_NATIVE_EXE='/Applications/Codex Native.app/Contents/MacOS/codex-native'"
        ));
    }

    #[test]
    fn ide_context_args_build_expected_snapshot() {
        let args = vec![
            "/tmp/ws".to_string(),
            "/tmp/ws/main.py".to_string(),
            "42".to_string(),
            "print(1)".to_string(),
        ];
        let snapshot = build_ide_context_snapshot_from_args(&args);
        assert_eq!(snapshot.editor, "JetBrains IDE");
        assert_eq!(snapshot.workspace.as_deref(), Some("/tmp/ws"));
        assert_eq!(snapshot.active_file.as_deref(), Some("/tmp/ws/main.py"));
        assert_eq!(snapshot.cursor_line, Some(42));
        assert_eq!(snapshot.selection_text.as_deref(), Some("print(1)"));
        assert!(snapshot.updated_at > 0);
    }

    #[test]
    fn external_editor_open_command_formats_exact_file_line_column() {
        let p = Path::new("/repo/src/lib.rs");
        let (bin, args) = build_external_editor_open_command(Some("VS Code"), p, Some(42), Some(8));
        assert_eq!(bin, "code");
        assert_eq!(args, vec!["--goto", "/repo/src/lib.rs:42:8"]);

        let (c_bin, c_args) = build_external_editor_open_command(Some("Cursor"), p, Some(15), None);
        assert_eq!(c_bin, "cursor");
        assert_eq!(c_args, vec!["--goto", "/repo/src/lib.rs:15:1"]);

        let (z_bin, z_args) = build_external_editor_open_command(Some("Zed"), p, Some(9), Some(3));
        assert_eq!(z_bin, "zed");
        assert_eq!(z_args, vec!["/repo/src/lib.rs:9:3"]);

        let (jb_bin, jb_args) =
            build_external_editor_open_command(Some("RustRover"), p, Some(77), Some(2));
        assert_eq!(jb_bin, "rustrover");
        assert_eq!(
            jb_args,
            vec!["--line", "77", "--column", "2", "/repo/src/lib.rs"]
        );
    }
}
