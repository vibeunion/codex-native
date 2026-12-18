#[cfg(all(target_os = "linux", not(target_env = "musl")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use anyhow::Result;
use cnx_harness::CodexHarnessServer;
use cnx_runtime::ModelConfig;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
struct CodexHarnessCliOptions {
    workspace: PathBuf,
    model_override: Option<String>,
    listen_spec: Option<String>,
    auth_token: Option<String>,
    show_help: bool,
}

fn parse_codex_harness_args<I>(default_workspace: PathBuf, args: I) -> CodexHarnessCliOptions
where
    I: IntoIterator<Item = String>,
{
    let mut opts = CodexHarnessCliOptions {
        workspace: default_workspace,
        model_override: None,
        listen_spec: None,
        auth_token: None,
        show_help: false,
    };
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--listen" => {
                opts.listen_spec = iter.next();
            }
            "--token" => {
                opts.auth_token = iter.next();
            }
            "--workspace" | "--cd" | "-C" => {
                if let Some(dir) = iter.next() {
                    if !dir.trim().is_empty() {
                        opts.workspace = PathBuf::from(dir);
                    }
                }
            }
            "--model" | "-m" => {
                if let Some(model) = iter.next() {
                    if !model.trim().is_empty() {
                        opts.model_override = Some(model);
                    }
                }
            }
            "--help" | "-h" => {
                opts.show_help = true;
            }
            _ => {}
        }
    }
    opts
}

#[tokio::main]
async fn main() -> Result<()> {
    let default_workspace = std::env::var_os("CODEX_NATIVE_WORKSPACE")
        .or_else(|| std::env::var_os("APP_WORKSPACE"))
        .map(PathBuf::from)
        .unwrap_or(std::env::current_dir()?);

    let opts = parse_codex_harness_args(default_workspace, std::env::args().skip(1));
    if opts.show_help {
        eprintln!(
            "codex-harness [--workspace <dir>] [--model <model>] [--listen unix:/path/to.sock | tcp:127.0.0.1:7878] [--token <secret>]"
        );
        return Ok(());
    }

    let mut model_config = ModelConfig::default();
    if let Some(model) = opts.model_override {
        model_config.model = model;
    }

    let server = CodexHarnessServer::new(opts.workspace, model_config);
    if let Some(spec) = opts.listen_spec {
        let token = opts
            .auth_token
            .or_else(|| {
                std::env::var("CODEX_HARNESS_TOKEN")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                use rand::Rng as _;
                let mut buf = [0u8; 32];
                rand::rng().fill_bytes(&mut buf);
                let hex: String = buf.iter().map(|b| format!("{b:02x}")).collect();
                let generated = format!("cdx-{hex}");
                eprintln!("Generated local harness auth token: {generated}");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_workspace_model_listen_and_token_flags() {
        let parsed = parse_codex_harness_args(
            PathBuf::from("/default"),
            [
                "-C",
                "/tmp/proj",
                "--model",
                "gpt-5.4",
                "--listen",
                "tcp:127.0.0.1:7878",
                "--token",
                "sec-1",
            ]
            .into_iter()
            .map(str::to_string),
        );
        assert_eq!(parsed.workspace, PathBuf::from("/tmp/proj"));
        assert_eq!(parsed.model_override.as_deref(), Some("gpt-5.4"));
        assert_eq!(parsed.listen_spec.as_deref(), Some("tcp:127.0.0.1:7878"));
        assert_eq!(parsed.auth_token.as_deref(), Some("sec-1"));
        assert!(!parsed.show_help);
    }
}
