use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliLaunchPayload {
    pub workspace: Option<PathBuf>,
    pub prompt: Option<String>,
    pub url: Option<String>,
    #[serde(default)]
    pub ide_context: Option<pi_agent_core::IdeContextSnapshot>,
    #[serde(default)]
    pub new_window: bool,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub settings_section: Option<String>,
}

impl CliLaunchPayload {
    pub fn is_empty(&self) -> bool {
        self.workspace.is_none()
            && self.prompt.is_none()
            && self.url.is_none()
            && self.ide_context.is_none()
            && self.thread_id.is_none()
            && self.settings_section.is_none()
    }
}

pub fn default_ipc_socket_path() -> PathBuf {
    pi_agent_core::workspace_context::user_home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("ipc.sock")
}

#[cfg(windows)]
fn default_windows_ipc_port_path() -> PathBuf {
    pi_agent_core::workspace_context::user_home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".codex-native")
        .join("ipc.port")
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_codex_deep_link(uri: &str) -> Option<CliLaunchPayload> {
    let trimmed = uri.trim();
    let rest = if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("codex://") {
        &trimmed[8..]
    } else {
        return None;
    };
    let (path_part, query_part) = rest.split_once('?').unwrap_or((rest, ""));
    let path_trimmed = path_part.trim_matches('/');
    let (route, tail) = path_trimmed
        .split_once('/')
        .unwrap_or((path_trimmed, ""));

    let mut payload = CliLaunchPayload::default();
    match route.to_ascii_lowercase().as_str() {
        "open" => {}
        "thread" => {
            let tid = percent_decode(tail);
            if !tid.trim().is_empty() {
                payload.thread_id = Some(tid);
            }
        }
        "settings" => {
            let sec = percent_decode(tail);
            if !sec.trim().is_empty() {
                payload.settings_section = Some(sec);
            } else {
                payload.settings_section = Some("general".into());
            }
        }
        _ => return None,
    }

    for pair in query_part.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let val = percent_decode(v);
        match k.to_ascii_lowercase().as_str() {
            "workspace" | "ws" => {
                let p = PathBuf::from(val.trim());
                if !val.trim().is_empty() {
                    payload.workspace = Some(std::fs::canonicalize(&p).unwrap_or(p));
                }
            }
            "prompt" => {
                if !val.trim().is_empty() {
                    payload.prompt = Some(val);
                }
            }
            "thread" | "thread_id" => {
                if !val.trim().is_empty() {
                    payload.thread_id = Some(val);
                }
            }
            "section" | "settings" => {
                if !val.trim().is_empty() {
                    payload.settings_section = Some(val);
                }
            }
            "new_window" | "new-window" => {
                payload.new_window = matches!(val.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
            }
            _ => {}
        }
    }

    Some(payload)
}

pub fn parse_cli_launch_args<I: IntoIterator<Item = String>>(args: I) -> CliLaunchPayload {
    let mut payload = CliLaunchPayload::default();
    let mut iter = args.into_iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--new-window" {
            payload.new_window = true;
        } else if arg == "--thread" {
            if let Some(val) = iter.next() {
                if !val.trim().is_empty() {
                    payload.thread_id = Some(val);
                }
            }
        } else if let Some(val) = arg.strip_prefix("--thread=") {
            if !val.trim().is_empty() {
                payload.thread_id = Some(val.to_string());
            }
        } else if arg == "--workspace" {
            if let Some(val) = iter.next() {
                let p = PathBuf::from(&val);
                if p.exists() && p.is_dir() {
                    payload.workspace = Some(std::fs::canonicalize(&p).unwrap_or(p));
                }
            }
        } else if arg == "--prompt" || arg == "-m" {
            if let Some(val) = iter.next() {
                if !val.trim().is_empty() {
                    payload.prompt = Some(val);
                }
            }
        } else if let Some(val) = arg.strip_prefix("--prompt=") {
            if !val.trim().is_empty() {
                payload.prompt = Some(val.to_string());
            }
        } else if let Some(deep) = parse_codex_deep_link(&arg) {
            if payload.workspace.is_none() {
                payload.workspace = deep.workspace;
            }
            if payload.prompt.is_none() {
                payload.prompt = deep.prompt;
            }
            if payload.thread_id.is_none() {
                payload.thread_id = deep.thread_id;
            }
            if payload.settings_section.is_none() {
                payload.settings_section = deep.settings_section;
            }
            payload.new_window |= deep.new_window;
        } else if arg
            .split_once(':')
            .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("agentconfig"))
        {
            payload.url = Some(arg);
        } else if !arg.starts_with('-') && payload.workspace.is_none() {
            let p = PathBuf::from(&arg);
            if p.exists() && p.is_dir() {
                payload.workspace = Some(std::fs::canonicalize(&p).unwrap_or(p));
            }
        }
    }
    payload
}

