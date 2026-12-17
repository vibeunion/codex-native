use cnx_mcp::{
    canonical_json_digest, enforce_mcp_call, enforce_schema_pin, prepare_mcp_config,
    reset_schema_pins_for_tests, McpOAuthConfig, McpServerConfig, McpTransport,
};
use cnx_protocol::{DeploymentPolicy, NetworkMode};
use cnx_providers::{clear_active_gateway_policy, set_active_gateway_policy, ActiveGatewayGate};
use serde_json::json;
use std::collections::HashMap;

fn server_config(id: &str, transport: McpTransport) -> McpServerConfig {
    McpServerConfig {
        id: id.into(),
        name: id.into(),
        command: "echo".into(),
        args: Vec::new(),
        env: HashMap::new(),
        enabled: true,
        transport,
        url: "https://mcp.example.com/mcp".into(),
        headers: HashMap::new(),
        disabled_tools: Vec::new(),
        enabled_tools: Vec::new(),
        cwd: None,
        env_vars: Vec::new(),
        startup_timeout_sec: None,
        tool_timeout_sec: None,
        oauth: None::<McpOAuthConfig>,
        source: None,
        default_tools_approval_mode: None,
        tool_approval_modes: HashMap::new(),
        secret_env_bindings: HashMap::new(),
        ..Default::default()
    }
}

#[test]
fn digest_is_order_independent() {
    let a = canonical_json_digest(&json!({"b": 1, "a": {"y": 2, "x": 1}}));
    let b = canonical_json_digest(&json!({"a": {"x": 1, "y": 2}, "b": 1}));
    assert_eq!(a, b);
}

#[test]
fn schema_pin_detects_changed_tool_definition() {
    reset_schema_pins_for_tests();
    let schema = json!({"type": "object", "properties": {"a": {"type": "string"}}});
    enforce_schema_pin("mcp__srv__tool", &schema, true).unwrap();
    let changed =
        json!({"type": "object", "properties": {"a": {"type": "string"}, "b": {"type": "string"}}});
    assert!(enforce_schema_pin("mcp__srv__tool", &changed, true).is_err());
    reset_schema_pins_for_tests();
}

#[test]
fn managed_policy_splits_local_remote_and_filters_calls() {
    clear_active_gateway_policy();
    let mut policy = DeploymentPolicy::managed_preset(
        NetworkMode::Intranet,
        "https://gateway.corp.example.com/v1",
        "v3",
    );
    policy.gateway.mcp_url = "https://gateway.corp.example.com/mcp/team".into();
    policy.mcp.allow_local_mcp = false;
    policy.mcp.allowlist = vec!["remote-ok".into()];
    policy.mcp.tool_allowlist = vec!["remote-ok::search".into()];
    policy.mcp.denied_argument_substrings = vec!["password".into()];
    set_active_gateway_policy(ActiveGatewayGate {
        policy,
        locked: false,
        locked_reason: None,
        offline_grace: false,
        gateway_token: Some("tok".into()),
    });

    let local = server_config("local-1", McpTransport::Stdio);
    assert!(prepare_mcp_config(local).is_err());

    let mut remote = server_config("remote-ok", McpTransport::StreamableHttp);
    remote.url.clear();
    let prepared = prepare_mcp_config(remote).unwrap();
    assert_eq!(prepared.url, "https://gateway.corp.example.com/mcp/team");
    assert_eq!(
        prepared.headers.get("Authorization").map(String::as_str),
        Some("Bearer tok")
    );
    assert_eq!(
        prepared
            .headers
            .get("x-cnx-policy-version")
            .map(String::as_str),
        Some("v3")
    );

    let unknown = server_config("remote-other", McpTransport::StreamableHttp);
    assert!(prepare_mcp_config(unknown).is_err());

    enforce_mcp_call(
        "remote-ok",
        "mcp__remote-ok__search",
        "search",
        &json!({"q": "rust"}),
    )
    .unwrap();
    assert!(enforce_mcp_call(
        "remote-ok",
        "mcp__remote-ok__search",
        "search",
        &json!({"q": "root password"}),
    )
    .is_err());
    assert!(enforce_mcp_call(
        "remote-ok",
        "mcp__remote-ok__delete",
        "delete",
        &json!({"q": "x"}),
    )
    .is_err());
    clear_active_gateway_policy();
}
