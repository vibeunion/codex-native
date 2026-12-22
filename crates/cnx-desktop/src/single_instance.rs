use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliLaunchPayload {
    pub workspace: Option<PathBuf>,
    pub prompt: Option<String>,
    pub url: Option<String>,
    #[serde(default)]
    pub ide_context: Option<cnx_runtime::IdeContextSnapshot>,
    #[serde(default)]
    pub new_window: bool,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub settings_section: Option<String>,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub file_line: Option<usize>,
    #[serde(default)]
    pub pr_number: Option<u64>,
    #[serde(default)]
    pub attach_to_session: bool,
}

impl CliLaunchPayload {
    pub fn is_empty(&self) -> bool {
        self.workspace.is_none()
            && self.prompt.is_none()
            && self.url.is_none()
            && self.ide_context.is_none()
            && self.thread_id.is_none()
            && self.settings_section.is_none()
            && self.file_path.is_none()
            && self.pr_number.is_none()
    }
}

fn scoped_ipc_base_dir() -> PathBuf {
    if let Some(home) = cnx_runtime::workspace_context::user_home_dir() {
        return home.join(format!(".{}", cnx_runtime::AppIdentity::compiled_slug()));
    }
    let dir = std::env::temp_dir().join(format!("codex-native-ipc-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    dir
}

pub fn default_ipc_socket_path() -> PathBuf {
    scoped_ipc_base_dir().join("ipc.sock")
}

#[cfg(windows)]
fn default_windows_ipc_port_path() -> PathBuf {
    scoped_ipc_base_dir().join("ipc.port")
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
    let rest = if trimmed
        .as_bytes()
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"codex://"))
    {
        &trimmed[8..]
    } else {
        return None;
    };
    let (path_part, query_part) = rest.split_once('?').unwrap_or((rest, ""));
    let path_trimmed = path_part.trim_matches('/');
    let (route, tail) = path_trimmed.split_once('/').unwrap_or((path_trimmed, ""));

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
        "file" => {
            let decoded = percent_decode(tail);
            if !decoded.trim().is_empty() {
                payload.file_path = Some(decoded.trim().to_string());
            }
        }
        "attach" => {
            payload.attach_to_session = true;
            let decoded = percent_decode(tail);
            if !decoded.trim().is_empty() {
                payload.file_path = Some(decoded.trim().to_string());
            }
        }
        "pr" => {
            let decoded = percent_decode(tail);
            if let Ok(num) = decoded.trim().parse::<u64>() {
                payload.pr_number = Some(num);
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
            "path" | "file" => {
                if !val.trim().is_empty() {
                    payload.file_path = Some(val.trim().to_string());
                }
            }
            "line" => {
                if let Ok(ln) = val.trim().parse::<usize>() {
                    if ln > 0 {
                        payload.file_line = Some(ln);
                    }
                }
            }
            "pr" | "number" | "id" => {
                if route.eq_ignore_ascii_case("pr") {
                    if let Ok(num) = val.trim().parse::<u64>() {
                        payload.pr_number = Some(num);
                    }
                }
            }
            "attach" => {
                payload.attach_to_session =
                    matches!(val.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
            }
            "new_window" | "new-window" => {
                payload.new_window =
                    matches!(val.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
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
        if arg == "--attach" {
            payload.attach_to_session = true;
        } else if arg == "--attach-file" {
            if let Some(val) = iter.next() {
                if !val.trim().is_empty() {
                    payload.file_path = Some(val);
                    payload.attach_to_session = true;
                }
            }
        } else if arg == "--new-window" {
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
            if payload.file_path.is_none() {
                payload.file_path = deep.file_path;
                payload.file_line = deep.file_line;
            }
            if payload.pr_number.is_none() {
                payload.pr_number = deep.pr_number;
            }
            payload.new_window |= deep.new_window;
            payload.attach_to_session |= deep.attach_to_session;
        } else if arg
            .split_once(':')
            .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("agentconfig"))
        {
            payload.url = Some(arg);
        } else if !arg.starts_with('-') {
            let p = PathBuf::from(&arg);
            if p.exists() && p.is_dir() && payload.workspace.is_none() {
                payload.workspace = Some(std::fs::canonicalize(&p).unwrap_or(p));
            } else if p.exists() && p.is_file() && payload.file_path.is_none() {
                let resolved = std::fs::canonicalize(&p).unwrap_or(p);
                payload.file_path = Some(resolved.to_string_lossy().to_string());
                payload.attach_to_session = true;
            }
        }
    }
    payload
}

pub fn is_single_instance_ipc_disabled() -> bool {
    std::env::var_os("CNX_DISABLE_SINGLE_INSTANCE_IPC").is_some_and(|v| {
        let s = v.to_string_lossy();
        matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
    })
}

#[cfg(unix)]
pub fn try_forward_to_running_instance(socket_path: &Path, payload: &CliLaunchPayload) -> bool {
    use std::io::Write;
    use std::os::unix::net::UnixStream;

    if is_single_instance_ipc_disabled() || payload.new_window {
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

    if is_single_instance_ipc_disabled() || payload.new_window {
        return false;
    }
    let port_file = default_windows_ipc_port_path();
    let Ok(meta) = std::fs::symlink_metadata(&port_file) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 4096 {
        return false;
    }
    let Ok(raw) = crate::execution::read_file_utf8_bounded(&port_file, 4096) else {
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

    if is_single_instance_ipc_disabled() {
        return;
    }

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
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));
            }
            const MAX_IPC_PAYLOAD_BYTES: u64 = 64 * 1024;
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut reader = stream.take(MAX_IPC_PAYLOAD_BYTES + 1);
                let mut buf = Vec::new();
                if reader.read_to_end(&mut buf).is_ok()
                    && !buf.is_empty()
                    && (buf.len() as u64) <= MAX_IPC_PAYLOAD_BYTES
                {
                    if let Ok(payload) = serde_json::from_slice::<CliLaunchPayload>(&buf) {
                        let _ = sender.try_send(payload);
                    }
                }
            }
        })
        .ok();
}

