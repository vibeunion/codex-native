//! Floating `rounded-2xl` (`16px`) Toast Stack state model.
//!
//! Strict leaf module (`0` intra-crate imports) so any subsystem (`bootstrap`,
//! `settings`, `workbench`, `panels`, `interactions`) can enqueue or prune
//! non-shifting notifications without introducing module cycles.

pub const DEFAULT_TOAST_DURATION_MS: i64 = 4_200;
pub const MAX_VISIBLE_TOASTS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Info,
    #[allow(dead_code)]
    Warning,
    #[allow(dead_code)]
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastEntry {
    pub id: u64,
    pub kind: ToastKind,
    pub title: String,
    pub detail: Option<String>,
    pub created_at_ms: i64,
    pub duration_ms: i64,
}

impl ToastEntry {
    pub fn expires_at_ms(&self) -> i64 {
        self.created_at_ms.saturating_add(self.duration_ms.max(800))
    }
}

#[derive(Clone, Debug, Default)]
pub struct ToastStack {
    next_id: u64,
    entries: Vec<ToastEntry>,
}

impl ToastStack {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            entries: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[ToastEntry] {
        &self.entries
    }

    pub fn push(
        &mut self,
        kind: ToastKind,
        title: impl Into<String>,
        detail: Option<String>,
        now_ms: i64,
    ) -> u64 {
        self.push_with_duration(kind, title, detail, now_ms, DEFAULT_TOAST_DURATION_MS)
    }

    pub fn push_with_duration(
        &mut self,
        kind: ToastKind,
        title: impl Into<String>,
        detail: Option<String>,
        now_ms: i64,
        duration_ms: i64,
    ) -> u64 {
        let title = title.into().trim().to_string();
        let detail = detail
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        self.prune_expired(now_ms);

        // Deduplicate identical live toasts by refreshing timestamp and moving to newest slot.
        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.kind == kind && e.title == title && e.detail == detail)
        {
            let mut existing = self.entries.remove(pos);
            existing.created_at_ms = now_ms;
            existing.duration_ms = duration_ms.max(800);
            let id = existing.id;
            self.entries.push(existing);
            return id;
        }

        if self.next_id == 0 {
            self.next_id = 1;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);

        self.entries.push(ToastEntry {
            id,
            kind,
            title,
            detail,
            created_at_ms: now_ms,
            duration_ms: duration_ms.max(800),
        });

        while self.entries.len() > MAX_VISIBLE_TOASTS {
            self.entries.remove(0);
        }

        id
    }

    pub fn dismiss(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        self.entries.len() != before
    }

    pub fn prune_expired(&mut self, now_ms: i64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.expires_at_ms() > now_ms);
        self.entries.len() != before
    }

    pub fn next_expiry_delay_ms(&self, now_ms: i64) -> Option<u64> {
        self.entries
            .iter()
            .map(|entry| entry.expires_at_ms().saturating_sub(now_ms).max(1) as u64)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::{ToastKind, ToastStack, DEFAULT_TOAST_DURATION_MS, MAX_VISIBLE_TOASTS};

    #[test]
    fn toast_stack_deduplicates_identical_active_messages() {
        let mut stack = ToastStack::new();
        let id1 = stack.push(ToastKind::Success, "Saved settings", None, 1_000);
        let id2 = stack.push(ToastKind::Success, "Saved settings", None, 2_500);
        assert_eq!(id1, id2);
        assert_eq!(stack.entries().len(), 1);
        assert_eq!(stack.entries()[0].created_at_ms, 2_500);
    }

    #[test]
    fn toast_stack_caps_visible_entries_and_prunes_expired() {
        let mut stack = ToastStack::new();
        for idx in 0..(MAX_VISIBLE_TOASTS + 2) {
            stack.push(
                ToastKind::Info,
                format!("Notice #{idx}"),
                None,
                (idx as i64) * 100,
            );
        }
        assert_eq!(stack.entries().len(), MAX_VISIBLE_TOASTS);
        assert_eq!(stack.entries()[0].title, "Notice #2");

        let removed = stack.prune_expired(200 + DEFAULT_TOAST_DURATION_MS + 1);
        assert!(removed);
        assert_eq!(stack.entries().len(), MAX_VISIBLE_TOASTS - 1);
    }

    #[test]
    fn toast_stack_supports_manual_dismiss_and_next_expiry_delay() {
        let mut stack = ToastStack::new();
        let id = stack.push_with_duration(ToastKind::Warning, "Hook untrusted", None, 5_000, 3_000);
        assert_eq!(stack.next_expiry_delay_ms(6_000), Some(2_000));
        assert!(stack.dismiss(id));
        assert!(stack.is_empty());
        assert_eq!(stack.next_expiry_delay_ms(6_000), None);
    }
}
