use cnx_protocol::session::Session;
use cnx_protocol::types::Role;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptSearchHit {
    pub session_id: String,
    pub session_title: String,
    pub message_id: String,
    pub role: String,
    pub snippet: String,
    pub updated_at: i64,
}

fn find_ignore_case_byte_offset(haystack: &str, needle_lower: &str) -> Option<usize> {
    if needle_lower.is_empty() {
        return Some(0);
    }
    if needle_lower.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle_lower.as_bytes();
        return hb
            .windows(nb.len())
            .position(|w| w.eq_ignore_ascii_case(nb));
    }
    if needle_lower
        .chars()
        .all(|c| c.to_uppercase().eq(std::iter::once(c)) && c.to_lowercase().eq(std::iter::once(c)))
    {
        return haystack.find(needle_lower);
    }
    let lower = haystack.to_lowercase();
    let byte_idx = lower.find(needle_lower)?;
    let char_offset = lower[..byte_idx].chars().count();
    Some(
        haystack
            .char_indices()
            .nth(char_offset)
            .map(|(i, _)| i)
            .unwrap_or(0),
    )
}

fn centered_snippet_at(haystack: &str, mut match_byte: usize, max_chars: usize) -> String {
    match_byte = match_byte.min(haystack.len());
    while match_byte > 0 && !haystack.is_char_boundary(match_byte) {
        match_byte -= 1;
    }
    let start_byte = haystack[..match_byte]
        .char_indices()
        .rev()
        .take(24)
        .last()
        .map(|(i, _)| i)
        .unwrap_or(match_byte);

    let mut snippet = String::with_capacity(max_chars.min(haystack.len()).saturating_add(6));
    if start_byte > 0 {
        snippet.push_str("...");
    }
    let mut chars = haystack[start_byte..].chars();
    for ch in chars.by_ref().take(max_chars) {
        snippet.push(match ch {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        });
    }
    if chars.next().is_some() {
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
            let matched = find_ignore_case_byte_offset(&msg.content, &q)
                .map(|off| (msg.content.as_str(), off))
                .or_else(|| {
                    msg.reasoning
                        .as_deref()
                        .and_then(|r| find_ignore_case_byte_offset(r, &q).map(|off| (r, off)))
                })
                .or_else(|| {
                    msg.tool_result
                        .as_ref()
                        .filter(|tr| tr.output != msg.content)
                        .and_then(|tr| {
                            find_ignore_case_byte_offset(&tr.output, &q)
                                .map(|off| (tr.output.as_str(), off))
                        })
                });

            if let Some((text, offset)) = matched {
                matched_in_messages = true;
                hits.push(TranscriptSearchHit {
                    session_id: sess.id.clone(),
                    session_title: sess.title.clone(),
                    message_id: msg.id.clone(),
                    role: role_str.into(),
                    snippet: centered_snippet_at(text, offset, 110),
                    updated_at: sess.updated_at,
                });
                break; // One best representative hit per session keeps results tidy.
            }
        }
        if !matched_in_messages && find_ignore_case_byte_offset(&sess.title, &q).is_some() {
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
    use cnx_protocol::types::Message;

    #[test]
    fn fulltext_transcript_search_finds_cjk_and_tool_outputs() {
        let mut s1 = Session::new("s1", "Fix auth");
        s1.updated_at = 100;
        s1.messages
            .push(Message::user("请检查这里的数据库连接池配置"));

        let mut s2 = Session::new("s2", "Older session");
        s2.updated_at = 50;
        s2.messages.push(Message::assistant("unrelated"));

        let hits = search_sessions_fulltext(&[&s2, &s1], "数据库连接池", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, "s1");
        assert!(hits[0].snippet.contains("数据库连接池"));
    }

    #[test]
    fn fulltext_search_ascii_case_insensitive_and_large_window_ellipsis() {
        let mut s = Session::new("big", "MixedCase Title");
        s.updated_at = 200;
        let padding_left = "x".repeat(60_000);
        let padding_right = "y".repeat(60_000);
        let output = format!("{padding_left}\nNeedleToken_ABC\trest\n{padding_right}");
        s.messages
            .push(Message::tool_result("call-1", "grep", output, false));

        let hits = search_sessions_fulltext(&[&s], "needletoken_abc", 5);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.starts_with("..."));
        assert!(hits[0].snippet.ends_with("..."));
        assert!(hits[0].snippet.contains("NeedleToken_ABC rest"));
        assert!(hits[0].snippet.chars().count() <= 116);
    }
}