#[cfg(any(windows, test))]
fn generate_ipc_token() -> String {
    use rand::Rng as _;
    let mut buf = [0u8; 32];
    rand::rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(windows)]
pub fn start_ipc_listener(
    _socket_path: PathBuf,
    sender: tokio::sync::mpsc::Sender<CliLaunchPayload>,
) {
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;

    if is_single_instance_ipc_disabled() {
        return;
    }

    fn constant_time_str_eq(a: &str, b: &str) -> bool {
        let (a, b) = (a.as_bytes(), b.as_bytes());
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&x, &y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }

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
            let token = generate_ipc_token();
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
            const MAX_WIN_IPC_LINE_BYTES: u64 = 64 * 1024;
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut reader = BufReader::new(stream.take(MAX_WIN_IPC_LINE_BYTES + 1));
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok()
                    && (line.len() as u64) <= MAX_WIN_IPC_LINE_BYTES
                    && !line.trim().is_empty()
                {
                    if let Ok(env) = serde_json::from_str::<WindowsIpcEnvelope>(line.trim()) {
                        if constant_time_str_eq(&env.token, &token) {
                            let _ = sender.try_send(env.payload);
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
        let parsed =
            parse_cli_launch_args([ws.clone(), "--prompt".into(), "Run cargo test".into()]);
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
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }
            assert!(try_forward_to_running_instance(&sock, &parsed));
            let received = rx.blocking_recv().unwrap();
            assert_eq!(received.prompt.as_deref(), Some("Run cargo test"));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn forwards_bare_launch_to_running_instance() {
        use tokio::time::{sleep, timeout, Duration};

        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("bare.sock");
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        start_ipc_listener(sock.clone(), tx);
        let bare = CliLaunchPayload::default();
        timeout(Duration::from_secs(2), async {
            while !try_forward_to_running_instance(&sock, &bare) {
                sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("IPC listener did not accept a bare launch");
        let received = timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("IPC listener did not deliver the launch");
        assert_eq!(received, Some(bare));
        let separate = parse_cli_launch_args(["--new-window".to_string()]);
        assert!(!try_forward_to_running_instance(&sock, &separate));
    }

    #[test]
    fn parses_file_and_pr_deep_links() {
        let f = parse_codex_deep_link("codex://file?path=src%2Flib.rs&line=42").unwrap();
        assert_eq!(f.file_path.as_deref(), Some("src/lib.rs"));
        assert_eq!(f.file_line, Some(42));
        assert!(!f.is_empty());

        let f2 =
            parse_codex_deep_link("codex://file/crates/cnx-desktop/src/main.rs?line=7").unwrap();
        assert_eq!(
            f2.file_path.as_deref(),
            Some("crates/cnx-desktop/src/main.rs")
        );
        assert_eq!(f2.file_line, Some(7));

        let pr = parse_codex_deep_link("codex://pr/123").unwrap();
        assert_eq!(pr.pr_number, Some(123));
        assert!(!pr.is_empty());

        let pr2 = parse_codex_deep_link("codex://pr?number=456").unwrap();
        assert_eq!(pr2.pr_number, Some(456));
    }

    #[test]
    fn generates_unique_hex_ipc_tokens() {
        let a = generate_ipc_token();
        let b = generate_ipc_token();
        assert_eq!(a.len(), 64);
        assert_eq!(b.len(), 64);
        assert!(a.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')));
        assert_ne!(a, b);
    }

    #[test]
    fn parse_codex_deep_link_does_not_panic_on_non_ascii_windows_paths() {
        assert!(parse_codex_deep_link(r"D:\测试项目").is_none());
        assert!(parse_codex_deep_link(r"C:\项目\报告.docx").is_none());
        assert!(parse_codex_deep_link("中文路径测试").is_none());
        let parsed = parse_cli_launch_args([r"D:\测试项目".to_string()]);
        assert!(parsed.url.is_none());
    }
}
