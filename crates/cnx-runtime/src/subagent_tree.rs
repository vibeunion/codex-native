//! Nested subagent tree navigation helpers and lazy MCP server startup decisions.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentNode {
    pub id: String,
    pub parent_id: Option<String>,
    pub label: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlattenedSubagentRow {
    pub node: SubagentNode,
    pub depth: usize,
}

/// Flattens subagent nodes in deterministic depth-first order for indented tree navigation.
pub fn flatten_subagent_tree(nodes: &[SubagentNode]) -> Vec<FlattenedSubagentRow> {
    let mut children_by_parent: BTreeMap<Option<&str>, Vec<&SubagentNode>> = BTreeMap::new();
    for node in nodes {
        children_by_parent
            .entry(node.parent_id.as_deref())
            .or_default()
            .push(node);
    }

    fn visit<'a>(
        parent: Option<&'a str>,
        depth: usize,
        map: &BTreeMap<Option<&'a str>, Vec<&'a SubagentNode>>,
        out: &mut Vec<FlattenedSubagentRow>,
    ) {
        if let Some(list) = map.get(&parent) {
            for node in list {
                out.push(FlattenedSubagentRow {
                    node: (*node).clone(),
                    depth,
                });
                visit(Some(node.id.as_str()), depth + 1, map, out);
            }
        }
    }

    let mut out = Vec::with_capacity(nodes.len());
    visit(None, 0, &children_by_parent, &mut out);
    out
}

/// Moves selection to the next or previous flattened node (`delta = 1` or `-1`), wrapping around.
pub fn step_subagent_selection<'a>(
    rows: &'a [FlattenedSubagentRow],
    active_id: &str,
    delta: isize,
) -> Option<&'a str> {
    if rows.is_empty() {
        return None;
    }
    let idx = rows
        .iter()
        .position(|r| r.node.id == active_id)
        .unwrap_or(0) as isize;
    let len = rows.len() as isize;
    let next = (idx + delta).rem_euclid(len) as usize;
    Some(rows[next].node.id.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpStartupDecision {
    StartEagerly,
    DeferUntilFirstCall,
    RetryNextTurn,
}

/// Decides whether an MCP server should launch eagerly, wait for its first tool call, or retry.
pub const fn decide_mcp_startup(
    is_optional: bool,
    has_cached_tools: bool,
    last_http_transient_failure: bool,
) -> McpStartupDecision {
    if last_http_transient_failure {
        McpStartupDecision::RetryNextTurn
    } else if is_optional && has_cached_tools {
        McpStartupDecision::DeferUntilFirstCall
    } else {
        McpStartupDecision::StartEagerly
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flattens_nested_subagent_tree_and_steps_selection() {
        let nodes = vec![
            SubagentNode {
                id: "root".into(),
                parent_id: None,
                label: "Coordinator".into(),
                status: "running".into(),
            },
            SubagentNode {
                id: "child-a".into(),
                parent_id: Some("root".into()),
                label: "Analyzer".into(),
                status: "done".into(),
            },
            SubagentNode {
                id: "grandchild".into(),
                parent_id: Some("child-a".into()),
                label: "Verifier".into(),
                status: "running".into(),
            },
        ];
        let rows = flatten_subagent_tree(&nodes);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[1].depth, 1);
        assert_eq!(rows[2].depth, 2);
        assert_eq!(
            step_subagent_selection(&rows, "child-a", 1),
            Some("grandchild")
        );
        assert_eq!(
            step_subagent_selection(&rows, "root", -1),
            Some("grandchild")
        );
    }

    #[test]
    fn chooses_lazy_startup_and_transient_retry() {
        assert_eq!(
            decide_mcp_startup(true, true, false),
            McpStartupDecision::DeferUntilFirstCall
        );
        assert_eq!(
            decide_mcp_startup(true, false, false),
            McpStartupDecision::StartEagerly
        );
        assert_eq!(
            decide_mcp_startup(true, true, true),
            McpStartupDecision::RetryNextTurn
        );
    }
}
