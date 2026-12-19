//! Context token usage breakdown by source category before compaction.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextSourceKind {
    SystemInstructions,
    ConversationHistory,
    ToolOutput,
    ReferencedDocs,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextBreakdown {
    pub system_tokens: u64,
    pub history_tokens: u64,
    pub tool_output_tokens: u64,
    pub referenced_doc_tokens: u64,
}

impl ContextBreakdown {
    pub const fn total_tokens(&self) -> u64 {
        self.system_tokens
            .saturating_add(self.history_tokens)
            .saturating_add(self.tool_output_tokens)
            .saturating_add(self.referenced_doc_tokens)
    }

    /// Returns `(source, tokens, pct_0_to_100)` ordered from largest to smallest contributor.
    pub fn sorted_shares(&self) -> Vec<(ContextSourceKind, u64, f32)> {
        let total = self.total_tokens();
        let denom = if total == 0 { 1.0 } else { total as f32 };
        let mut rows = vec![
            (
                ContextSourceKind::SystemInstructions,
                self.system_tokens,
                (self.system_tokens as f32 / denom) * 100.0,
            ),
            (
                ContextSourceKind::ConversationHistory,
                self.history_tokens,
                (self.history_tokens as f32 / denom) * 100.0,
            ),
            (
                ContextSourceKind::ToolOutput,
                self.tool_output_tokens,
                (self.tool_output_tokens as f32 / denom) * 100.0,
            ),
            (
                ContextSourceKind::ReferencedDocs,
                self.referenced_doc_tokens,
                (self.referenced_doc_tokens as f32 / denom) * 100.0,
            ),
        ];
        rows.sort_by_key(|a| std::cmp::Reverse(a.1));
        rows
    }

    pub fn dominant_source(&self) -> Option<ContextSourceKind> {
        if self.total_tokens() == 0 {
            None
        } else {
            self.sorted_shares().first().map(|(k, _, _)| *k)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_totals_percentages_and_dominant_source() {
        let b = ContextBreakdown {
            system_tokens: 1_000,
            history_tokens: 3_000,
            tool_output_tokens: 5_000,
            referenced_doc_tokens: 1_000,
        };
        assert_eq!(b.total_tokens(), 10_000);
        assert_eq!(b.dominant_source(), Some(ContextSourceKind::ToolOutput));
        let shares = b.sorted_shares();
        assert_eq!(shares[0].0, ContextSourceKind::ToolOutput);
        assert!((shares[0].2 - 50.0).abs() < 0.01);
        assert_eq!(ContextBreakdown::default().dominant_source(), None);
    }
}
