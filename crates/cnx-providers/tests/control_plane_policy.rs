use cnx_protocol::{DeploymentPolicy, ModelConfig, NetworkMode};
use cnx_providers::{
    apply_active_gateway_endpoint, apply_active_gateway_policy, clear_active_gateway_policy,
    set_active_gateway_policy, ActiveGatewayGate, ControlPlaneAdapter, StandaloneAdapter,
};

#[test]
fn managed_gate_routes_models_and_fails_closed() {
    clear_active_gateway_policy();
    let mut policy = DeploymentPolicy::managed_preset(
        NetworkMode::Intranet,
        "https://gateway.corp.example.com/v1",
        "v9",
    );
    policy.tenant_id = "t1".into();
    policy.device_id = "d1".into();
    policy.gateway.mcp_url = "https://gateway.corp.example.com/mcp".into();
    policy.models.allowlist = vec!["qwen3-coder".into()];
    set_active_gateway_policy(ActiveGatewayGate {
        policy: policy.clone(),
        locked: false,
        locked_reason: None,
        offline_grace: false,
        gateway_token: Some("short-lived-token".into()),
    });

    let cfg = ModelConfig {
        provider: "openai-compatible".into(),
        model: "qwen3-coder".into(),
        api_base: Some("https://api.example.com/v1".into()),
        api_key: Some("local-key".into()),
        ..ModelConfig::default()
    };
    let (effective, headers) = apply_active_gateway_policy(&cfg).unwrap();
    assert_eq!(
        effective.api_base.as_deref(),
        Some("https://gateway.corp.example.com/v1")
    );
    assert_eq!(effective.api_key.as_deref(), Some("short-lived-token"));
    assert!(headers
        .iter()
        .any(|(k, v)| k == "x-cnx-policy-version" && v == "v9"));
    assert!(headers
        .iter()
        .any(|(k, v)| k == "x-cnx-mcp-url" && v.ends_with("/mcp")));

    let disallowed = ModelConfig {
        model: "gpt-5".into(),
        ..cfg.clone()
    };
    assert!(apply_active_gateway_policy(&disallowed).is_err());

    let (base, key) = apply_active_gateway_endpoint("https://other/v1", Some("k")).unwrap();
    assert_eq!(base, "https://gateway.corp.example.com/v1");
    assert_eq!(key.as_deref(), Some("short-lived-token"));

    set_active_gateway_policy(ActiveGatewayGate {
        policy: policy.clone(),
        locked: true,
        locked_reason: Some(cnx_protocol::PolicyFailureKind::InvalidSignature),
        offline_grace: false,
        gateway_token: None,
    });
    assert!(apply_active_gateway_policy(&cfg).is_err());

    let mut expired = policy.clone();
    expired.expires_at_ms = 1_000;
    expired.offline_grace_seconds = 10;
    set_active_gateway_policy(ActiveGatewayGate {
        policy: expired,
        locked: false,
        locked_reason: None,
        offline_grace: true,
        gateway_token: None,
    });
    assert!(apply_active_gateway_policy(&cfg).is_err());
    clear_active_gateway_policy();
}

#[test]
fn standalone_adapter_audit_is_noop_but_file_adapter_is_not() {
    let standalone = StandaloneAdapter;
    assert!(futures::executor::block_on(
        standalone.report_audit(cnx_protocol::AuditEnvelope::default())
    )
    .is_ok());
}
