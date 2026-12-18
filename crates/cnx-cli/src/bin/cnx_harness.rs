#[cfg(all(target_os = "linux", not(target_env = "musl")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use anyhow::Result;
use cnx_harness::PiHarnessServer;
use cnx_runtime::ModelConfig;
use std::path::PathBuf;

#[tokio::main]
async fn main() -> Result<()> {
    let mut workspace = std::env::var_os("PI_NATIVE_WORKSPACE")
        .or_else(|| std::env::var_os("PI_WORKSPACE"))
        .or_else(|| std::env::var_os("APP_WORKSPACE"))
        .or_else(|| std::env::var_os("CODEX_NATIVE_WORKSPACE"))
        .map(PathBuf::from)
        .unwrap_or(std::env::current_dir()?);

    let mut listen_spec: Option<String> = None;
    let mut auth_token: Option<String> = None;
    let mut model_config = ModelConfig::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--listen" => {
                listen_spec = args.next();
            }
            "--token" => {
                auth_token = args.next();
            }
            "--workspace" | "--cd" | "-C" => {
                if let Some(dir) = args.next() {
                    workspace = PathBuf::from(dir);
                }
            }
            "--model" | "-m" => {
                if let Some(model) = args.next() {
                    if !model.trim().is_empty() {
                        model_config.model = model;
                    }
                }
            }
            "--help" | "-h" => {
                eprintln!(
                    "cnx-harness [--workspace <dir>] [--model <model>] [--listen unix:/path/to.sock | tcp:127.0.0.1:7878] [--token <secret>]"
                );
                return Ok(());
            }
            _ => {}
        }
    }

    let server = PiHarnessServer::new(workspace, model_config);
    if let Some(spec) = listen_spec {
        let token = auth_token
            .or_else(|| {
                std::env::var("PI_HARNESS_TOKEN")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                use rand::Rng as _;
                let mut buf = [0u8; 32];
                rand::rng().fill_bytes(&mut buf);
                let hex: String = buf.iter().map(|b| format!("{b:02x}")).collect();
                let generated = format!("pi-{hex}");
                eprintln!("Generated local Pi harness auth token: {generated}");
                Some(generated)
            });
        if let Some(addr) = spec.strip_prefix("tcp:") {
            return server.run_tcp(addr, token).await;
        }
        #[cfg(unix)]
        if let Some(sock) = spec.strip_prefix("unix:") {
            return server
                .run_unix_socket(std::path::Path::new(sock), token)
                .await;
        }
        return server.run_tcp(&spec, token).await;
    }

    server.run_stdio().await
}
