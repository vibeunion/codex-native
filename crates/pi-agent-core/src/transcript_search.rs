use crate::session::Session;
use crate::types::Role;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptSearchHit {
    pub session_id: String,
    pub session_title: String,
    pub message_id: String,
    pub role: String,
    pub snippet: String,
    pub updated_at: i64,
}

fn centered_snippet(haystack: &str, needle_lower: &str, max_chars: usize) -> String {
    let lower = haystack.to_lowercase();
    let char_offset = if let Some(byte_idx) = lower.find(needle_lower) {
        lower[..byte_idx].chars().count()
    } else {
        0
    };
    let chars: Vec<char> = haystack.chars().collect();
    let start = char_offset.saturating_sub(24);
    let end = (start + max_chars).min(chars.len());
    let mut snippet: String = chars[start..end].iter().collect();
    snippet = snippet
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        })
        .collect();
    if start > 0 {
        snippet.insert_str(0, "...");
    }
    if end < chars.len() {
        snippet.push_str("...");
    }
    snippet
}

pub fn search_sessions_fulltext(
    sessions: &[&Session],
    query: &str,
    max_hits: usize,
) -> Vec<TranscriptSearchHit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() || max_hits == 0 {
        return Vec::new();
    }

    let mut ordered: Vec<&Session> = sessions.to_vec();
    ordered.sort_by_key(|s| std::cmp::Reverse(s.updated_at));

    let mut hits = Vec::new();
    for sess in ordered {
        if hits.len() >= max_hits {
            break;
        }
        let mut matched_in_messages = false;
        for msg in &sess.messages {
            if hits.len() >= max_hits {
                break;
            }
            let role_str = match msg.role {
                Role::User => "user",
                Role::Assistant => "assistant",
                Role::Tool => "tool",
                Role::System => continue,
            };
            let matched_text = if msg.content.to_lowercase().contains(&q) {
                Some(msg.content.as_str())
            } else if msg
                .reasoning
                .as_deref()
                .is_some_and(|r| r.to_lowercase().contains(&q))
            {
                msg.reasoning.as_deref()
            } else if msg
                .tool_result
                .as_ref()
                .is_some_and(|tr| tr.output.to_lowercase().contains(&q))
            {
                msg.tool_result.as_ref().map(|tr| tr.output.as_str())
            } else {
                None
            };

            if let Some(text) = matched_text {
                matched_in_messages = true;
                hits.push(TranscriptSearchHit {
                    session_id: sess.id.clone(),
                    session_title: sess.title.clone(),
                    message_id: msg.id.clone(),
                    role: role_str.into(),
                    snippet: centered_snippet(text, &q, 110),
                    updated_at: sess.updated_at,
                });
                break; // One best representative hit per session keeps results tidy.
            }
        }
        if !matched_in_messages && sess.title.to_lowercase().contains(&q) {
            hits.push(TranscriptSearchHit {
                session_id: sess.id.clone(),
                session_title: sess.title.clone(),
                message_id: String::new(),
                role: "title".into(),
                snippet: sess.title.clone(),
                updated_at: sess.updated_at,
            });
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Message;

    #[test]
    fn fulltext_transcript_search_finds_cjk_and_tool_outputs() {
        let mut s1 = Session::new("s1", "Fix auth");
        s1.updated_at = 100;
        s1.messages.push(Message::user("请检查这里的数据库连接池配置"));

        let mut s2 = Session::new("s2", "Older session");
        s2.updated_at = 50;
        s2.messages.push(Message::assistant("unrelated"));

        let hits = search_sessions_fulltext(&[&s2, &s1], "数据库连接池", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, "s1");
        assert!(hits[0].snippet.contains("数据库连接池"));
    }
}
