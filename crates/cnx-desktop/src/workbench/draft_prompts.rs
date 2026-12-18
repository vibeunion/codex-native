pub(crate) fn search_prompt_history(
    history: &[String],
    query: &str,
    limit: usize,
) -> Vec<(usize, String)> {
    let q = query.trim().to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let mut substring_hits = Vec::new();
    let mut subseq_hits = Vec::new();

    for (idx, raw) in history.iter().enumerate().rev() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || !seen.insert(trimmed.to_string()) {
            continue;
        }
        if q.is_empty() {
            substring_hits.push((idx, trimmed.to_string()));
            if substring_hits.len() >= limit {
                break;
            }
            continue;
        }
        let lower = trimmed.to_lowercase();
        if lower.contains(&q) {
            substring_hits.push((idx, trimmed.to_string()));
        } else {
            let mut q_chars = q.chars().peekable();
            for ch in lower.chars() {
                if q_chars.peek() == Some(&ch) {
                    q_chars.next();
                }
            }
            if q_chars.peek().is_none() {
                subseq_hits.push((idx, trimmed.to_string()));
            }
        }
    }

    substring_hits.extend(subseq_hits);
    substring_hits.truncate(limit);
    substring_hits
}

#[cfg(test)]
mod tests {
    #[test]
    fn searches_prompt_history_most_recent_unique_first() {
        let hist = vec![
            "cargo check".to_string(),
            "fix auth token refresh".to_string(),
            "   ".to_string(),
            "cargo test -p cnx-desktop".to_string(),
            "fix auth token refresh".to_string(),
        ];
        let all = super::search_prompt_history(&hist, "", 10);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].1, "fix auth token refresh");
        assert_eq!(all[1].1, "cargo test -p cnx-desktop");
        assert_eq!(all[2].1, "cargo check");

        let cargo_hits = super::search_prompt_history(&hist, "CARGO", 10);
        assert_eq!(cargo_hits.len(), 2);
        assert_eq!(cargo_hits[0].1, "cargo test -p cnx-desktop");
    }
}
