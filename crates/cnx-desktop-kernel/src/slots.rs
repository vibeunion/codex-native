//! Typed state slot registry and borrow-safe lease primitives for extracted desktop sub-crates.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::marker::PhantomData;

/// Marker trait implemented by domain UI state structs owned by desktop sub-crates.
pub trait StateSlot: 'static {
    /// Default `DomainRenderEpochs` bitmask invalidated when this slot mutates.
    const DOMAIN_MASK: u8;
}

/// Zero-sized compile-time typed handle for addressing a `StateSlot` inside `ExtensionStateSlots`.
pub struct SlotKey<S: StateSlot>(PhantomData<fn() -> S>);

impl<S: StateSlot> SlotKey<S> {
    pub const fn new() -> Self {
        Self(PhantomData)
    }

    pub const fn domain_mask(self) -> u8 {
        S::DOMAIN_MASK
    }
}

impl<S: StateSlot> Default for SlotKey<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: StateSlot> Clone for SlotKey<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: StateSlot> Copy for SlotKey<S> {}

/// Type-indexed state slot table supporting borrow-safe `lease` extraction so `&mut S`
/// can be mutated alongside sibling slots or `&mut dyn DesktopHost` without `RefCell` panics.
#[derive(Default)]
pub struct ExtensionStateSlots {
    slots: HashMap<TypeId, Box<dyn Any>>,
}

impl ExtensionStateSlots {
    pub fn new() -> Self {
        Self {
            slots: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn contains<S: StateSlot>(&self) -> bool {
        self.slots.contains_key(&TypeId::of::<S>())
    }

    pub fn insert<S: StateSlot>(&mut self, state: S) -> Option<S> {
        self.slots
            .insert(TypeId::of::<S>(), Box::new(state))
            .and_then(|prev| prev.downcast::<S>().ok().map(|b| *b))
    }

    pub fn get<S: StateSlot>(&self) -> Option<&S> {
        self.slots.get(&TypeId::of::<S>())?.downcast_ref::<S>()
    }

    pub fn get_by_key<S: StateSlot>(&self, _key: SlotKey<S>) -> Option<&S> {
        self.get::<S>()
    }

    pub fn get_mut<S: StateSlot>(&mut self) -> Option<&mut S> {
        self.slots.get_mut(&TypeId::of::<S>())?.downcast_mut::<S>()
    }

    pub fn get_or_insert_with<S: StateSlot>(&mut self, init: impl FnOnce() -> S) -> &mut S {
        self.slots
            .entry(TypeId::of::<S>())
            .or_insert_with(|| Box::new(init()))
            .downcast_mut::<S>()
            .expect("typed state slot invariant")
    }

    pub fn remove<S: StateSlot>(&mut self) -> Option<S> {
        self.slots
            .remove(&TypeId::of::<S>())?
            .downcast::<S>()
            .ok()
            .map(|b| *b)
    }

    /// Temporarily extracts `S` from the slot map so `f` receives disjoint `&mut S` and
    /// `&mut ExtensionStateSlots` references, restoring `S` once `f` returns.
    pub fn lease<S: StateSlot, R>(&mut self, f: impl FnOnce(&mut S, &mut Self) -> R) -> Option<R> {
        let mut boxed = self.slots.remove(&TypeId::of::<S>())?;
        let state = boxed
            .downcast_mut::<S>()
            .expect("typed state slot invariant");
        let out = f(state, self);
        // Preserve any fresh replacement inserted during `f`; otherwise restore the leased box.
        self.slots.entry(TypeId::of::<S>()).or_insert(boxed);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epochs::{DOMAIN_REVIEW, DOMAIN_TERMINAL};

    #[derive(Debug, PartialEq, Eq)]
    struct DummyReviewSlot {
        selected_pr: Option<u64>,
    }

    impl StateSlot for DummyReviewSlot {
        const DOMAIN_MASK: u8 = DOMAIN_REVIEW;
    }

    #[derive(Debug, PartialEq, Eq)]
    struct DummyTerminalSlot {
        active_tabs: usize,
    }

    impl StateSlot for DummyTerminalSlot {
        const DOMAIN_MASK: u8 = DOMAIN_TERMINAL;
    }

    #[test]
    fn typed_state_slots_insert_get_lease_disjoint_siblings_and_remove() {
        const REVIEW_KEY: SlotKey<DummyReviewSlot> = SlotKey::new();
        assert_eq!(REVIEW_KEY.domain_mask(), DOMAIN_REVIEW);

        let mut store = ExtensionStateSlots::new();
        assert!(store.is_empty());
        assert!(store
            .insert(DummyReviewSlot {
                selected_pr: Some(42)
            })
            .is_none());
        store.insert(DummyTerminalSlot { active_tabs: 2 });
        assert_eq!(store.len(), 2);
        assert_eq!(
            store.get_by_key(REVIEW_KEY),
            Some(&DummyReviewSlot {
                selected_pr: Some(42)
            })
        );

        // Mutate `DummyReviewSlot` while simultaneously reading/mutating sibling `DummyTerminalSlot`.
        let summary = store
            .lease::<DummyReviewSlot, _>(|review, rest| {
                review.selected_pr = Some(108);
                let term = rest
                    .get_mut::<DummyTerminalSlot>()
                    .expect("sibling slot remains accessible during lease");
                term.active_tabs += 1;
                (review.selected_pr, term.active_tabs)
            })
            .expect("review slot leased");

        assert_eq!(summary, (Some(108), 3));
        assert_eq!(
            store.get::<DummyReviewSlot>().unwrap().selected_pr,
            Some(108)
        );
        assert_eq!(store.get::<DummyTerminalSlot>().unwrap().active_tabs, 3);

        let removed = store.remove::<DummyReviewSlot>();
        assert_eq!(
            removed,
            Some(DummyReviewSlot {
                selected_pr: Some(108)
            })
        );
        assert!(!store.contains::<DummyReviewSlot>());
        assert_eq!(store.len(), 1);
    }
}
