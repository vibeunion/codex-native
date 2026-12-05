//! Local skill trigger evaluation & A/B prompt testing playground.

use crate::skills::Skill;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEvalCase {
    pub prompt: String,
    pub expect_triggered: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillEvalCaseResult {
    pub prompt: String,
    pub expect_triggered: bool,
    pub actual_triggered: bool,
    pub score: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_skill_id: Option<String>,
    pub reason: String,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillEvalReport {
    pub skill_id: String,
    pub total: usize,
    pub passed: usize,
    pub true_positives: usize,
    pub false_positives: usize,
    pub false_negatives: usize,
    pub precision: f32,
    pub recall: f32,
    pub cases: Vec<SkillEvalCaseResult>,
}

pub fn parse_skill_eval_cases(raw_multiline: &str) -> Vec<SkillEvalCase> {
    let mut out = Vec::new();
    for line in raw_multiline.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('-') {
            let prompt = rest.trim().to_string();
            if !prompt.is_empty() {
                out.push(SkillEvalCase {
                    prompt,
                    expect_triggered: false,
                });
            }
        } else if let Some(rest) = trimmed.strip_prefix('+') {
            let prompt = rest.trim().to_string();
            if !prompt.is_empty() {
                out.push(SkillEvalCase {
                    prompt,
                    expect_triggered: true,
                });
            }
        } else {
            out.push(SkillEvalCase {
                prompt: trimmed.to_string(),
                expect_triggered: true,
            });
        }
    }
    out
}

fn tokenize(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| s.len() >= 2)
        .collect()
}

pub fn score_skill_trigger(skill: &Skill, prompt: &str) -> (f32, String) {
    let prompt_lower = prompt.trim().to_lowercase();
    if prompt_lower.is_empty() {
        return (0.0, "empty prompt".into());
    }
    if prompt_lower.contains(&format!("${}", skill.id.to_lowercase())) {
        return (1.0, format!("explicit ${} mention", skill.id));
    }

    let id_tokens = tokenize(&skill.id);
    let name_tokens = tokenize(&format!("{} {}", skill.name, skill.name_en));
    let desc_tokens = tokenize(&format!(
        "{} {} {} {}",
        skill.description,
        skill.description_en,
        skill.system_prompt_snippet,
        skill.system_prompt_snippet_en
    ));
    let p_tokens = tokenize(prompt);

    let mut score = 0.0f32;
    let mut matched = Vec::new();
    for tok in &p_tokens {
        if id_tokens.contains(tok) {
            score += 0.45;
            matched.push(tok.clone());
        } else if name_tokens.contains(tok) {
            score += 0.35;
            matched.push(tok.clone());
        } else if desc_tokens.contains(tok) {
            score += 0.16;
            matched.push(tok.clone());
        }
    }

    // Bonus for substring name hit (helps CJK & multi-word queries without whitespace tokenization).
    for candidate in [&skill.name, &skill.name_en, &skill.id] {
        let c = candidate.trim().to_lowercase();
        if !c.is_empty() && prompt_lower.contains(&c) {
            score += 0.5;
            matched.push(c);
        }
    }

    let clamped = score.min(1.0);
    let reason = if matched.is_empty() {
        "no keyword/token overlap".into()
    } else {
        matched.sort();
        matched.dedup();
        format!("matched: {}", matched.into_iter().take(6).collect::<Vec<_>>().join(", "))
    };
    (clamped, reason)
}

pub fn evaluate_skill_triggers(
    target: &Skill,
    catalog: &[Skill],
    cases: &[SkillEvalCase],
) -> SkillEvalReport {
    const TRIGGER_THRESHOLD: f32 = 0.25;
    let mut tp = 0usize;
    let mut fp = 0usize;
    let mut fn_count = 0usize;
    let mut passed = 0usize;
    let mut results = Vec::with_capacity(cases.len());

    for case in cases {
        let (target_score, reason) = score_skill_trigger(target, &case.prompt);
        let mut best_id: Option<String> = None;
        let mut best_score = 0.0f32;
        for s in catalog {
            let (sc, _) = score_skill_trigger(s, &case.prompt);
            if sc > best_score {
                best_score = sc;
                best_id = Some(s.id.clone());
            }
        }
        let actual_triggered = target_score >= TRIGGER_THRESHOLD
            && (best_id.as_deref() == Some(target.id.as_str()) || target_score >= best_score * 0.85);

        match (case.expect_triggered, actual_triggered) {
            (true, true) => tp += 1,
            (false, true) => fp += 1,
            (true, false) => fn_count += 1,
            (false, false) => {}
        }
        let case_passed = actual_triggered == case.expect_triggered;
        if case_passed {
            passed += 1;
        }
        results.push(SkillEvalCaseResult {
            prompt: case.prompt.clone(),
            expect_triggered: case.expect_triggered,
            actual_triggered,
            score: target_score,
            top_skill_id: best_id,
            reason,
            passed: case_passed,
        });
    }

    let precision = if tp + fp == 0 {
        1.0
    } else {
        tp as f32 / (tp + fp) as f32
    };
    let recall = if tp + fn_count == 0 {
        1.0
    } else {
        tp as f32 / (tp + fn_count) as f32
    };

    SkillEvalReport {
        skill_id: target.id.clone(),
        total: cases.len(),
        passed,
        true_positives: tp,
        false_positives: fp,
        false_negatives: fn_count,
        precision,
        recall,
        cases: results,
    }
}

pub fn build_skill_ab_eval_prompt(skill: &Skill, sample_prompt: &str) -> String {
    format!(
        "Skill A/B Evaluation Request for `${}` ({}):\n\
         Sample prompt: \"{}\"\n\n\
         Evaluate how applying this skill changes the solution quality, precision, and missing edge cases compared to a baseline response without the skill.",
        skill.id,
        skill.name_en,
        sample_prompt.trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::SkillCategory;

    #[test]
    fn parses_eval_cases_and_computes_precision_recall() {
        let cases = parse_skill_eval_cases(
            "# positive\n+ inspect PDF slide deck\n- rename rust struct\n",
        );
        assert_eq!(cases.len(), 2);
        assert!(cases[0].expect_triggered);
        assert!(!cases[1].expect_triggered);

        let target = Skill {
            id: "pdf-review".into(),
            name: "PDF 审阅".into(),
            name_en: "PDF Review".into(),
            description: "Inspect PDF documents and slide decks".into(),
            description_en: "Inspect PDF documents and slide decks".into(),
            category: SkillCategory::Office,
            icon: "📄".into(),
            system_prompt_snippet: "Extract text from PDF slides.".into(),
            system_prompt_snippet_en: "Extract text from PDF slides.".into(),
            cli_examples: Vec::new(),
            plugin_id: None,
            source_path: None,
        };
        let report = evaluate_skill_triggers(&target, std::slice::from_ref(&target), &cases);
        assert_eq!(report.total, 2);
        assert_eq!(report.passed, 2);
        assert!((report.precision - 1.0).abs() < 1e-5);
        assert!((report.recall - 1.0).abs() < 1e-5);
    }
}
