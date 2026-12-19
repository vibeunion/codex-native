//! Ordered multi-model fallback chain with circuit-breaker cooldowns and turn cost estimation.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCircuitState {
    pub consecutive_failures: u32,
    pub cooldown_until_secs: i64,
}

/// Ordered failover chain across configured models/providers with per-model cooldown tracking.
#[derive(Debug, Clone, Default)]
pub struct ModelFallbackChain {
    candidates: Vec<String>,
    failure_threshold: u32,
    cooldown_secs: i64,
    circuits: HashMap<String, ModelCircuitState>,
}

impl ModelFallbackChain {
    pub fn new(candidates: Vec<String>, failure_threshold: u32, cooldown_secs: i64) -> Self {
        Self {
            candidates,
            failure_threshold: failure_threshold.max(1),
            cooldown_secs: cooldown_secs.max(1),
            circuits: HashMap::new(),
        }
    }

    pub fn record_failure(&mut self, model: &str, now_secs: i64) {
        let entry = self
            .circuits
            .entry(model.to_string())
            .or_insert(ModelCircuitState {
                consecutive_failures: 0,
                cooldown_until_secs: 0,
            });
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        if entry.consecutive_failures >= self.failure_threshold {
            entry.cooldown_until_secs = now_secs.saturating_add(self.cooldown_secs);
        }
    }

    pub fn record_success(&mut self, model: &str) {
        self.circuits.remove(model);
    }

    /// Returns the highest-priority model not currently in cooldown.
    pub fn next_available_model(&self, now_secs: i64) -> Option<&str> {
        self.candidates.iter().map(String::as_str).find(|m| {
            self.circuits
                .get(*m)
                .map(|c| now_secs >= c.cooldown_until_secs)
                .unwrap_or(true)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TurnCostEstimate {
    pub low_usd: f64,
    pub high_usd: f64,
    pub estimated_input_tokens: u64,
}

/// Estimates a conservative cost range before sending a turn.
pub fn estimate_turn_cost_usd(
    prompt_chars: usize,
    context_tokens: u64,
    estimated_tool_calls: usize,
    input_usd_per_mtok: f64,
    output_usd_per_mtok: f64,
) -> TurnCostEstimate {
    let prompt_tokens = ((prompt_chars as u64).saturating_add(3)) / 4;
    let total_input = context_tokens.saturating_add(prompt_tokens);
    let low_output = 400u64.saturating_add((estimated_tool_calls as u64) * 150);
    let high_output = 1_600u64.saturating_add((estimated_tool_calls as u64) * 450);

    let in_cost = (total_input as f64 / 1_000_000.0) * input_usd_per_mtok.max(0.0);
    let low_out_cost = (low_output as f64 / 1_000_000.0) * output_usd_per_mtok.max(0.0);
    let high_out_cost = (high_output as f64 / 1_000_000.0) * output_usd_per_mtok.max(0.0);

    TurnCostEstimate {
        low_usd: in_cost + low_out_cost,
        high_usd: in_cost + high_out_cost,
        estimated_input_tokens: total_input,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_circuit_after_threshold_and_recovers_after_cooldown() {
        let mut chain = ModelFallbackChain::new(
            vec!["primary-model".into(), "backup-model".into()],
            2,
            60,
        );
        assert_eq!(chain.next_available_model(100), Some("primary-model"));
        chain.record_failure("primary-model", 100);
        assert_eq!(chain.next_available_model(100), Some("primary-model"));
        chain.record_failure("primary-model", 105);
        assert_eq!(chain.next_available_model(110), Some("backup-model"));
        assert_eq!(chain.next_available_model(166), Some("primary-model"));
        chain.record_success("primary-model");
        assert_eq!(chain.next_available_model(166), Some("primary-model"));
    }

    #[test]
    fn estimates_monotonic_cost_range() {
        let est = estimate_turn_cost_usd(800, 10_000, 2, 2.0, 8.0);
        assert_eq!(est.estimated_input_tokens, 10_200);
        assert!(est.low_usd > 0.0);
        assert!(est.high_usd > est.low_usd);
    }
}
