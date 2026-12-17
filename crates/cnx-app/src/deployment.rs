//! Host deployment-policy initialization wrappers (re-exported from cnx-policy).

pub use cnx_policy::{
    default_audit_outbox_path, default_managed_policy_path, global_deployment_store,
    install_global_deployment_store, AuditDraft, AuditOutbox, AuditOutboxContext, AuditSigner,
    DeploymentPolicyStore, PolicyEnforcementState, PolicyTrustStore, TrustedPolicyKey,
};

/// Installs the process-global deployment store from the host environment:
/// `CODEX_NATIVE_MANAGED_POLICY` or the platform default managed policy path.
/// A present-but-invalid policy fails closed (locked); absence means standalone.
pub fn init_host_deployment_policy(app_name: &str) -> std::sync::Arc<DeploymentPolicyStore> {
    let store = DeploymentPolicyStore::from_host_environment(app_name);
    install_global_deployment_store(store.clone());
    store
}
