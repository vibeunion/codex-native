//! Discovery and import of Codex scheduled automations (`~/.codex/automations/*/automation.toml`).

use cnx_providers::codex_config::default_codex_dir;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_AUTOMATION_MEMORY_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredCodexAutomation {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub status: String,
    pub enabled: bool,
    pub rrule: String,
    pub cwds: Vec<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub memory_markdown: Option<String>,
    /// `"interval"` | `"daily"` | `"weekly"` | `"cron"`
    pub schedule_kind: String,
    pub interval_minutes: u32,
    pub cron_expr: String,
    pub source_path: PathBuf,
}

pub fn parse_rrule_to_schedule(rrule: &str) -> (String, u32, String) {
    let mut parts: HashMap<String, String> = HashMap::new();
    for seg in rrule.split(';') {
        if let Some((k, v)) = seg.split_once('=') {
            parts.insert(k.trim().to_ascii_uppercase(), v.trim().to_ascii_uppercase());
        }
    }

    let freq = parts.get("FREQ").map(String::as_str).unwrap_or("HOURLY");
    let interval = parts
        .get("INTERVAL")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(1);
    let byminute = parts
        .get("BYMINUTE")
        .and_then(|s| s.split(',').next())
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n < 60)
        .unwrap_or(0);
    let byhour = parts
        .get("BYHOUR")
        .and_then(|s| s.split(',').next())
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n < 24)
        .unwrap_or(9);

    match freq {
        "MINUTELY" => (
            "interval".into(),
            interval.max(1),
            format!("*/{interval} * * * *"),
        ),
        "HOURLY" => (
            "interval".into(),
            interval.saturating_mul(60).max(1),
            if interval <= 1 {
                format!("{byminute} * * * *")
            } else {
                format!("{byminute} */{interval} * * *")
            },
        ),
        "DAILY" => {
            if interval == 1 {
                ("daily".into(), 1440, format!("{byminute} {byhour} * * *"))
            } else {
                (
                    "cron".into(),
                    interval.saturating_mul(1440),
                    format!("{byminute} {byhour} */{interval} * *"),
                )
            }
        }
        "WEEKLY" => {
            let dow = parts
                .get("BYDAY")
                .map(|raw| {
                    let mapped: Vec<&str> = raw
                        .split(',')
                        .filter_map(|d| match d.trim() {
                            "SU" => Some("0"),
                            "MO" => Some("1"),
                            "TU" => Some("2"),
                            "WE" => Some("3"),
                            "TH" => Some("4"),
                            "FR" => Some("5"),
                            "SA" => Some("6"),
                            _ => None,
                        })
                        .collect();
                    if mapped.is_empty() {
                        "1".to_string()
                    } else {
                        mapped.join(",")
                    }
                })
                .unwrap_or_else(|| "1".to_string());
            (
                "weekly".into(),
                10080,
                format!("{byminute} {byhour} * * {dow}"),
            )
        }
        _ => ("interval".into(), 60, "0 * * * *".into()),
    }
}

pub fn discover_codex_automations(codex_home: &Path) -> Vec<DiscoveredCodexAutomation> {
    let dir = codex_home.join("automations");
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut subdirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();

    let mut out = Vec::new();
    for subdir in subdirs {
        let toml_path = subdir.join("automation.toml");
        let Ok(raw) = fs::read_to_string(&toml_path) else {
            continue;
        };
        let Ok(doc) = toml::from_str::<toml::Value>(&raw) else {
            continue;
        };
        let folder_id = subdir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("automation")
            .to_string();
        let id = doc
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&folder_id)
            .to_string();
        let name = doc
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&id)
            .to_string();
        let prompt = doc
            .get("prompt")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if prompt.is_empty() {
            continue;
        }
        let status = doc
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("PAUSED")
            .trim()
            .to_string();
        let enabled =
            status.eq_ignore_ascii_case("ACTIVE") || status.eq_ignore_ascii_case("ENABLED");
        let rrule = doc
            .get("rrule")
            .and_then(|v| v.as_str())
            .unwrap_or("FREQ=HOURLY;INTERVAL=1")
            .trim()
            .to_string();
        let cwds = doc
            .get("cwds")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let model = doc
            .get("model")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let reasoning_effort = doc
            .get("reasoning_effort")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let memory_markdown = fs::read_to_string(subdir.join("memory.md"))
            .ok()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .map(|m| {
                if m.len() <= MAX_AUTOMATION_MEMORY_BYTES {
                    m
                } else {
                    let mut end = MAX_AUTOMATION_MEMORY_BYTES;
                    while end > 0 && !m.is_char_boundary(end) {
                        end -= 1;
                    }
                    format!("{}\n… [truncated]", m[..end].trim_end())
                }
            });

        let (schedule_kind, interval_minutes, cron_expr) = parse_rrule_to_schedule(&rrule);
        out.push(DiscoveredCodexAutomation {
            id,
            name,
            prompt,
            status,
            enabled,
            rrule,
            cwds,
            model,
            reasoning_effort,
            memory_markdown,
            schedule_kind,
            interval_minutes,
            cron_expr,
            source_path: toml_path,
        });
    }

    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn discover_default_codex_automations() -> Vec<DiscoveredCodexAutomation> {
    let Some(dir) = default_codex_dir() else {
        return Vec::new();
    };
    discover_codex_automations(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rrules_and_discovers_codex_automations() {
        assert_eq!(
            parse_rrule_to_schedule("FREQ=HOURLY;INTERVAL=6"),
            ("interval".into(), 360, "0 */6 * * *".into())
        );
        assert_eq!(
            parse_rrule_to_schedule("FREQ=DAILY;BYHOUR=8;BYMINUTE=30"),
            ("daily".into(), 1440, "30 8 * * *".into())
        );
        assert_eq!(
            parse_rrule_to_schedule("FREQ=WEEKLY;BYDAY=MO,FR;BYHOUR=10;BYMINUTE=15"),
            ("weekly".into(), 10080, "15 10 * * 1,5".into())
        );

        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().join("automations/nightly-check");
        fs::create_dir_all(&job_dir).unwrap();
        fs::write(
            job_dir.join("automation.toml"),
            r#"
version = 1
id = "nightly-check"
name = "Nightly Check"
prompt = "Run cargo test and summarize."
status = "ACTIVE"
rrule = "FREQ=HOURLY;INTERVAL=6"
model = "gpt-5.4"
reasoning_effort = "high"
cwds = ["/tmp/repo"]
"#,
        )
        .unwrap();
        fs::write(job_dir.join("memory.md"), "Last run passed.").unwrap();

        let jobs = discover_codex_automations(dir.path());
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].id, "nightly-check");
        assert!(jobs[0].enabled);
        assert_eq!(jobs[0].interval_minutes, 360);
        assert_eq!(jobs[0].memory_markdown.as_deref(), Some("Last run passed."));
    }
}
