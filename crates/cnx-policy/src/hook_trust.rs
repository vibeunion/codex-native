//! Per-hook SHA-256 content-hash trust primitives, `PreToolUse` `updatedInput` rewriting,
//! oversized hook output spilling (`additionalContextLimit`), and 8-slot async background
//! hook semaphore matching the official Codex Hooks specification.
//! Strictly leaf-level inside `cnx-policy` (0 SCC cycles).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tokio::sync::Semaphore;

/// Default approximate token cap (~2,500 tokens ≈ 10,000 chars) before hook
/// `additionalContext` is spilled to `<temp_dir>/hook_outputs/<session>/<id>.txt`.
pub const DEFAULT_HOOK_ADDITIONAL_CONTEXT_TOKEN_LIMIT: usize = 2500;

/// Maximum concurrent `"async": true` background hooks per process/session.
pub const MAX_CONCURRENT_ASYNC_HOOKS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HookSourceKind {
    Managed,
    #[default]
    User,
    Workspace,
    Plugin,
}

impl HookSourceKind {
    pub const fn requires_hash_trust(self) -> bool {
        matches!(self, Self::Workspace | Self::Plugin)
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Managed => "系统托管策略 (Managed)",
            Self::User => "用户全局配置 (User)",
            Self::Workspace => "项目工作区 (.codex/hooks.json)",
            Self::Plugin => "扩展插件 (Plugin)",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Managed => "Managed Policy",
            Self::User => "User Global",
            Self::Workspace => "Workspace (.codex/hooks.json)",
            Self::Plugin => "Plugin",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HookTrustStatus {
    ManagedTrusted,
    Trusted {
        hash: String,
    },
    NeedsReview {
        current_hash: String,
        previous_hash: Option<String>,
    },
    BlockedByManagedOnlyPolicy,
}

impl HookTrustStatus {
    pub fn can_execute(&self) -> bool {
        matches!(self, Self::ManagedTrusted | Self::Trusted { .. })
    }
}

#[derive(Debug, Clone, Default)]
pub struct HookExecutionPolicy {
    pub enforce_non_managed_trust: bool,
    pub allow_managed_hooks_only: bool,
    pub trusted_hook_hashes: BTreeMap<String, String>,
    pub session_id: String,
}

/// Pure-Rust FIPS 180-4 SHA-256 implementation (zero external crate dependencies).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (acc, val) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *acc = acc.wrapping_add(val);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

fn split_shell_command_tokens(command: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if ch == '\\' {
                    if let Some(&next) = chars.peek() {
                        if next == '"' || next == '\\' {
                            cur.push(next);
                            chars.next();
                            continue;
                        }
                    }
                    cur.push(ch);
                } else {
                    cur.push(ch);
                }
            }
            Some(_) => unreachable!(),
            None => {
                if ch == '\'' || ch == '"' {
                    quote = Some(ch);
                } else if ch.is_whitespace() || ch == ';' {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(ch);
                }
            }
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

pub(crate) fn referenced_script_digest(command: &str, roots: &[&Path]) -> Option<String> {
    for raw_tok in split_shell_command_tokens(command) {
        let cleaned = raw_tok
            .trim_matches(|c| c == '"' || c == '\'' || c == ';')
            .replace("$(git rev-parse --show-toplevel)/", "")
            .replace("${CODEX_PLUGIN_ROOT}/", "")
            .replace("${CLAUDE_PLUGIN_ROOT}/", "")
            .replace("${PLUGIN_ROOT}/", "");
        if cleaned.is_empty() || cleaned.starts_with('-') {
            continue;
        }
        let norm = cleaned.replace('\\', "/");
        let looks_like_script = norm.contains(".codex/hooks/")
            || norm.contains("hooks/")
            || norm.contains("scripts/")
            || norm.ends_with(".sh")
            || norm.ends_with(".py")
            || norm.ends_with(".js")
            || norm.ends_with(".cmd")
            || norm.ends_with(".bat")
            || norm.ends_with(".ps1");
        if !looks_like_script {
            continue;
        }
        for root in roots {
            let candidate = if Path::new(&cleaned).is_absolute() {
                PathBuf::from(&cleaned)
            } else {
                root.join(&cleaned)
            };
            let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
                continue;
            };
            if meta.file_type().is_symlink()
                || !meta.file_type().is_file()
                || meta.len() > 256 * 1024
            {
                continue;
            }
            if let Ok(bytes) = std::fs::read(&candidate) {
                return Some(sha256_hex(&bytes));
            }
        }
    }
    None
}

/// Applies a `PreToolUse` `updatedInput` rewrite to a copy of the tool execution
/// arguments without mutating the model-visible `ToolCall` arguments (`#66517`).
pub fn apply_hook_updated_input(
    tool_name: &str,
    original_args: &serde_json::Value,
    updated_input: &serde_json::Value,
) -> Option<serde_json::Value> {
    let lower = tool_name.trim().to_ascii_lowercase();
    let is_shell_or_patch = matches!(
        lower.as_str(),
        "bash" | "exec_command" | "shell" | "apply_patch"
    );
    if is_shell_or_patch {
        let new_cmd = updated_input
            .as_str()
            .or_else(|| updated_input.get("command").and_then(|v| v.as_str()))
            .or_else(|| updated_input.get("patch").and_then(|v| v.as_str()))?;
        let mut cloned = if original_args.is_object() {
            original_args.clone()
        } else {
            serde_json::json!({})
        };
        if let Some(obj) = cloned.as_object_mut() {
            if lower == "apply_patch" && obj.contains_key("patch") && !obj.contains_key("command") {
                obj.insert("patch".into(), serde_json::Value::String(new_cmd.into()));
            } else {
                obj.insert("command".into(), serde_json::Value::String(new_cmd.into()));
            }
        }
        return Some(cloned);
    }
    if updated_input.is_object() {
        return Some(updated_input.clone());
    }
    None
}

fn sanitize_path_component(raw: &str) -> String {
    let out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if out.is_empty() {
        "default".into()
    } else {
        out
    }
}

/// Spills oversized hook `additionalContext` (> `limit_tokens`, default 2,500 tokens)
/// to `<temp_dir>/hook_outputs/<session_id>/<hook_id>-<ts>.txt` and returns a compact
/// head-and-tail preview pointing to the spilled file.
pub fn spill_large_hook_context(
    session_id: &str,
    hook_id: &str,
    text: &str,
    limit_tokens: Option<usize>,
) -> String {
    let token_limit = limit_tokens.unwrap_or(DEFAULT_HOOK_ADDITIONAL_CONTEXT_TOKEN_LIMIT);
    if token_limit == 0 {
        return text.to_string();
    }
    let char_budget = token_limit.saturating_mul(4);
    let total_chars = text.chars().count();
    if total_chars <= char_budget {
        return text.to_string();
    }

    let ts = cnx_protocol::unix_timestamp_now();
    let dir = std::env::temp_dir()
        .join("hook_outputs")
        .join(sanitize_path_component(session_id));
    let filename = format!("{}-{ts}.txt", sanitize_path_component(hook_id));
    let full_path = dir.join(filename);
    let saved_note = if std::fs::create_dir_all(&dir).is_ok()
        && std::fs::write(&full_path, text.as_bytes()).is_ok()
    {
        format!("Full output spilled to: {}", full_path.display())
    } else {
        "Full output exceeded context cap (disk spill unavailable)".to_string()
    };

    let half = (char_budget / 2).max(120);
    let head: String = text.chars().take(half).collect();
    let tail: String = text
        .chars()
        .rev()
        .take(half)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!(
        "{head}\n\n[... {} chars omitted (~{} tokens > limit {token_limit}); {saved_note} ...]\n\n{tail}",
        total_chars.saturating_sub(half * 2),
        total_chars / 4
    )
}

static ASYNC_HOOK_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

pub fn async_hook_semaphore() -> Arc<Semaphore> {
    Arc::clone(
        ASYNC_HOOK_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_ASYNC_HOOKS))),
    )
}
