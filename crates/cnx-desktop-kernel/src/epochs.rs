//! Domain render epoch bitmasks and sub-view wakeup gate logic.
//!
//! Pure leaf module (`0` intra-crate imports) shared between `ShellKernel`
//! and independent GPUI sub-view surfaces so token streaming or PTY output
//! never triggers full-window re-renders on unrelated workbench islands.

pub const DOMAIN_COMPOSER: u8 = 1 << 0;
pub const DOMAIN_TERMINAL: u8 = 1 << 1;
pub const DOMAIN_REVIEW: u8 = 1 << 2;
pub const DOMAIN_SIDEBAR: u8 = 1 << 3;
pub const DOMAIN_TRANSCRIPT: u8 = 1 << 4;
pub const DOMAIN_SETTINGS: u8 = 1 << 5;
pub const DOMAIN_OVERLAY: u8 = 1 << 6;
pub const DOMAIN_ALL: u8 = DOMAIN_COMPOSER
    | DOMAIN_TERMINAL
    | DOMAIN_REVIEW
    | DOMAIN_SIDEBAR
    | DOMAIN_TRANSCRIPT
    | DOMAIN_SETTINGS
    | DOMAIN_OVERLAY;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DomainRenderEpochs {
    pub root_broadcast: u64,
    pub composer: u64,
    pub terminal: u64,
    pub review: u64,
    pub sidebar: u64,
    pub transcript: u64,
    pub settings: u64,
    pub overlay: u64,
}

impl DomainRenderEpochs {
    pub fn bump_mask(&mut self, mask: u8) {
        if mask & DOMAIN_COMPOSER != 0 {
            self.composer = self.composer.wrapping_add(1);
        }
        if mask & DOMAIN_TERMINAL != 0 {
            self.terminal = self.terminal.wrapping_add(1);
        }
        if mask & DOMAIN_REVIEW != 0 {
            self.review = self.review.wrapping_add(1);
        }
        if mask & DOMAIN_SIDEBAR != 0 {
            self.sidebar = self.sidebar.wrapping_add(1);
        }
        if mask & DOMAIN_TRANSCRIPT != 0 {
            self.transcript = self.transcript.wrapping_add(1);
        }
        if mask & DOMAIN_SETTINGS != 0 {
            self.settings = self.settings.wrapping_add(1);
        }
        if mask & DOMAIN_OVERLAY != 0 {
            self.overlay = self.overlay.wrapping_add(1);
        }
    }

    pub fn bump_root_broadcast(&mut self) {
        self.root_broadcast = self.root_broadcast.wrapping_add(1);
    }
}

pub fn should_wake_sub_view(
    gate_active: bool,
    root_epoch: u64,
    domain_epoch: u64,
    last_seen: &mut (u64, u64),
) -> bool {
    let current = (root_epoch, domain_epoch);
    if !gate_active {
        *last_seen = current;
        return true;
    }
    if *last_seen != current {
        *last_seen = current;
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bump_mask_advances_only_targeted_domains_and_root_broadcast_wakes_all() {
        let mut ep = DomainRenderEpochs::default();
        ep.bump_mask(DOMAIN_TRANSCRIPT | DOMAIN_COMPOSER);
        assert_eq!(ep.transcript, 1);
        assert_eq!(ep.composer, 1);
        assert_eq!(ep.review, 0);
        assert_eq!(ep.terminal, 0);
        assert_eq!(ep.sidebar, 0);
        assert_eq!(ep.settings, 0);
        assert_eq!(ep.overlay, 0);

        let mut review_seen = (0u64, 0u64);
        let mut transcript_seen = (0u64, 0u64);
        assert!(!should_wake_sub_view(
            true,
            ep.root_broadcast,
            ep.review,
            &mut review_seen
        ));
        assert!(should_wake_sub_view(
            true,
            ep.root_broadcast,
            ep.transcript,
            &mut transcript_seen
        ));
        assert!(!should_wake_sub_view(
            true,
            ep.root_broadcast,
            ep.transcript,
            &mut transcript_seen
        ));

        ep.bump_root_broadcast();
        assert!(should_wake_sub_view(
            true,
            ep.root_broadcast,
            ep.review,
            &mut review_seen
        ));
    }
}
