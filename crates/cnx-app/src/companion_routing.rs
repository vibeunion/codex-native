//! Smart 60-second Appshot destination routing and read-only context-inheriting
//! ephemeral side conversations (`/side`).

use cnx_protocol::{
    session::Session,
    types::{Message, Role},
};
use serde::{Deserialize, Serialize};

/// Continuity window (60 seconds) within which an automatic window Appshot attaches
/// directly to the most recently interacted conversation.
pub const APPSHOT_CONTINUITY_WINDOW_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppshotRoutePolicy {
    #[default]
    Automatic,
    CurrentSession,
    NewQuickChat,
}

impl AppshotRoutePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::CurrentSession => "current_session",
            Self::NewQuickChat => "new_quick_chat",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppshotRouteTarget {
    AttachToSession(String),
    OpenFloatingSideChat,
    CreateNewSession,
}

/// Resolves where a global frontmost-window Appshot (screenshot + off-screen accessibility text)
/// should land based on user routing policy, 60-second recent activity, and companion visibility.
pub fn resolve_appshot_destination(
    policy: AppshotRoutePolicy,
    active_session_id: Option<&str>,
    last_interaction_epoch_ms: Option<u64>,
    now_epoch_ms: u64,
    main_window_focused: bool,
    floating_companion_visible: bool,
) -> AppshotRouteTarget {
    match policy {
        AppshotRoutePolicy::CurrentSession => match active_session_id.filter(|s| !s.is_empty()) {
            Some(id) => AppshotRouteTarget::AttachToSession(id.to_string()),
            None => AppshotRouteTarget::CreateNewSession,
        },
        AppshotRoutePolicy::NewQuickChat => AppshotRouteTarget::OpenFloatingSideChat,
        AppshotRoutePolicy::Automatic => {
            if let (Some(id), Some(last_ms)) = (
                active_session_id.filter(|s| !s.is_empty()),
                last_interaction_epoch_ms,
            ) {
                if now_epoch_ms.saturating_sub(last_ms) <= APPSHOT_CONTINUITY_WINDOW_MS {
                    return AppshotRouteTarget::AttachToSession(id.to_string());
                }
            }
            if !main_window_focused && floating_companion_visible {
                return AppshotRouteTarget::OpenFloatingSideChat;
            }
            AppshotRouteTarget::CreateNewSession
        }
    }
}

/// Ephemeral side-chat session that inherits a read-only snapshot of the parent thread's
/// context (plus an optional selected quote) and is discarded on close without polluting
/// the main thread's transcript or persistent storage.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EphemeralSideChatSession {
    pub id: String,
    pub parent_session_id: String,
    pub quoted_selection: Option<String>,
    pub inherited_context_count: usize,
    pub messages: Vec<Message>,
}

/// Builds a non-interrupting ephemeral side conversation from the active main session.
pub fn build_ephemeral_side_chat(
    parent: &Session,
    selected_quote: Option<&str>,
    max_inherited_messages: usize,
) -> EphemeralSideChatSession {
    let cap = max_inherited_messages.clamp(2, 40);
    let non_system: Vec<&Message> = parent
        .messages
        .iter()
        .filter(|m| m.role != Role::System)
        .collect();
    let start = non_system.len().saturating_sub(cap);
    let mut messages: Vec<Message> = non_system[start..].iter().map(|m| (*m).clone()).collect();
    let inherited_count = messages.len();

    let clean_quote = selected_quote
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Some(ref quote) = clean_quote {
        messages.push(Message::system(format!(
            "[Side Chat Anchor Quote — Read-Only Ephemeral Branch]\n> {}",
            quote.replace('\n', "\n> ")
        )));
    }

    EphemeralSideChatSession {
        id: format!("side-{}-{}", parent.id, parent.messages.len()),
        parent_session_id: parent.id.clone(),
        quoted_selection: clean_quote,
        inherited_context_count: inherited_count,
        messages,
    }
}

impl EphemeralSideChatSession {
    pub fn append_side_turn(&mut self, user_prompt: impl Into<String>, reply: Option<String>) {
        let prompt = user_prompt.into();
        let combined = match &self.quoted_selection {
            Some(q) if self.messages.len() == self.inherited_context_count + 1 => {
                format!("> {}\n\n{}", q.replace('\n', "\n> "), prompt)
            }
            _ => prompt,
        };
        self.messages.push(Message::user(combined));
        if let Some(ans) = reply {
            self.messages.push(Message::assistant(ans));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appshot_automatic_routing_respects_60s_window_and_floating_companion() {
        // Within 60s -> attach to active session
        assert_eq!(
            resolve_appshot_destination(
                AppshotRoutePolicy::Automatic,
                Some("sess-42"),
                Some(100_000),
                145_000,
                false,
                true,
            ),
            AppshotRouteTarget::AttachToSession("sess-42".into())
        );

        // Stale (>60s), main window in background, floating companion visible -> side chat
        assert_eq!(
            resolve_appshot_destination(
                AppshotRoutePolicy::Automatic,
                Some("sess-42"),
                Some(100_000),
                180_000,
                false,
                true,
            ),
            AppshotRouteTarget::OpenFloatingSideChat
        );

        // Stale (>60s), main window focused -> new session
        assert_eq!(
            resolve_appshot_destination(
                AppshotRoutePolicy::Automatic,
                Some("sess-42"),
                Some(100_000),
                180_000,
                true,
                false,
            ),
            AppshotRouteTarget::CreateNewSession
        );
    }

    #[test]
    fn ephemeral_side_chat_inherits_parent_context_without_mutating_parent() {
        let mut parent = Session::new("main-1", "Refactor parser");
        parent.messages.push(Message::user("Inspect parser.rs"));
        parent
            .messages
            .push(Message::assistant("Found lifetime issue on line 48."));
        let original_len = parent.messages.len();

        let mut side = build_ephemeral_side_chat(&parent, Some("lifetime issue on line 48"), 20);
        assert_eq!(side.inherited_context_count, 2);
        side.append_side_turn(
            "Why does this lifetime fail variance?",
            Some("Because `&mut T` is invariant over `T`.".into()),
        );

        assert_eq!(parent.messages.len(), original_len);
        assert!(side.messages.len() >= 4);
    }
}
