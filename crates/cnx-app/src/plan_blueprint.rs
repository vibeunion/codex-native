//! Structured editable implementation blueprint for interactive Plan-First execution.

use serde::{Deserialize, Serialize};

/// Context occupancy threshold percentage at or above which clearing exploration context
/// before executing an approved blueprint is recommended.
pub const FRESH_CONTEXT_HANDOFF_RECOMMEND_PCT: u8 = 75;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintStep {
    pub id: String,
    pub index: usize,
    pub title: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintDiffSummary {
    pub added: usize,
    pub removed: usize,
    pub modified: usize,
    pub disabled: usize,
}

impl BlueprintDiffSummary {
    pub fn is_unchanged(&self) -> bool {
        self.added == 0 && self.removed == 0 && self.modified == 0 && self.disabled == 0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditablePlanBlueprint {
    pub message_id: String,
    pub revision: u64,
    pub steps: Vec<BlueprintStep>,
    pub raw_markdown: String,
}

/// Parses an assistant plan response into an editable step-by-step blueprint.
pub fn parse_plan_markdown_into_blueprint(
    message_id: impl Into<String>,
    revision: u64,
    markdown: &str,
) -> EditablePlanBlueprint {
    let msg_id = message_id.into();
    let mut steps = Vec::new();
    let mut in_fence = false;

    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            continue;
        }
        if let Some((enabled, title)) = extract_list_step(trimmed) {
            let clean = title.trim();
            if !clean.is_empty() {
                let idx = steps.len() + 1;
                steps.push(BlueprintStep {
                    id: format!("step-{revision}-{idx}"),
                    index: idx,
                    title: clean.to_string(),
                    enabled,
                    note: None,
                });
            }
        }
    }

    if steps.is_empty() {
        for para in markdown.split("\n\n") {
            let clean = para
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("```"))
                .collect::<Vec<_>>()
                .join(" ");
            if clean.chars().count() >= 8 {
                let idx = steps.len() + 1;
                let clamped: String = clean.chars().take(180).collect();
                steps.push(BlueprintStep {
                    id: format!("step-{revision}-{idx}"),
                    index: idx,
                    title: clamped,
                    enabled: true,
                    note: None,
                });
                if steps.len() >= 12 {
                    break;
                }
            }
        }
    }

    if steps.is_empty() && !markdown.trim().is_empty() {
        steps.push(BlueprintStep {
            id: format!("step-{revision}-1"),
            index: 1,
            title: markdown
                .trim()
                .lines()
                .next()
                .unwrap_or("Execute plan")
                .trim()
                .chars()
                .take(180)
                .collect(),
            enabled: true,
            note: None,
        });
    }

    EditablePlanBlueprint {
        message_id: msg_id,
        revision,
        steps,
        raw_markdown: markdown.to_string(),
    }
}

fn extract_list_step(line: &str) -> Option<(bool, &str)> {
    if let Some(rest) = line
        .strip_prefix("- [ ] ")
        .or_else(|| line.strip_prefix("* [ ] "))
    {
        return Some((true, rest));
    }
    if let Some(rest) = line
        .strip_prefix("- [x] ")
        .or_else(|| line.strip_prefix("- [X] "))
        .or_else(|| line.strip_prefix("* [x] "))
        .or_else(|| line.strip_prefix("* [X] "))
    {
        return Some((true, rest));
    }
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        return Some((true, rest));
    }
    let digit_count = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digit_count > 0 && digit_count <= 3 {
        let after_digits = &line[digit_count..];
        if let Some(rest) = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))
        {
            return Some((true, rest));
        }
    }
    None
}

impl EditablePlanBlueprint {
    pub fn enabled_count(&self) -> usize {
        self.steps.iter().filter(|s| s.enabled).count()
    }

    pub fn toggle_step(&mut self, step_index: usize) -> bool {
        let Some(step) = self.steps.get_mut(step_index) else {
            return false;
        };
        step.enabled = !step.enabled;
        true
    }

    pub fn move_step(&mut self, step_index: usize, delta: isize) -> bool {
        if step_index >= self.steps.len() || delta == 0 {
            return false;
        }
        let target = step_index as isize + delta;
        if target < 0 || target as usize >= self.steps.len() {
            return false;
        }
        self.steps.swap(step_index, target as usize);
        for (i, step) in self.steps.iter_mut().enumerate() {
            step.index = i + 1;
        }
        true
    }

    pub fn edit_step_title(&mut self, step_index: usize, new_title: impl Into<String>) -> bool {
        let clean = new_title.into().trim().to_string();
        if clean.is_empty() {
            return false;
        }
        let Some(step) = self.steps.get_mut(step_index) else {
            return false;
        };
        step.title = clean;
        true
    }

