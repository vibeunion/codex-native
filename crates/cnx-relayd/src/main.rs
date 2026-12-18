#[cfg(all(target_os = "linux", not(target_env = "musl")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use anyhow::{Context, Result};
use cnx_relayd::{start_relay_server, RelayServerConfig};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

fn parse_env_config() -> Result<RelayServerConfig> {
    let bind_str = std::env::var("RELAY_BIND_ADDR")
        .unwrap_or_else(|_| format!("0.0.0.0:{}", cnx_protocol::DEFAULT_RELAYD_PORT));
    let bind_addr: SocketAddr = bind_str
        .parse()
        .with_context(|| format!("Invalid RELAY_BIND_ADDR '{bind_str}'"))?;
    let db_path = std::env::var("RELAY_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("./data/cnx-relayd.db"));
    let admin_token = std::env::var("RELAY_ADMIN_TOKEN").unwrap_or_default();
    let flush_secs = std::env::var("RELAY_WAL_FLUSH_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(10)
        .max(1);

    Ok(RelayServerConfig {
        bind_addr,
        db_path,
        admin_token,
        wal_flush_interval: Duration::from_secs(flush_secs),
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cfg = parse_env_config()?;
    if cfg.admin_token.trim().is_empty() {
        tracing::warn!(
            "RELAY_ADMIN_TOKEN is empty; /admin/v1/licenses/* issuance & renewal endpoints are disabled"
        );
    }
    let db_display = cfg.db_path.display().to_string();
    let server = start_relay_server(cfg).await?;
    tracing::info!(
        "cnx-relayd listening on http://{} (SQLite WAL ledger: {})",
        server.local_addr,
        db_display
    );

    let _ = tokio::signal::ctrl_c().await;
    tracing::info!(
        "Shutting down cnx-relayd and flushing in-memory usage counters to SQLite WAL..."
    );
    server.shutdown().await;
    Ok(())
}
