//! Pure-leaf inline span annotation queue and read-only probe milestone helpers.
//!
//! Strict leaf module: zero upward dependencies within the desktop crate.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationTargetKind {
    Paragraph,
    ReasoningStep,
    CodeBlock,
}

impl AnnotationTargetKind {
    pub const fn label_zh_en(self) -> (&'static str, &'static str) {
        match self {
            Self::Paragraph => ("回复段落", "Paragraph"),
            Self::ReasoningStep => ("推理要点", "Reasoning"),
            Self::CodeBlock => ("代码片段", "Code"),
        }
    }

    pub const fn label(self, chinese: bool) -> &'static str {
        let (zh, en) = self.label_zh_en();
        if chinese {
            zh
        } else {
            en
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineSpanAnnotation {
    pub number: usize,
    pub kind: AnnotationTargetKind,
    pub anchor_key: String,
    pub target_title: String,
    pub excerpt: String,
    pub comment: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlineAnnotationQueue {
    items: Vec<InlineSpanAnnotation>,
}

const CIRCLED_NUMBERS: [&str; 20] = [
    "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩", "⑪", "⑫", "⑬", "⑭", "⑮", "⑯", "⑰", "⑱", "⑲",
    "⑳",
];

pub fn circled_annotation_badge(number: usize) -> String {
    if (1..=CIRCLED_NUMBERS.len()).contains(&number) {
        CIRCLED_NUMBERS[number - 1].to_string()
    } else {
        format!("[#{number}]")
    }
}

fn compact_excerpt(raw: &str, max_chars: usize) -> String {
    let normalized = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = normalized.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[allow(dead_code)]
impl InlineAnnotationQueue {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn items(&self) -> &[InlineSpanAnnotation] {
        &self.items
    }

    pub fn badge_number(&self, anchor_key: &str) -> Option<usize> {
        self.items
            .iter()
            .find(|it| it.anchor_key == anchor_key)
            .map(|it| it.number)
    }

    pub fn upsert(
        &mut self,
        kind: AnnotationTargetKind,
        anchor_key: impl Into<String>,
        target_title: impl Into<String>,
        raw_excerpt: impl Into<String>,
        raw_comment: impl Into<String>,
    ) -> usize {
        let anchor_key = anchor_key.into();
        let target_title = target_title.into();
        let raw_excerpt = raw_excerpt.into();
        let raw_comment = raw_comment.into();
        let excerpt = compact_excerpt(&raw_excerpt, 180);
        let comment = raw_comment.trim().to_string();
        if let Some(existing) = self
            .items
            .iter_mut()
            .find(|it| it.anchor_key == anchor_key)
        {
            existing.kind = kind;
            if !target_title.trim().is_empty() {
                existing.target_title = target_title;
            }
            if !excerpt.is_empty() {
                existing.excerpt = excerpt;
            }
            existing.comment = comment;
            return existing.number;
        }
        let next_num = self.items.len() + 1;
        self.items.push(InlineSpanAnnotation {
            number: next_num,
            kind,
            anchor_key,
            target_title,
            excerpt,
            comment,
        });
        next_num
    }

    pub fn remove_by_number(&mut self, number: usize) -> bool {
        let before = self.items.len();
        self.items.retain(|it| it.number != number);
        if self.items.len() == before {
            return false;
        }
        for (idx, item) in self.items.iter_mut().enumerate() {
            item.number = idx + 1;
        }
        true
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn format_prompt_appendix(&self, chinese: bool) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        let header = if chinese {
            "<inline_annotations>\n用户针对上一轮输出的指定片段添加了编号批注，请按编号逐条精准响应："
        } else {
            "<inline_annotations>\nAddress each numbered span annotation below specifically:"
        };
        let mut lines = Vec::with_capacity(self.items.len() + 2);
        lines.push(header.to_string());
        for item in &self.items {
            let badge = circled_annotation_badge(item.number);
            let kind_lbl = item.kind.label(chinese);
            if item.comment.is_empty() {
                lines.push(format!(
                    "{badge} [{kind_lbl} · {}] \"{}\"",
                    item.target_title, item.excerpt
                ));
            } else {
                lines.push(format!(
                    "{badge} [{kind_lbl} · {}] \"{}\" => {}",
                    item.target_title, item.excerpt, item.comment
                ));
            }
        }
        lines.push("</inline_annotations>".to_string());
        Some(lines.join("\n"))
    }
}

/// Classifies whether a tool call name belongs to a pure read-only workspace exploration step,
/// allowing consecutive probe calls to be summarized as a compact semantic milestone badge.
pub fn is_readonly_exploration_tool(tool_name: &str) -> bool {
    matches!(
        tool_name.trim(),
        "read_file"
            | "read"
            | "grep"
            | "find"
            | "glob"
            | "kb_list_sources"
            | "kb_search"
            | "kb_read_section"
            | "lsp_definition"
            | "lsp_references"
            | "lsp_hover"
            | "lsp_diagnostics"
            | "search_codex_memory"
    )
}

pub fn format_readonly_milestone_label(
    probe_count: usize,
    distinct_target_count: usize,
    chinese: bool,
) -> String {
    if chinese {
        if distinct_target_count > 0 {
            format!("探测里程碑 · {probe_count} 步只读分析（涉及 {distinct_target_count} 处目标）")
        } else {
            format!("探测里程碑 · {probe_count} 步只读分析")
        }
    } else if distinct_target_count > 0 {
        format!("Exploration milestone · {probe_count} read-only probes ({distinct_target_count} targets)")
    } else {
        format!("Exploration milestone · {probe_count} read-only probes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotation_queue_upserts_renumbers_and_formats_prompt_appendix() {
        let mut q = InlineAnnotationQueue::default();
        assert_eq!(
            q.upsert(
                AnnotationTargetKind::Paragraph,
                "msg-1:p:0:0:0",
                "Paragraph #1",
                "Use exponential backoff\nfor retries",
                "Cap maximum delay at 5s",
            ),
            1
        );
        assert_eq!(
            q.upsert(
                AnnotationTargetKind::CodeBlock,
                "msg-1:code:0:1",
                "src/retry.rs",
                "let timeout = 60;",
                "",
            ),
            2
        );
        // Updating an existing anchor preserves its badge number.
        assert_eq!(
            q.upsert(
                AnnotationTargetKind::Paragraph,
                "msg-1:p:0:0:0",
                "Paragraph #1",
                "Use exponential backoff for retries",
                "Cap max delay at 3s",
            ),
            1
        );
        assert_eq!(q.len(), 2);
        assert_eq!(q.badge_number("msg-1:code:0:1"), Some(2));

        let appendix = q.format_prompt_appendix(false).expect("appendix");
        assert!(appendix.contains(
            "① [Paragraph · Paragraph #1] \"Use exponential backoff for retries\" => Cap max delay at 3s"
        ));
        assert!(appendix.contains("② [Code · src/retry.rs] \"let timeout = 60;\""));

        assert!(q.remove_by_number(1));
        assert_eq!(q.len(), 1);
        assert_eq!(q.badge_number("msg-1:code:0:1"), Some(1));
    }

    #[test]
    fn readonly_milestone_summarizer_formats_counts_cleanly() {
        assert!(is_readonly_exploration_tool("read_file"));
        assert!(is_readonly_exploration_tool("lsp_references"));
        assert!(!is_readonly_exploration_tool("bash"));
        assert_eq!(
            format_readonly_milestone_label(4, 3, false),
            "Exploration milestone · 4 read-only probes (3 targets)"
        );
    }
}
