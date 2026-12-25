use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThreadOutlineItem {
    pub turn_number: usize,
    pub message_id: String,
    pub preview: String,
    pub pinned: bool,
    pub has_checkpoint: bool,
}

pub(crate) fn build_thread_outline_items(
    session: &Session,
    checkpoint_turn_ids: &HashSet<String>,
) -> Vec<ThreadOutlineItem> {
    let mut out = Vec::new();
    let mut turn_number = 0usize;
    for msg in &session.messages {
        if msg.role != cnx_runtime::Role::User
            || transcript_ux::is_system_guard_message(&msg.content)
        {
            continue;
        }
        turn_number += 1;
        let (_, clean_content) = transcript_ux::split_steer_user_prefix(&msg.content);
        let raw_line = clean_content
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        let preview = if raw_line.is_empty() {
            "(empty)".to_string()
        } else if raw_line.chars().count() > 72 {
            format!("{}…", raw_line.chars().take(72).collect::<String>())
        } else {
            raw_line.to_string()
        };
        out.push(ThreadOutlineItem {
            turn_number,
            message_id: msg.id.clone(),
            preview,
            pinned: msg.pinned,
            has_checkpoint: checkpoint_turn_ids.contains(&msg.id),
        });
    }
    out
}

pub(crate) fn message_matches_thread_filter(
    msg: &cnx_runtime::Message,
    filter: ThreadViewFilter,
    pinned_ids: &[String],
) -> bool {
    match filter {
        ThreadViewFilter::All => true,
        ThreadViewFilter::PinnedOnly => msg.pinned || pinned_ids.iter().any(|id| id == &msg.id),
        ThreadViewFilter::CodeOnly => {
            msg.content.contains("```")
                || msg
                    .tool_result
                    .as_ref()
                    .is_some_and(|t| t.is_error || t.output.contains('\n'))
        }
    }
}

pub(crate) fn generate_local_session_title(session: &Session) -> Option<String> {
    let first_user = session.messages.iter().find(|m| {
        m.role == cnx_runtime::Role::User
            && !m.content.trim().is_empty()
            && !transcript_ux::is_system_guard_message(&m.content)
    })?;
    let (_, clean_content) = transcript_ux::split_steer_user_prefix(&first_user.content);
    let cleaned = cnx_protocol::clean_session_title_text(clean_content, 48);
    (!cleaned.is_empty()).then_some(cleaned)
}
