//! Pure leaf model for session-isolated interactive generative UI widget state,
//! parameter tweak controls, and selection-to-composer structured quote chips.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Total combined UTF-8 byte budget per widget across `model_content` + `private_content`.
pub const MAX_WIDGET_STATE_TOTAL_BYTES: usize = 16 * 1024;

fn truncate_utf8_at(raw: &str, max_bytes: usize) -> String {
    if raw.len() <= max_bytes {
        return raw.to_string();
    }
    let mut cut = max_bytes;
    while cut > 0 && !raw.is_char_boundary(cut) {
        cut -= 1;
    }
    raw[..cut].to_string()
}

/// Enforces the 16 KiB combined cap across `model_content` and `private_content`,
/// prioritizing `model_content` up to 12 KiB when both exceed the budget.
pub fn bound_widget_state_pair(model_raw: &str, private_raw: &str) -> (String, String) {
    if model_raw.len().saturating_add(private_raw.len()) <= MAX_WIDGET_STATE_TOTAL_BYTES {
        return (model_raw.to_string(), private_raw.to_string());
    }
    let model_budget = if private_raw.is_empty() {
        MAX_WIDGET_STATE_TOTAL_BYTES
    } else {
        (MAX_WIDGET_STATE_TOTAL_BYTES * 3) / 4
    };
    let bounded_model = truncate_utf8_at(model_raw, model_budget);
    let remaining = MAX_WIDGET_STATE_TOTAL_BYTES.saturating_sub(bounded_model.len());
    let bounded_private = truncate_utf8_at(private_raw, remaining);
    (bounded_model, bounded_private)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TweakControlKind {
    Slider {
        min: f32,
        max: f32,
        #[serde(default = "default_slider_step")]
        step: f32,
        default_value: f32,
        #[serde(default)]
        unit: Option<String>,
    },
    Switch {
        default_value: bool,
    },
    Select {
        options: Vec<String>,
        default_value: String,
    },
}

fn default_slider_step() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TweakControlSpec {
    pub key: String,
    pub label: String,
    #[serde(flatten)]
    pub kind: TweakControlKind,
}

impl TweakControlSpec {
    pub fn default_value_string(&self) -> String {
        match &self.kind {
            TweakControlKind::Slider {
                min,
                max,
                default_value,
                ..
            } => format_slider_number(default_value.clamp(*min, *max)),
            TweakControlKind::Switch { default_value } => {
                if *default_value { "true" } else { "false" }.to_string()
            }
            TweakControlKind::Select {
                options,
                default_value,
            } => {
                if !default_value.is_empty() {
                    default_value.clone()
                } else {
                    options.first().cloned().unwrap_or_default()
                }
            }
        }
    }

    pub fn step_slider_value(&self, current: Option<&str>, delta_steps: i32) -> String {
        let TweakControlKind::Slider {
            min,
            max,
            step,
            default_value,
            ..
        } = &self.kind
        else {
            return self.default_value_string();
        };
        let lo = min.min(*max);
        let hi = max.max(*min);
        let eff_step = if *step > 0.0 && step.is_finite() {
            *step
        } else {
            1.0
        };
        let cur = current
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(*default_value);
        let next = (cur + (delta_steps as f32) * eff_step).clamp(lo, hi);
        let quantized = if eff_step >= 1.0 && eff_step.fract() == 0.0 {
            next.round()
        } else {
            (next * 1000.0).round() / 1000.0
        };
        format_slider_number(quantized)
    }

    pub fn quantized_ratio_slider_value(&self, ratio: f32) -> String {
        let TweakControlKind::Slider { min, max, step, .. } = &self.kind else {
            return self.default_value_string();
        };
        let lo = min.min(*max);
        let hi = max.max(*min);
        let span = (hi - lo).max(0.0);
        if span <= f32::EPSILON {
            return format_slider_number(lo);
        }
        let eff_step = if *step > 0.0 && step.is_finite() {
            *step
        } else {
            1.0
        };
        let raw = lo + ratio.clamp(0.0, 1.0) * span;
        let steps = ((raw - lo) / eff_step).round();
        let snapped = (lo + steps * eff_step).clamp(lo, hi);
        let quantized = if eff_step >= 1.0 && eff_step.fract() == 0.0 {
            snapped.round()
        } else {
            (snapped * 1000.0).round() / 1000.0
        };
        format_slider_number(quantized)
    }

    pub fn slider_progress_ratio(&self, current: Option<&str>) -> f32 {
        let TweakControlKind::Slider {
            min,
            max,
            default_value,
            ..
        } = &self.kind
        else {
            return 0.0;
        };
        let lo = min.min(*max);
        let hi = max.max(*min);
        let span = hi - lo;
        if span <= f32::EPSILON {
            return 0.0;
        }
        let cur = current
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(*default_value)
            .clamp(lo, hi);
        ((cur - lo) / span).clamp(0.0, 1.0)
    }

    pub fn toggle_switch_value(&self, current: Option<&str>) -> String {
        let cur_bool = match current.map(str::trim) {
            Some("true" | "1" | "on") => true,
            Some("false" | "0" | "off") => false,
            _ => matches!(
                self.kind,
                TweakControlKind::Switch {
                    default_value: true
                }
            ),
        };
        if !cur_bool { "true" } else { "false" }.to_string()
    }

    pub fn cycle_select_value(&self, current: Option<&str>) -> String {
        let TweakControlKind::Select {
            options,
            default_value,
        } = &self.kind
        else {
            return self.default_value_string();
        };
        if options.is_empty() {
            return default_value.clone();
        }
        let cur = current.unwrap_or(default_value.as_str());
        let next_idx = options
            .iter()
            .position(|opt| opt == cur)
            .map(|idx| (idx + 1) % options.len())
            .unwrap_or(0);
        options[next_idx].clone()
    }

    pub fn display_value(&self, current: Option<&str>) -> String {
        let raw = current
            .map(str::to_string)
            .unwrap_or_else(|| self.default_value_string());
        match &self.kind {
            TweakControlKind::Slider {
                unit: Some(unit), ..
            } if !unit.trim().is_empty() => format!("{raw}{}", unit.trim()),
            TweakControlKind::Switch { .. } => {
                if raw == "true" {
                    "ON".into()
                } else {
                    "OFF".into()
                }
            }
            _ => raw,
        }
    }
}

fn format_slider_number(val: f32) -> String {
    if (val - val.round()).abs() < 1e-4 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetStateEntry {
    pub widget_id: String,
    pub title: String,
    /// Concise model-visible state injected into the next user turn in the same session.
    pub model_content: String,
    /// UI-private state (scroll/tab/filter/control map) never sent to the model.
    #[allow(dead_code)]
    pub private_content: String,
    pub values: BTreeMap<String, String>,
    pub revision: u64,
}

#[derive(Clone, Debug, Default)]
pub struct SessionWidgetStateStore {
    by_session: HashMap<String, BTreeMap<String, WidgetStateEntry>>,
}

impl SessionWidgetStateStore {
    pub fn upsert_raw(
        &mut self,
        session_id: &str,
        widget_id: &str,
        title: &str,
        model_raw: &str,
        private_raw: &str,
        values: BTreeMap<String, String>,
    ) -> &WidgetStateEntry {
        let (model_content, private_content) = bound_widget_state_pair(model_raw, private_raw);
        let sess = self.by_session.entry(session_id.to_string()).or_default();
        let next_rev = sess
            .get(widget_id)
            .map(|prev| prev.revision.saturating_add(1))
            .unwrap_or(1);
        sess.insert(
            widget_id.to_string(),
            WidgetStateEntry {
                widget_id: widget_id.to_string(),
                title: title.trim().to_string(),
                model_content,
                private_content,
                values,
                revision: next_rev,
            },
        );
        sess.get(widget_id).expect("just inserted widget state")
    }

    pub fn get(&self, session_id: &str, widget_id: &str) -> Option<&WidgetStateEntry> {
        self.by_session
            .get(session_id)
            .and_then(|m| m.get(widget_id))
    }

    pub fn control_value(
        &self,
        session_id: &str,
        widget_id: &str,
        param_key: &str,
    ) -> Option<&str> {
        self.get(session_id, widget_id)
            .and_then(|e| e.values.get(param_key))
            .map(String::as_str)
    }

    /// Updates a single control value locally without auto-submitting a turn.
    pub fn apply_control_change(
        &mut self,
        session_id: &str,
        widget_id: &str,
        title: &str,
        controls: &[TweakControlSpec],
        param_key: &str,
        new_value: String,
    ) -> &WidgetStateEntry {
        let mut values: BTreeMap<String, String> = self
            .get(session_id, widget_id)
            .map(|e| e.values.clone())
            .unwrap_or_else(|| {
                controls
                    .iter()
                    .map(|c| (c.key.clone(), c.default_value_string()))
                    .collect()
            });
        for spec in controls {
            values
                .entry(spec.key.clone())
                .or_insert_with(|| spec.default_value_string());
        }
        values.insert(param_key.to_string(), new_value);
        let model_json = serde_json::to_string(&values).unwrap_or_default();
        let private_note = format!("last_tweaked={param_key}");
        self.upsert_raw(
            session_id,
            widget_id,
            title,
            &model_json,
            &private_note,
            values,
        )
    }

    pub fn reset_widget(
        &mut self,
        session_id: &str,
        widget_id: &str,
        title: &str,
        controls: &[TweakControlSpec],
    ) {
        let defaults: BTreeMap<String, String> = controls
            .iter()
            .map(|c| (c.key.clone(), c.default_value_string()))
            .collect();
        let model_json = serde_json::to_string(&defaults).unwrap_or_default();
        self.upsert_raw(
            session_id,
            widget_id,
            title,
            &model_json,
            "reset=true",
            defaults,
        );
    }

    #[allow(dead_code)]
    pub fn remove_session(&mut self, session_id: &str) {
        self.by_session.remove(session_id);
    }

    pub fn export_session_json(&self, session_id: &str) -> HashMap<String, serde_json::Value> {
        let Some(entries) = self.by_session.get(session_id) else {
            return HashMap::new();
        };
        let mut out = HashMap::with_capacity(entries.len());
        for (wid, entry) in entries {
            if let Ok(val) = serde_json::to_value(entry) {
                out.insert(wid.clone(), val);
            }
        }
        out
    }

    pub fn import_session_json(
        &mut self,
        session_id: &str,
        raw_map: &HashMap<String, serde_json::Value>,
    ) {
        if raw_map.is_empty() {
            return;
        }
        let sess = self.by_session.entry(session_id.to_string()).or_default();
        for (wid, val) in raw_map.iter().take(32) {
            if let Ok(mut parsed) = serde_json::from_value::<WidgetStateEntry>(val.clone()) {
                let (m, p) =
                    bound_widget_state_pair(&parsed.model_content, &parsed.private_content);
                parsed.model_content = m;
                parsed.private_content = p;
                if parsed.widget_id.trim().is_empty() {
                    parsed.widget_id = wid.clone();
                }
                sess.insert(wid.clone(), parsed);
            }
        }
    }

    /// Formats all non-empty `model_content` entries for `session_id` to prepend to the next user turn.
    /// Strictly excludes `private_content`.
    pub fn format_session_model_context(&self, session_id: &str) -> Option<String> {
        let entries = self.by_session.get(session_id)?;
        let mut lines = Vec::new();
        for entry in entries.values() {
            let trimmed = entry.model_content.trim();
            if trimmed.is_empty() {
                continue;
            }
            let heading = if entry.title.is_empty() {
                entry.widget_id.as_str()
            } else {
                entry.title.as_str()
            };
            lines.push(format!(
                "- {} (`{}`): {}",
                heading, entry.widget_id, trimmed
            ));
        }
        if lines.is_empty() {
            return None;
        }
        Some(format!(
            "<widget-state>\n{}\n</widget-state>",
            lines.join("\n")
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuoteSourceKind {
    WidgetCard,
    DataTable,
    Diagram,
    CodeBlock,
    FileLines,
    WindowAccessibility,
}

impl QuoteSourceKind {
    pub const fn badge_label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::WidgetCard, true) => "组件引用",
            (Self::WidgetCard, false) => "Widget",
            (Self::DataTable, true) => "表格引用",
            (Self::DataTable, false) => "Table",
            (Self::Diagram, true) => "图表引用",
            (Self::Diagram, false) => "Diagram",
            (Self::CodeBlock, true) => "代码引用",
            (Self::CodeBlock, false) => "Code",
            (Self::FileLines, true) => "文件片段",
            (Self::FileLines, false) => "Lines",
            (Self::WindowAccessibility, true) => "窗口文本",
            (Self::WindowAccessibility, false) => "Window Text",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerQuoteChip {
    pub id: String,
    pub kind: QuoteSourceKind,
    pub label: String,
    pub origin: String,
    pub line_range: Option<(usize, usize)>,
    pub body: String,
}

impl ComposerQuoteChip {
    pub fn display_chip_title(&self, chinese: bool) -> String {
        let prefix = self.kind.badge_label(chinese);
        match self.line_range {
            Some((start, end)) if start == end => format!("{prefix}: {}:L{start}", self.label),
            Some((start, end)) => format!("{prefix}: {}:L{start}-L{end}", self.label),
            None => format!("{prefix}: {}", self.label),
        }
    }
}

pub fn format_quote_chips_for_prompt(chips: &[ComposerQuoteChip]) -> Option<String> {
    if chips.is_empty() {
        return None;
    }
    let mut blocks = Vec::with_capacity(chips.len());
    for chip in chips {
        let body = truncate_utf8_at(chip.body.trim(), 8 * 1024);
        if body.is_empty() {
            continue;
        }
        let loc = match chip.line_range {
            Some((s, e)) => format!(" lines=\"{s}-{e}\""),
            None => String::new(),
        };
        blocks.push(format!(
            "<quoted-selection kind=\"{:?}\" source=\"{}\"{loc}>\n{}\n</quoted-selection>",
            chip.kind,
            chip.origin.replace('"', "'"),
            body
        ));
    }
    if blocks.is_empty() {
        None
    } else {
        Some(blocks.join("\n\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_state_store_caps_combined_16kib_and_never_leaks_private_content() {
        let huge_model = "M".repeat(14 * 1024);
        let huge_private = "SECRET_UI_SCROLL_STATE_".repeat(400);
        let mut store = SessionWidgetStateStore::default();
        let entry = store.upsert_raw(
            "sess-a",
            "w-chart",
            "Latency Chart",
            &huge_model,
            &huge_private,
            BTreeMap::new(),
        );
        assert!(
            entry.model_content.len() + entry.private_content.len() <= MAX_WIDGET_STATE_TOTAL_BYTES
        );
        assert_eq!(entry.revision, 1);

        // Session isolation + private_content exclusion
        assert!(store.format_session_model_context("sess-b").is_none());
        let ctx_a = store
            .format_session_model_context("sess-a")
            .expect("sess-a widget context");
        assert!(ctx_a.contains("Latency Chart"));
        assert!(!ctx_a.contains("SECRET_UI_SCROLL_STATE"));
    }

    #[test]
    fn tweak_controls_step_cycle_toggle_and_reset_cleanly() {
        let controls = vec![
            TweakControlSpec {
                key: "concurrency".into(),
                label: "Concurrency".into(),
                kind: TweakControlKind::Slider {
                    min: 1.0,
                    max: 16.0,
                    step: 2.0,
                    default_value: 4.0,
                    unit: Some("x".into()),
                },
            },
            TweakControlSpec {
                key: "cache".into(),
                label: "Enable Cache".into(),
                kind: TweakControlKind::Switch {
                    default_value: false,
                },
            },
            TweakControlSpec {
                key: "profile".into(),
                label: "Profile".into(),
                kind: TweakControlKind::Select {
                    options: vec!["fast".into(), "balanced".into(), "strict".into()],
                    default_value: "balanced".into(),
                },
            },
        ];

        let mut store = SessionWidgetStateStore::default();
        let stepped = controls[0].step_slider_value(None, 2);
        assert_eq!(stepped, "8");
        assert_eq!(controls[0].display_value(Some(&stepped)), "8x");

        store.apply_control_change(
            "s1",
            "panel-1",
            "Runtime Knobs",
            &controls,
            "concurrency",
            stepped,
        );
        let toggled =
            controls[1].toggle_switch_value(store.control_value("s1", "panel-1", "cache"));
        assert_eq!(toggled, "true");
        store.apply_control_change(
            "s1",
            "panel-1",
            "Runtime Knobs",
            &controls,
            "cache",
            toggled,
        );

        let cycled =
            controls[2].cycle_select_value(store.control_value("s1", "panel-1", "profile"));
        assert_eq!(cycled, "strict");
        store.apply_control_change(
            "s1",
            "panel-1",
            "Runtime Knobs",
            &controls,
            "profile",
            cycled,
        );

        let ctx = store.format_session_model_context("s1").unwrap();
        assert!(ctx.contains("\"concurrency\":\"8\""));
        assert!(ctx.contains("\"cache\":\"true\""));
        assert!(ctx.contains("\"profile\":\"strict\""));

        store.reset_widget("s1", "panel-1", "Runtime Knobs", &controls);
        assert_eq!(
            store.control_value("s1", "panel-1", "concurrency"),
            Some("4")
        );
        assert_eq!(store.control_value("s1", "panel-1", "cache"), Some("false"));
        assert_eq!(
            store.control_value("s1", "panel-1", "profile"),
            Some("balanced")
        );
    }

    #[test]
    fn quote_chips_format_structured_blocks_with_line_ranges() {
        let chips = vec![
            ComposerQuoteChip {
                id: "q1".into(),
                kind: QuoteSourceKind::FileLines,
                label: "src/lib.rs".into(),
                origin: "src/lib.rs".into(),
                line_range: Some((12, 24)),
                body: "pub fn run() {}".into(),
            },
            ComposerQuoteChip {
                id: "q2".into(),
                kind: QuoteSourceKind::DataTable,
                label: "Benchmark Summary".into(),
                origin: "msg-42".into(),
                line_range: None,
                body: "| case | p99 |\n| a | 4ms |".into(),
            },
        ];
        assert_eq!(
            chips[0].display_chip_title(true),
            "文件片段: src/lib.rs:L12-L24"
        );
        let serialized = format_quote_chips_for_prompt(&chips).unwrap();
        assert!(serialized.contains("lines=\"12-24\""));
        assert!(serialized.contains("pub fn run() {}"));
        assert!(serialized.contains("Benchmark Summary") || serialized.contains("msg-42"));
    }
}
