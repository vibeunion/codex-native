//! Turn-Selective DLP-Scanned Shareable Session Bundles & Safe Static Preview Site Staging.
//!
//! Covers two collaboration workflows:
//! 1. Selecting specific completed turns of a conversation, scanning & redacting sensitive
//!    tokens/keys/private URLs via `cnx_policy::dlp` + `redact_session_for_sharing`, attaching
//!    an access policy (`ViewOnly` vs `ForkAndContinue`) and expiration timestamp (`expires_at`),
//!    and producing both an importable JSON share bundle and a self-contained HTML share page.
//! 2. Staging a local web prototype / static report directory for shareable preview while
//!    automatically stripping `.env*`, `.git`, key material, and credential files.

use super::export::{export_session_html, redact_secrets_in_text, redact_session_for_sharing};
use anyhow::{bail, Context, Result};
use cnx_policy::dlp::{redact_outbound_text, DlpConfig};
use cnx_protocol::{unix_timestamp_now, Role, Session};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareAccessMode {
    ViewOnly,
    #[default]
    ForkAndContinue,
}

impl ShareAccessMode {
    pub const fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::ViewOnly => ("仅允许浏览", "View Only"),
            Self::ForkAndContinue => ("允许导入并继续对话", "Import & Continue"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TurnSelectiveShareBundle {
    pub schema_version: u32,
    pub share_id: String,
    pub access_mode: ShareAccessMode,
    pub created_at: u64,
    #[serde(default)]
    pub expires_at: Option<u64>,
    pub dlp_redactions_applied: usize,
    pub dlp_matched_rules: Vec<String>,
    pub session: Session,
}

#[derive(Clone, Debug)]
pub struct SharePreflightReport {
    pub share_id: String,
    pub total_turns_available: usize,
    pub turns_included: usize,
    pub dlp_redactions_applied: usize,
    pub dlp_matched_rules: Vec<String>,
    pub expires_at: Option<u64>,
    pub bundle_json: String,
    pub standalone_html: String,
}

/// Splits `session.messages` into user-anchored turn ranges `(start_idx, end_idx_exclusive)`.
pub fn collect_session_turn_ranges(session: &Session) -> Vec<(usize, usize, String)> {
    let mut ranges = Vec::new();
    let mut current_start: Option<usize> = None;
    let mut current_preview = String::new();
    for (idx, msg) in session.messages.iter().enumerate() {
        if msg.role == Role::System {
            continue;
        }
        if msg.role == Role::User {
            if let Some(s) = current_start {
                ranges.push((s, idx, current_preview.clone()));
            }
            current_start = Some(idx);
            current_preview = msg
                .content
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("Turn")
                .trim()
                .chars()
                .take(72)
                .collect();
        } else if current_start.is_none() {
            current_start = Some(idx);
            current_preview = "Initial output".into();
        }
    }
    if let Some(s) = current_start {
        ranges.push((s, session.messages.len(), current_preview));
    }
    ranges
}

/// Builds a DLP-redacted, turn-filtered shareable bundle and standalone HTML preview.
/// If `selected_turn_indices` is empty, all completed turns are included.
pub fn build_turn_selective_share_bundle(
    session: &Session,
    selected_turn_indices: &[usize],
    access_mode: ShareAccessMode,
    ttl_hours: Option<u64>,
    custom_dlp_patterns: &[String],
) -> Result<SharePreflightReport> {
    let ranges = collect_session_turn_ranges(session);
    let mut filtered = Session::new(
        format!("shared-{}", session.id),
        if session.title.trim().is_empty() {
            "Shared Conversation"
        } else {
            session.title.as_str()
        },
    );
    filtered.model = session.model.clone();

    let include_all = selected_turn_indices.is_empty();
    let mut turns_included = 0usize;
    for (turn_idx, (start, end, _)) in ranges.iter().enumerate() {
        if include_all || selected_turn_indices.contains(&turn_idx) {
            turns_included += 1;
            for msg in &session.messages[*start..*end] {
                filtered.messages.push(msg.clone());
            }
        }
    }
    if filtered.messages.is_empty() && !session.messages.is_empty() {
        for msg in session.messages.iter().filter(|m| m.role != Role::System) {
            filtered.messages.push(msg.clone());
        }
        turns_included = ranges.len().max(1);
    }

    let dlp_cfg = DlpConfig {
        enabled: true,
        custom_patterns: custom_dlp_patterns.to_vec(),
    };
    let mut redaction_count = 0usize;
    let mut matched_rules: Vec<String> = Vec::new();

    for msg in &mut filtered.messages {
        let (clean, rep) = redact_outbound_text(&msg.content, &dlp_cfg);
        if rep.count > 0 {
            redaction_count += rep.count;
            for r in rep.categories {
                if !matched_rules.contains(&r) {
                    matched_rules.push(r);
                }
            }
        }
        let (clean2, extra) = redact_secrets_in_text(&clean);
        redaction_count += extra;
        msg.content = clean2;

        if let Some(reason) = msg.reasoning.as_mut() {
            let (clean_r, rep_r) = redact_outbound_text(reason, &dlp_cfg);
            redaction_count += rep_r.count;
            for r in rep_r.categories {
                if !matched_rules.contains(&r) {
                    matched_rules.push(r);
                }
            }
            let (clean_r2, extra_r) = redact_secrets_in_text(&clean_r);
            redaction_count += extra_r;
            *reason = clean_r2;
        }
        if let Some(tr) = msg.tool_result.as_mut() {
            let (clean_o, rep_o) = redact_outbound_text(&tr.output, &dlp_cfg);
            redaction_count += rep_o.count;
            for r in rep_o.categories {
                if !matched_rules.contains(&r) {
                    matched_rules.push(r);
                }
            }
            let (clean_o2, extra_o) = redact_secrets_in_text(&clean_o);
            redaction_count += extra_o;
            tr.output = clean_o2;
        }
    }
    let (scrubbed_session, extra_sess) = redact_session_for_sharing(&filtered);
    redaction_count += extra_sess;

    let now = unix_timestamp_now();
    let expires_at = ttl_hours
        .filter(|h| *h > 0)
        .map(|h| now.saturating_add(h * 3600));
    let share_id = format!("shr-{now:x}-{turns_included}");
    let bundle = TurnSelectiveShareBundle {
        schema_version: 1,
        share_id: share_id.clone(),
        access_mode,
        created_at: now,
        expires_at,
        dlp_redactions_applied: redaction_count,
        dlp_matched_rules: matched_rules.clone(),
        session: scrubbed_session.clone(),
    };
    let bundle_json = serde_json::to_string_pretty(&bundle)?;
    let standalone_html = export_session_html(&scrubbed_session);

    Ok(SharePreflightReport {
        share_id,
        total_turns_available: ranges.len(),
        turns_included,
        dlp_redactions_applied: redaction_count,
        dlp_matched_rules: matched_rules,
        expires_at,
        bundle_json,
        standalone_html,
    })
}

/// Imports a `TurnSelectiveShareBundle` JSON string for Fork & Continue, enforcing both
/// expiration (`expires_at`) and `ShareAccessMode::ForkAndContinue`.
pub fn import_shared_session_bundle(raw_json: &str, now_override: Option<u64>) -> Result<Session> {
    let bundle: TurnSelectiveShareBundle =
        serde_json::from_str(raw_json).context("Invalid shared conversation bundle JSON")?;
    anyhow::ensure!(
        bundle.schema_version == 1,
        "Unsupported share bundle schema version {}",
        bundle.schema_version
    );
    let now = now_override.unwrap_or_else(unix_timestamp_now);
    if let Some(exp) = bundle.expires_at {
        if now > exp {
            bail!("This shared conversation bundle has expired and can no longer be imported.");
        }
    }
    if bundle.access_mode == ShareAccessMode::ViewOnly {
        bail!("This shared conversation was published as View-Only and blocks Fork & Continue import.");
    }
    let mut forked = bundle.session;
    forked.id = format!("forked-{}", now);
    if !forked.title.contains("(Forked)") && !forked.title.contains("（分叉）") {
        forked.title = format!("{} (Forked)", forked.title.trim());
    }
    Ok(forked)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedStaticPreviewSite {
    pub staging_dir: PathBuf,
    pub entry_html_rel: String,
    pub files_copied: usize,
    pub skipped_sensitive_files: Vec<String>,
    pub total_bytes: u64,
}

fn is_sensitive_preview_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".env"
        || (lower.starts_with(".env.") && lower != ".env.example")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
        || lower == "id_rsa"
        || lower == "id_ed25519"
        || lower == "credentials.json"
        || lower == "auth.json"
}

/// Packages a clean static web preview bundle from `workspace_dir` (checking common build roots
/// `dist/`, `build/`, `out/`, `public/`, or root `index.html`) into `staging_root`, strictly
/// excluding `.env*`, `.git`, private keys, and oversized artifacts (> 25 MiB).
pub fn stage_static_preview_site(
    workspace_dir: &Path,
    staging_root: &Path,
) -> Result<StagedStaticPreviewSite> {
    let candidate_roots = ["dist", "out", "build", "public", "."];
    let source_root = candidate_roots
        .iter()
        .map(|rel| {
            if *rel == "." {
                workspace_dir.to_path_buf()
            } else {
                workspace_dir.join(rel)
            }
        })
        .find(|dir| dir.join("index.html").is_file())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "No static `index.html` entrypoint found in workspace or dist/out/build/public"
            )
        })?;

    std::fs::create_dir_all(staging_root)?;
    let mut files_copied = 0usize;
    let mut skipped_sensitive = Vec::new();
    let mut total_bytes = 0u64;

    copy_static_site_recursive(
        &source_root,
        &source_root,
        staging_root,
        0,
        &mut files_copied,
        &mut skipped_sensitive,
        &mut total_bytes,
    )?;

    Ok(StagedStaticPreviewSite {
        staging_dir: staging_root.to_path_buf(),
        entry_html_rel: "index.html".into(),
        files_copied,
        skipped_sensitive_files: skipped_sensitive,
        total_bytes,
    })
}

