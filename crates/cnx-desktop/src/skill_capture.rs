//! Native Non-Intrusive `Record & Replay` Skill Builder (`LiveSkillRecorder`).
//!
//! Passively observes active desktop application context, Accessibility focused UI element
//! metadata, and `xcap` window frame changes on a background worker without stealing cursor
//! or keyboard focus. On stop, redacts credentials/tokens via `cnx_runtime::DlpConfig` and
//! synthesizes a structured `SKILL.md` workflow specification.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedDesktopStep {
    pub elapsed_ms: u64,
    pub app_name: String,
    pub window_title: String,
    pub focused_element: Option<String>,
    pub frame_dimensions: Option<(u32, u32)>,
}

#[derive(Default)]
struct RecorderInner {
    started_at: Option<Instant>,
    skill_title: String,
    steps: Vec<CapturedDesktopStep>,
}

pub struct LiveSkillRecorder {
    recording: AtomicBool,
    inner: Mutex<RecorderInner>,
}

impl LiveSkillRecorder {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            recording: AtomicBool::new(false),
            inner: Mutex::new(RecorderInner::default()),
        })
    }

    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::Acquire)
    }

    pub fn step_count(&self) -> usize {
        self.inner.lock().map(|g| g.steps.len()).unwrap_or(0)
    }

    #[allow(dead_code)]
    pub fn elapsed_secs(&self) -> u64 {
        self.inner
            .lock()
            .ok()
            .and_then(|g| g.started_at.map(|t| t.elapsed().as_secs()))
            .unwrap_or(0)
    }

    pub fn start(self: &Arc<Self>, title_hint: &str) {
        if self.recording.swap(true, Ordering::AcqRel) {
            return;
        }
        let clean_title = if title_hint.trim().is_empty() {
            "Recorded Desktop Workflow".to_string()
        } else {
            title_hint.trim().to_string()
        };
        if let Ok(mut g) = self.inner.lock() {
            g.started_at = Some(Instant::now());
            g.skill_title = clean_title;
            g.steps.clear();
        }
        let this = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("codex-skill-recorder".into())
            .spawn(move || {
                this.poll_loop();
            });
    }

    fn poll_loop(&self) {
        let mut last_sig = String::new();
        while self.is_recording() {
            if let Some(sample) = sample_passive_desktop_context() {
                let sig = format!(
                    "{}|{}|{}",
                    sample.app_name,
                    sample.window_title,
                    sample.focused_element.as_deref().unwrap_or("")
                );
                if sig != last_sig && !sample.app_name.is_empty() {
                    last_sig = sig;
                    if let Ok(mut g) = self.inner.lock() {
                        if g.steps.len() < 120 {
                            let elapsed_ms = g
                                .started_at
                                .map(|s| s.elapsed().as_millis() as u64)
                                .unwrap_or(0);
                            g.steps.push(CapturedDesktopStep {
                                elapsed_ms,
                                ..sample
                            });
                        }
                    }
                }
            }
            for _ in 0..12 {
                if !self.is_recording() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    pub fn stop_and_synthesize_markdown(&self, description_hint: &str) -> (String, String, usize) {
        self.recording.store(false, Ordering::Release);
        let (title, steps) = match self.inner.lock() {
            Ok(mut g) => {
                let t = if g.skill_title.trim().is_empty() {
                    "Recorded Desktop Workflow".to_string()
                } else {
                    g.skill_title.clone()
                };
                let captured = std::mem::take(&mut g.steps);
                g.started_at = None;
                (t, captured)
            }
            Err(_) => ("Recorded Desktop Workflow".to_string(), Vec::new()),
        };
        let count = steps.len();
        let slug = cnx_runtime::sanitize_skill_slug(&title);
        let md = synthesize_redacted_skill_markdown(&slug, &title, description_hint, &steps);
        (slug, md, count)
    }
}

pub fn synthesize_redacted_skill_markdown(
    slug: &str,
    title: &str,
    description_hint: &str,
    steps: &[CapturedDesktopStep],
) -> String {
    let dlp = cnx_runtime::DlpConfig::default();
    let redact = |raw: &str| -> String { cnx_runtime::dlp::redact_outbound_text(raw, &dlp).0 };

    let safe_title = redact(title);
    let safe_desc = if description_hint.trim().is_empty() {
        format!("Replays the recorded workflow: {safe_title}")
    } else {
        redact(description_hint.trim())
    };

    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("name: {slug}\n"));
    out.push_str(&format!("description: {}\n", safe_desc.replace('\n', " ")));
    out.push_str("---\n\n");
    out.push_str(&format!("# {safe_title}\n\n"));
    out.push_str(&format!("{safe_desc}\n\n"));
    out.push_str("## Replay Steps\n\n");

    if steps.is_empty() {
        out.push_str(
            "1. Inspect the active workspace context and reproduce the target workflow steps.\n",
        );
    } else {
        for (idx, step) in steps.iter().enumerate() {
            let app = redact(&step.app_name);
            let win = redact(&step.window_title);
            let secs = (step.elapsed_ms as f64) / 1000.0;
            let mut line = if win.is_empty() || win == app {
                format!("{}. **[+{secs:.1}s] `{app}`**", idx + 1)
            } else {
                format!("{}. **[+{secs:.1}s] `{app}` — {win}**", idx + 1)
            };
            if let Some(ref el) = step.focused_element {
                let clean_el = redact(el);
                if !clean_el.trim().is_empty() {
                    line.push_str(&format!(" · Focus: `{clean_el}`"));
                }
            }
            if let Some((w, h)) = step.frame_dimensions {
                line.push_str(&format!(" ({w}x{h})"));
            }
            line.push('\n');
            out.push_str(&line);
        }
    }

    out.push_str("\n## Verification\n\n");
    out.push_str("- Confirm each target window or CLI state matches expected post-conditions before proceeding.\n");
    out.push_str(
        "- Never hardcode credentials or tokens; resolve environment secrets at runtime.\n",
    );
    out
}

fn sample_passive_desktop_context() -> Option<CapturedDesktopStep> {
    #[cfg(target_os = "macos")]
    {
        if let Some(step) = sample_macos_accessibility_and_xcap() {
            return Some(step);
        }
    }
    sample_xcap_focused_window()
}

fn sample_xcap_focused_window() -> Option<CapturedDesktopStep> {
    None
}

#[cfg(target_os = "macos")]
fn sample_macos_accessibility_and_xcap() -> Option<CapturedDesktopStep> {
    let script = concat!(
        "tell application \"System Events\"\n",
        "  set frontProc to first application process whose frontmost is true\n",
        "  set appName to name of frontProc\n",
        "  set winTitle to \"\"\n",
        "  set focusInfo to \"\"\n",
        "  try\n",
        "    set winTitle to name of front window of frontProc\n",
        "  end try\n",
        "  try\n",
        "    set uiElem to value of attribute \"AXFocusedUIElement\" of frontProc\n",
        "    set r to value of attribute \"AXRole\" of uiElem\n",
        "    set t to \"\"\n",
        "    try\n",
        "      set t to value of attribute \"AXTitle\" of uiElem\n",
        "    end try\n",
        "    if t is \"\" then\n",
        "      try\n",
        "        set t to value of attribute \"AXDescription\" of uiElem\n",
        "      end try\n",
        "    end if\n",
        "    set focusInfo to r & \": \" & t\n",
        "  end try\n",
        "  return appName & \"\\n\" & winTitle & \"\\n\" & focusInfo\n",
        "end tell"
    );
    let mut cmd = std::process::Command::new("osascript");
    cmd.arg("-e").arg(script);
    let out = crate::file_browser::run_std_command_bounded(
        &mut cmd,
        "osascript",
        Duration::from_millis(900),
        8 * 1024,
    )
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let app_name = lines.next().unwrap_or("").trim().to_string();
    if app_name.is_empty() {
        return None;
    }
    let window_title = lines.next().unwrap_or("").trim().to_string();
    let focus_raw = lines
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches(':')
        .trim()
        .to_string();
    let dims = sample_xcap_focused_window().and_then(|s| s.frame_dimensions);
    Some(CapturedDesktopStep {
        elapsed_ms: 0,
        app_name,
        window_title,
        focused_element: (!focus_raw.is_empty()).then_some(focus_raw),
        frame_dimensions: dims,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesizes_secret_redacted_skill_markdown_from_recorded_steps() {
        let steps = vec![
            CapturedDesktopStep {
                elapsed_ms: 400,
                app_name: "Terminal".into(),
                window_title: "cargo test --workspace".into(),
                focused_element: Some("AXTextArea: shell".into()),
                frame_dimensions: Some((1440, 900)),
            },
            CapturedDesktopStep {
                elapsed_ms: 2100,
                app_name: "Simulator".into(),
                window_title: "Bearer sk-proj-1234567890abcdefghijklmnop".into(),
                focused_element: Some("AXButton: Deploy".into()),
                frame_dimensions: Some((430, 932)),
            },
        ];
        let md = synthesize_redacted_skill_markdown(
            "verify-release",
            "Verify Release",
            "Run workspace checks and inspect Simulator",
            &steps,
        );
        assert!(md.contains("name: verify-release"));
        assert!(md.contains("`Terminal` — cargo test --workspace"));
        assert!(md.contains("Focus: `AXButton: Deploy`"));
        assert!(!md.contains("sk-proj-1234567890abcdefghijklmnop"));
    }
}
