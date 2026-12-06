use crate::desktop_state::{SavedDesktop, Store};
use crate::fts_index::FtsIndex;
use crate::task_state::reconcile_interrupted_tools;
use pi_agent_core::{Session, TranscriptSearchHit};
use std::path::Path;

/// UI-free application service facade backing desktop and headless clients.
pub struct AppService {
    store: Store,
}

impl AppService {
    pub fn for_workspace(workspace: &Path) -> Self {
        Self {
            store: Store::for_workspace(workspace),
        }
    }

    pub fn with_store(store: Store) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn load_desktop(&self) -> anyhow::Result<SavedDesktop> {
        self.store.load()
    }

    pub fn save_desktop(&self, state: &SavedDesktop) -> anyhow::Result<()> {
        self.store.save(state)
    }

    pub fn search_sessions_fts(
        fts: &FtsIndex,
        query: &str,
        limit: usize,
    ) -> Vec<TranscriptSearchHit> {
        fts.search(query, limit)
    }

    pub fn reconcile_session_tools(session: &mut Session) {
        reconcile_interrupted_tools(&mut session.messages);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::Preferences;
    use pi_agent_core::{Message, ToolCall};

    #[test]
    fn app_service_roundtrips_state_and_reconciles_interrupted_tools() {
        let dir = tempfile::tempdir().expect("tempdir");
        let service = AppService::with_store(Store::for_path(dir.path().join("desktop.json")));

        let mut session = Session::new("s-app-1", "Service Test");
        let mut assistant = Message::assistant("");
        assistant.tool_calls = Some(vec![ToolCall {
            id: "call-1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "echo ok"}),
        }]);
        session.messages.push(assistant);

        AppService::reconcile_session_tools(&mut session);
        assert_eq!(session.messages.len(), 2);
        assert!(session.messages[1]
            .tool_result
            .as_ref()
            .is_some_and(|r| r.is_error && r.tool_call_id == "call-1"));

        let mut saved = SavedDesktop {
            preferences: Preferences::default(),
            active_id: session.id.clone(),
            ..Default::default()
        };
        saved.sessions.insert(session.id.clone(), session);
        service.save_desktop(&saved).unwrap();

        let reloaded = service.load_desktop().unwrap();
        assert_eq!(reloaded.active_id, "s-app-1");
        assert_eq!(reloaded.sessions["s-app-1"].messages.len(), 2);
    }
}