fn copy_static_site_recursive(
    base: &Path,
    cur: &Path,
    dst_root: &Path,
    depth: usize,
    files_copied: &mut usize,
    skipped_sensitive: &mut Vec<String>,
    total_bytes: &mut u64,
) -> Result<()> {
    const MAX_SITE_BYTES: u64 = 50 * 1024 * 1024;
    const MAX_SINGLE_FILE: u64 = 15 * 1024 * 1024;
    if depth > 6 {
        return Ok(());
    }
    for entry in std::fs::read_dir(cur)?.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            ".git" | ".codex" | "node_modules" | "target" | ".venv" | "venv"
        ) {
            continue;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if is_sensitive_preview_filename(&name_str) {
            skipped_sensitive.push(rel);
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let dst = dst_root.join(&name);
        if meta.is_dir() {
            std::fs::create_dir_all(&dst)?;
            copy_static_site_recursive(
                base,
                &path,
                &dst,
                depth + 1,
                files_copied,
                skipped_sensitive,
                total_bytes,
            )?;
        } else if meta.is_file() && meta.len() <= MAX_SINGLE_FILE {
            if total_bytes.saturating_add(meta.len()) > MAX_SITE_BYTES {
                bail!("Static site preview bundle exceeds 50 MiB safety budget");
            }
            std::fs::copy(&path, &dst)?;
            *files_copied += 1;
            *total_bytes += meta.len();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cnx_protocol::Message;

    #[test]
    fn turn_selective_share_redacts_secrets_and_enforces_expiry_and_access_mode() {
        let mut sess = Session::new("s-share", "Auth Pipeline Refactor");
        sess.messages.push(Message::user(
            "Turn 0: check key sk-proj-ABCDEFGHIJKLMNOPQRSTUV123456",
        ));
        sess.messages
            .push(Message::assistant("Rotated key safely."));
        sess.messages
            .push(Message::user("Turn 1: verify public healthcheck"));
        sess.messages
            .push(Message::assistant("Healthcheck 200 OK."));

        // Select only Turn 0; verify secret is redacted and Turn 1 is omitted.
        let report = build_turn_selective_share_bundle(
            &sess,
            &[0],
            ShareAccessMode::ForkAndContinue,
            Some(24),
            &[],
        )
        .unwrap();
        assert_eq!(report.total_turns_available, 2);
        assert_eq!(report.turns_included, 1);
        assert!(report.dlp_redactions_applied >= 1);
        assert!(!report.bundle_json.contains("ABCDEFGHIJKLMNOPQRSTUV123456"));
        assert!(!report
            .bundle_json
            .contains("Turn 1: verify public healthcheck"));

        let imported = import_shared_session_bundle(&report.bundle_json, None).unwrap();
        assert!(imported.title.contains("(Forked)"));
        assert_eq!(imported.messages.len(), 2);

        // Expired timestamp blocks import.
        let future_expired = report.expires_at.unwrap() + 10;
        assert!(import_shared_session_bundle(&report.bundle_json, Some(future_expired)).is_err());

        // View-Only mode blocks Fork & Continue import.
        let view_only =
            build_turn_selective_share_bundle(&sess, &[], ShareAccessMode::ViewOnly, None, &[])
                .unwrap();
        assert!(import_shared_session_bundle(&view_only.bundle_json, None).is_err());
    }

    #[test]
    fn static_preview_staging_strips_dotenv_and_keys() {
        let ws = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir().unwrap();
        std::fs::write(ws.path().join("index.html"), "<!doctype html><h1>App</h1>").unwrap();
        std::fs::write(ws.path().join("app.js"), "console.log('ready');").unwrap();
        std::fs::write(ws.path().join(".env"), "DB_PASSWORD=topsecret").unwrap();
        std::fs::write(ws.path().join("server.key"), "PRIVATE KEY").unwrap();

        let res = stage_static_preview_site(ws.path(), stage.path()).unwrap();
        assert_eq!(res.files_copied, 2);
        assert!(stage.path().join("index.html").is_file());
        assert!(!stage.path().join(".env").exists());
        assert!(!stage.path().join("server.key").exists());
        assert_eq!(res.skipped_sensitive_files.len(), 2);
    }
}