#[cfg(unix)]
pub fn try_forward_to_running_instance(socket_path: &Path, payload: &CliLaunchPayload) -> bool {
    use std::io::Write;
    use std::os::unix::net::UnixStream;

    if payload.new_window || payload.is_empty() {
        return false;
    }
    let Ok(mut stream) = UnixStream::connect(socket_path) else {
        return false;
    };
    let Ok(bytes) = serde_json::to_vec(payload) else {
        return false;
    };
    stream.write_all(&bytes).is_ok() && stream.flush().is_ok()
}

#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct WindowsIpcPortFile {
    port: u16,
    token: String,
}

#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct WindowsIpcEnvelope {
    token: String,
    payload: CliLaunchPayload,
}

#[cfg(windows)]
pub fn try_forward_to_running_instance(_socket_path: &Path, payload: &CliLaunchPayload) -> bool {
    use std::io::Write;
    use std::net::TcpStream;

    if payload.new_window || payload.is_empty() {
        return false;
    }
    let port_file = default_windows_ipc_port_path();
    let Ok(raw) = std::fs::read_to_string(&port_file) else {
        return false;
    };
    let Ok(info) = serde_json::from_str::<WindowsIpcPortFile>(&raw) else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", info.port)) else {
        return false;
    };
    let envelope = WindowsIpcEnvelope {
        token: info.token,
        payload: payload.clone(),
    };
    let Ok(mut line) = serde_json::to_string(&envelope) else {
        return false;
    };
    line.push('\n');
    stream.write_all(line.as_bytes()).is_ok() && stream.flush().is_ok()
}

#[cfg(all(not(unix), not(windows)))]
pub fn try_forward_to_running_instance(_socket_path: &Path, _payload: &CliLaunchPayload) -> bool {
    false
}

#[cfg(unix)]
pub fn start_ipc_listener(
    socket_path: PathBuf,
    sender: tokio::sync::mpsc::Sender<CliLaunchPayload>,
) {
    use std::io::Read;
    use std::os::unix::net::UnixListener;

    std::thread::Builder::new()
        .name("codex-native-ipc".into())
        .spawn(move || {
            if let Some(parent) = socket_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::remove_file(&socket_path);
            let Ok(listener) = UnixListener::bind(&socket_path) else {
                return;
            };
            for stream in listener.incoming().flatten() {
                let mut reader = stream;
                let mut buf = Vec::new();
                if reader.read_to_end(&mut buf).is_ok() && !buf.is_empty() {
                    if let Ok(payload) = serde_json::from_slice::<CliLaunchPayload>(&buf) {
                        let _ = sender.blocking_send(payload);
                    }
                }
            }
        })
        .ok();
}

#[cfg(windows)]
pub fn start_ipc_listener(
    _socket_path: PathBuf,
    sender: tokio::sync::mpsc::Sender<CliLaunchPayload>,
) {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    std::thread::Builder::new()
        .name("codex-native-win-ipc".into())
        .spawn(move || {
            let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else {
                return;
            };
            let Ok(addr) = listener.local_addr() else {
                return;
            };
            let port = addr.port();
            let token = uuid::Uuid::new_v4().to_string();
            let port_file = default_windows_ipc_port_path();
            if let Some(parent) = port_file.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string(&WindowsIpcPortFile {
                port,
                token: token.clone(),
            }) {
                let _ = std::fs::write(&port_file, json);
            }
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok() && !line.trim().is_empty() {
                    if let Ok(env) = serde_json::from_str::<WindowsIpcEnvelope>(line.trim()) {
                        if env.token == token {
                            let _ = sender.blocking_send(env.payload);
                        }
                    }
                }
            }
        })
        .ok();
}

#[cfg(all(not(unix), not(windows)))]
pub fn start_ipc_listener(
    _socket_path: PathBuf,
    _sender: tokio::sync::mpsc::Sender<CliLaunchPayload>,
) {
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_args_and_forwards_over_unix_socket() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_string_lossy().into_owned();
        let parsed = parse_cli_launch_args([
            ws.clone(),
            "--prompt".into(),
            "Run cargo test".into(),
        ]);
        assert!(parsed.workspace.is_some());
        assert_eq!(parsed.prompt.as_deref(), Some("Run cargo test"));

        #[cfg(unix)]
        {
            let sock = dir.path().join("test.sock");
            let (tx, mut rx) = tokio::sync::mpsc::channel(4);
            start_ipc_listener(sock.clone(), tx);
            for _ in 0..20 {
                if sock.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            assert!(try_forward_to_running_instance(&sock, &parsed));
            let received = rx.blocking_recv().unwrap();
            assert_eq!(received.prompt.as_deref(), Some("Run cargo test"));
        }
    }
}
