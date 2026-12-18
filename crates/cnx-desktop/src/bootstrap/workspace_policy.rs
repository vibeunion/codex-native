use super::*;

/// Applies managed deployment-policy constraints to persisted preferences.
pub(super) fn apply_managed_preferences(
    preferences: &mut desktop_state::Preferences,
    policy: &cnx_protocol::DeploymentPolicy,
) {
    if !policy.managed {
        return;
    }
    if policy.security.force_dlp {
        preferences.dlp_guard_enabled = true;
    }
    if policy.network.mode == cnx_protocol::NetworkMode::AirGapped {
        preferences.sandbox_allow_network = false;
    }
    if policy.network.restrict_to_allow_hosts || !policy.network.allow_hosts.is_empty() {
        preferences.sandbox_allowed_domains = policy.network.allow_hosts.clone();
    }
}
