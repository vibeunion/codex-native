use anyhow::Result;
use codex_sandbox_daemon::{serve, DaemonConfig, DaemonState, RuntimeMode};
use std::path::PathBuf;
use tokio::net::TcpListener;
use tracing::info;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let bind_addr =
        std::env::var("SANDBOX_BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:7433".to_string());
    let bearer_token = std::env::var("SANDBOX_BEARER_TOKEN").unwrap_or_default();
    let data_dir = std::env::var("SANDBOX_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("codex-sandbox-daemon"));
    let runtime = std::env::var("SANDBOX_RUNTIME")
        .map(|s| RuntimeMode::parse(&s))
        .unwrap_or(RuntimeMode::Docker);
    let default_image =
        std::env::var("SANDBOX_DEFAULT_IMAGE").unwrap_or_else(|_| "ubuntu:24.04".to_string());

    if bearer_token.trim().is_empty() {
        eprintln!(
            "WARNING: SANDBOX_BEARER_TOKEN is empty; server accepts unauthenticated requests. Set SANDBOX_BEARER_TOKEN in production."
        );
    }

    let listener = TcpListener::bind(&bind_addr).await?;
    info!(
        "codex-sandbox-daemon listening on http://{} (runtime={}, data_dir={})",
        bind_addr,
        runtime.as_str(),
        data_dir.display()
    );
    let state = DaemonState::new(DaemonConfig {
        bind_addr,
        bearer_token,
        data_dir,
        runtime,
        default_image,
    });
    serve(listener, state).await
}
