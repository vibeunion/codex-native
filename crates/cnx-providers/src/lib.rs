#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod auth;
pub mod codex_config;
pub mod keychain;
pub mod local_llm;
pub mod model_capabilities;
pub mod provider;
pub mod provider_registry;
pub mod proxy;

pub use auth::{
    AccountCredential, AuthProvider, CredentialStore, ParsedCodexAccount, StoredApiKey,
};
pub use codex_config::{
    list_default_codex_profiles, load_project_codex_config, CodexDiscoveredBundle,
    CodexDiscoveredProvider, CodexProfileSpec, CodexShellEnvPolicy, ProjectCodexConfig,
};
pub use keychain::CredentialProtectionLevel;
pub use local_llm::{DiscoveredLocalModel, DiscoveredLocalProvider};
pub use model_capabilities::{
    builtin_model_capabilities, parse_reasoning_effort_token, resolve_model_capabilities,
    ModelCapabilities, VisionSupport,
};
pub use provider::{
    resolve_wire_provider, ChatRequestContext, FetchedModelInfo, LlmClient, RetryPolicy,
    WireProvider, WireStreamDecoder,
};
pub use provider_registry::{
    ChannelProfile, ChannelSource, ProviderRegistry, ProviderRegistryStore, ResolvedModelTarget,
};
pub use proxy::ProxyConfig;
