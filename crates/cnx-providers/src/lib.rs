#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod auth;
pub mod ccswitch;
pub mod codex_config;
pub mod control_plane;
pub mod keychain;
pub mod local_llm;
pub mod model_capabilities;
pub mod provider;
pub mod provider_registry;
pub mod proxy;
pub mod quota_otel;

pub use auth::{
    AccountCredential, AuthProvider, CredentialStore, ParsedCodexAccount, StoredApiKey,
};
pub use ccswitch::{
    parse_ccswitch_codex_link, CcswitchCodexProvider, CcswitchImportOutcome, CcswitchLinkError,
    CcswitchWarning,
};
pub use codex_config::{
    list_default_codex_profiles, load_project_codex_config, CodexDiscoveredBundle,
    CodexDiscoveredProvider, CodexProfileSpec, CodexShellEnvPolicy, ProjectCodexConfig,
};
pub use control_plane::{
    active_gateway_policy, apply_active_gateway_endpoint, apply_active_gateway_policy,
    clear_active_gateway_policy, set_active_gateway_policy, ActiveGatewayGate, ControlPlaneAdapter,
    ControlPlaneError, ControlPlaneResult, ElygateAdapter, StandaloneAdapter,
};
pub use keychain::CredentialProtectionLevel;
pub use local_llm::{DiscoveredLocalModel, DiscoveredLocalProvider};
pub use model_capabilities::{
    builtin_model_capabilities, format_token_count_badge, parse_reasoning_effort_token,
    resolve_model_capabilities, resolve_model_capabilities_with_layer, ModelCapabilities,
    ModelMetadataLayer, VisionSupport,
};
pub use provider::wire::{
    endpoint_is_amazon_bedrock, endpoint_is_google_vertex, endpoint_supports_openai_service_tier,
    endpoint_supports_persistent_prompt_cache,
};
pub use provider::{
    filter_active_gateway_models, is_non_chat_utility_model_id, is_superseded_gateway_model,
    resolve_wire_provider, should_exclude_raw_model_entry, ChatRequestContext, FetchedModelInfo,
    LlmClient, ModelProbeErrorKind, ModelProbeResult, RetryPolicy, WireProvider, WireStreamDecoder,
};
pub use provider_registry::{
    BakedProviderSeed, ChannelProfile, ChannelSource, ProviderRegistry, ProviderRegistryStore,
    ResolvedModelTarget,
};
pub use proxy::ProxyConfig;
pub use quota_otel::{
    build_otlp_json_payload, build_otlp_traces_endpoint, build_quota_pause_schedule,
    classify_provider_quota_error, export_otlp_turn_telemetry, parse_quota_reset_delay_secs,
    OtlpTurnSpan, ProviderQuotaDiagnosis, ProviderQuotaLimitKind, QuotaPauseSchedule,
};