    pub fn set_step_note(&mut self, step_index: usize, note: Option<String>) -> bool {
        let Some(step) = self.steps.get_mut(step_index) else {
            return false;
        };
        step.note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        true
    }

    /// Compiles the user-edited blueprint into a binding implementation prompt specification,
    /// explicitly listing enabled steps in order, inline constraints, and excluded steps.
    pub fn compile_execution_markdown(&self) -> String {
        if self.steps.is_empty() {
            return self.raw_markdown.clone();
        }
        let mut out = String::new();
        out.push_str("## Approved Execution Blueprint\n\n");
        let mut active_num = 0usize;
        for step in &self.steps {
            if !step.enabled {
                continue;
            }
            active_num += 1;
            out.push_str(&format!("{active_num}. {}", step.title));
            if let Some(note) = &step.note {
                out.push_str(&format!(" (Constraint: {note})"));
            }
            out.push('\n');
        }
        let skipped: Vec<&str> = self
            .steps
            .iter()
            .filter(|s| !s.enabled)
            .map(|s| s.title.as_str())
            .collect();
        if !skipped.is_empty() {
            out.push_str("\n### Explicitly Excluded Steps (Do NOT Execute)\n");
            for title in skipped {
                out.push_str(&format!("- {title}\n"));
            }
        }
        out
    }

    /// Summarizes structural edits between an earlier blueprint revision and this blueprint.
    pub fn diff_against(&self, previous: &EditablePlanBlueprint) -> BlueprintDiffSummary {
        use std::collections::HashMap;
        let prev_by_id: HashMap<&str, &BlueprintStep> =
            previous.steps.iter().map(|s| (s.id.as_str(), s)).collect();
        let cur_by_id: HashMap<&str, &BlueprintStep> =
            self.steps.iter().map(|s| (s.id.as_str(), s)).collect();

        let mut summary = BlueprintDiffSummary::default();
        for step in &self.steps {
            if !step.enabled {
                summary.disabled += 1;
            }
            match prev_by_id.get(step.id.as_str()) {
                None => summary.added += 1,
                Some(old) => {
                    if old.title != step.title || old.note != step.note || old.index != step.index {
                        summary.modified += 1;
                    }
                }
            }
        }
        for old in &previous.steps {
            if !cur_by_id.contains_key(old.id.as_str()) {
                summary.removed += 1;
            }
        }
        summary
    }
}

/// Returns `Some(occupancy_pct)` when the active thread has consumed at least 75% of the
/// context window, prompting a 1-click fresh-context blueprint handoff recommendation.
pub fn should_recommend_fresh_context_handoff(
    used_tokens: usize,
    context_window_tokens: usize,
) -> Option<u8> {
    if context_window_tokens == 0 {
        return None;
    }
    let pct = ((used_tokens as u128 * 100) / context_window_tokens as u128).min(100) as u8;
    (pct >= FRESH_CONTEXT_HANDOFF_RECOMMEND_PCT).then_some(pct)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_edits_reorders_and_compiles_blueprint_steps() {
        let md = "# Plan\n1. Add protocol enum\n2. Wire runtime guard\n3. Update legacy shim\n";
        let initial = parse_plan_markdown_into_blueprint("msg-1", 1, md);
        assert_eq!(initial.steps.len(), 3);

        let mut edited = initial.clone();
        assert!(edited.toggle_step(2));
        assert!(edited.move_step(1, -1));
        assert!(edited.edit_step_title(0, "Wire strict runtime guard first"));
        assert!(edited.set_step_note(0, Some("Preserve 0-SCC boundary".into())));

        assert_eq!(edited.enabled_count(), 2);
        let compiled = edited.compile_execution_markdown();
        assert!(compiled
            .contains("1. Wire strict runtime guard first (Constraint: Preserve 0-SCC boundary)"));
        assert!(compiled.contains("2. Add protocol enum"));
        assert!(compiled.contains("### Explicitly Excluded Steps"));
        assert!(compiled.contains("- Update legacy shim"));

        let diff = edited.diff_against(&initial);
        assert_eq!(diff.disabled, 1);
        assert!(diff.modified >= 2);
    }

    #[test]
    fn recommends_fresh_context_handoff_at_or_above_75_percent() {
        assert_eq!(
            should_recommend_fresh_context_handoff(70_000, 100_000),
            None
        );
        assert_eq!(
            should_recommend_fresh_context_handoff(75_000, 100_000),
            Some(75)
        );
        assert_eq!(
            should_recommend_fresh_context_handoff(92_000, 100_000),
            Some(92)
        );
    }
}
