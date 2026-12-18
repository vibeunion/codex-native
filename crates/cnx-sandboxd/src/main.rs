#[cfg(all(target_os = "linux", not(target_env = "musl")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use anyhow::Result;
use cnx_sandboxd::{serve, DaemonConfig, DaemonState, RuntimeMode};
use std::path::PathBuf;
use tokio::net::TcpListener;
use tracing::info;

fn is_loopback_bind(addr: &str) -> bool {
    let trimmed = addr.trim();
    if let Ok(sock) = trimmed.parse::<std::net::SocketAddr>() {
        return sock.ip().is_loopback();
    }
    let host = trimmed.split(':').next().unwrap_or(trimmed);
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]"
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let bind_addr =
        std::env::var("SANDBOX_BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:7433".to_string());
    let bearer_token = std::env::var("SANDBOX_BEARER_TOKEN").unwrap_or_default();
    let data_dir = std::env::var("SANDBOX_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            cnx_protocol::paths::default_managed_data_dir()
                .map(|d| d.join("sandbox-daemon"))
                .unwrap_or_else(|| {
                    std::env::temp_dir().join(format!("cnx-sandboxd-{}", std::process::id()))
                })
        });
    let _ = std::fs::create_dir_all(&data_dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700));
    }
    let runtime = std::env::var("SANDBOX_RUNTIME")
        .map(|s| RuntimeMode::parse(&s))
        .unwrap_or(RuntimeMode::Docker);
    let default_image =
        std::env::var("SANDBOX_DEFAULT_IMAGE").unwrap_or_else(|_| "ubuntu:24.04".to_string());

    if bearer_token.trim().is_empty() {
        anyhow::ensure!(
            is_loopback_bind(&bind_addr),
            "Refusing to bind cnx-sandboxd to non-loopback address '{bind_addr}' without SANDBOX_BEARER_TOKEN"
        );
        eprintln!(
            "WARNING: SANDBOX_BEARER_TOKEN is empty (loopback-only bind). Set SANDBOX_BEARER_TOKEN before exposing externally."
        );
    }

    let listener = TcpListener::bind(&bind_addr).await?;
    info!(
        "cnx-sandboxd listening on http://{} (runtime={}, data_dir={})",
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
