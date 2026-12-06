use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListeningPortEntry {
    pub port: u16,
    pub pid: u32,
    pub process_name: String,
    pub bind_addr: String,
}

pub fn parse_lsof_listen_output(raw: &str) -> Vec<ListeningPortEntry> {
    let mut out = Vec::new();
    let mut seen: HashSet<(u16, u32)> = HashSet::new();
    for line in raw.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 9 {
            continue;
        }
        let process_name = cols[0].replace("\\x20", " ");
        let Ok(pid) = cols[1].parse::<u32>() else {
            continue;
        };
        let Some(name_col) = cols.iter().rev().find(|c| c.contains(':')).copied() else {
            continue;
        };
        let endpoint = name_col.trim_end_matches("(LISTEN)").trim();
        let Some((addr_part, port_part)) = endpoint.rsplit_once(':') else {
            continue;
        };
        let Ok(port) = port_part.parse::<u16>() else {
            continue;
        };
        if seen.insert((port, pid)) {
            out.push(ListeningPortEntry {
                port,
                pid,
                process_name,
                bind_addr: addr_part.to_string(),
            });
        }
    }
    out.sort_by(|a, b| a.port.cmp(&b.port).then_with(|| a.pid.cmp(&b.pid)));
    out
}

pub fn parse_netstat_listen_output(raw: &str) -> Vec<ListeningPortEntry> {
    let mut out = Vec::new();
    let mut seen: HashSet<(u16, u32)> = HashSet::new();
    for line in raw.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 || !cols[0].eq_ignore_ascii_case("TCP") {
            continue;
        }
        if !cols[3].eq_ignore_ascii_case("LISTENING") {
            continue;
        }
        let Some((addr_part, port_part)) = cols[1].rsplit_once(':') else {
            continue;
        };
        let Ok(port) = port_part.parse::<u16>() else {
            continue;
        };
        let Ok(pid) = cols[4].parse::<u32>() else {
            continue;
        };
        if seen.insert((port, pid)) {
            out.push(ListeningPortEntry {
                port,
                pid,
                process_name: format!("pid-{pid}"),
                bind_addr: addr_part.to_string(),
            });
        }
    }
    out.sort_by(|a, b| a.port.cmp(&b.port).then_with(|| a.pid.cmp(&b.pid)));
    out
}

pub fn discover_local_listening_ports() -> Vec<ListeningPortEntry> {
    #[cfg(unix)]
    {
        if let Ok(out) = super::run_command_bounded(
            "lsof",
            &["-nP", "-iTCP", "-sTCP:LISTEN"],
            None,
            std::time::Duration::from_secs(5),
            256 * 1024,
        ) {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                return parse_lsof_listen_output(&text);
            }
        }
        Vec::new()
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = std::process::Command::new("netstat");
        cmd.args(["-ano", "-p", "tcp"])
            .creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = super::run_std_command_bounded(
            &mut cmd,
            "netstat",
            std::time::Duration::from_secs(5),
            256 * 1024,
        ) {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                return parse_netstat_listen_output(&text);
            }
        }
        Vec::new()
    }
}

pub fn terminate_local_pid(pid: u32) -> anyhow::Result<()> {
    anyhow::ensure!(
        pid > 1 && i32::try_from(pid).is_ok(),
        "Refusing to terminate invalid PID {pid}"
    );
    anyhow::ensure!(
        pid != std::process::id(),
        "Refusing to terminate current process"
    );
    #[cfg(unix)]
    {
        let pid_str = pid.to_string();
        let out = super::run_command_bounded(
            "kill",
            &["-TERM", &pid_str],
            None,
            std::time::Duration::from_secs(5),
            64 * 1024,
        )?;
        anyhow::ensure!(
            out.status.success(),
            "Failed to stop PID {pid}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(())
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let pid_str = pid.to_string();
        let mut cmd = std::process::Command::new("taskkill");
        cmd.args(["/PID", &pid_str, "/F"])
            .creation_flags(CREATE_NO_WINDOW);
        let out = super::run_std_command_bounded(
            &mut cmd,
            "taskkill",
            std::time::Duration::from_secs(5),
            64 * 1024,
        )?;
        anyhow::ensure!(
            out.status.success(),
            "Failed to stop PID {pid}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalContainerInfo {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: String,
}

pub fn parse_docker_ps_json_lines(raw: &str) -> Vec<LocalContainerInfo> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let id = v
            .get("ID")
            .or_else(|| v.get("Id"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .chars()
            .take(12)
            .collect::<String>();
        if id.is_empty() {
            continue;
        }
        let name = v
            .get("Names")
            .and_then(|x| {
                x.as_str().map(str::to_string).or_else(|| {
                    x.as_array().map(|arr| {
                        arr.iter()
                            .filter_map(|e| e.as_str())
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                })
            })
            .unwrap_or_default()
            .trim_start_matches('/')
            .to_string();
        let image = v
            .get("Image")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let state = v
            .get("State")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let status = v
            .get("Status")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let ports = v
            .get("Ports")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        out.push(LocalContainerInfo {
            name: if name.is_empty() { id.clone() } else { name },
            id,
            image,
            state,
            status,
            ports,
        });
    }
    out
}

fn validate_container_args<'a>(
    runtime: &str,
    id: &'a str,
) -> anyhow::Result<(&'static str, &'a str)> {
    let rt = match runtime.trim() {
        "docker" => "docker",
        "podman" => "podman",
        other => anyhow::bail!("Unsupported container runtime: {other}"),
    };
    let clean_id = id.trim();
    anyhow::ensure!(
        !clean_id.is_empty()
            && !clean_id.starts_with('-')
            && clean_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')),
        "Invalid container id: {clean_id}"
    );
    Ok((rt, clean_id))
}

pub fn list_local_containers() -> anyhow::Result<(String, Vec<LocalContainerInfo>)> {
    let rt = cnx_sandbox::container_runtime::detect_container_runtime()
        .ok_or_else(|| anyhow::anyhow!("Neither docker nor podman was found on PATH"))?;
    let out = super::run_command_bounded(
        rt,
        &["ps", "-a", "--format", "{{json .}}"],
        None,
        std::time::Duration::from_secs(10),
        512 * 1024,
    )?;
    anyhow::ensure!(
        out.status.success(),
        "{rt} ps failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let raw = String::from_utf8_lossy(&out.stdout);
    Ok((rt.to_string(), parse_docker_ps_json_lines(&raw)))
}

pub fn fetch_container_logs_tail(runtime: &str, id: &str, lines: usize) -> anyhow::Result<String> {
    let (rt, clean_id) = validate_container_args(runtime, id)?;
    let tail_arg = lines.clamp(10, 400).to_string();
    let out = super::run_command_bounded(
        rt,
        &["logs", "--tail", &tail_arg, clean_id],
        None,
        std::time::Duration::from_secs(10),
        512 * 1024,
    )?;
    let mut combined = String::from_utf8_lossy(&out.stdout).to_string();
    let err_txt = String::from_utf8_lossy(&out.stderr);
    if !err_txt.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&err_txt);
    }
    anyhow::ensure!(
        out.status.success() || !combined.trim().is_empty(),
        "Failed to read logs"
    );
    if combined.len() > 24_000 {
        let mut start = combined.len() - 24_000;
        while start < combined.len() && !combined.is_char_boundary(start) {
            start += 1;
        }
        return Ok(format!("... (trimmed)\n{}", &combined[start..]));
    }
    Ok(combined)
}

pub fn control_local_container(runtime: &str, id: &str, action: &str) -> anyhow::Result<String> {
    let (rt, clean_id) = validate_container_args(runtime, id)?;
    let verb = match action.trim() {
        "start" => "start",
        "stop" => "stop",
        "restart" => "restart",
        other => anyhow::bail!("Unsupported container action: {other}"),
    };
    let out = super::run_command_bounded(
        rt,
        &[verb, clean_id],
        None,
        std::time::Duration::from_secs(20),
        64 * 1024,
    )?;
    anyhow::ensure!(
        out.status.success(),
        "{rt} {verb} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(format!("{rt} {verb} {clean_id}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalHttpRequestSpec {
    pub method: String,
    pub url: String,
    pub headers_raw: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalHttpResponseView {
    pub status: u16,
    pub status_text: String,
    pub elapsed_ms: u64,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub truncated: bool,
}

pub fn parse_http_header_lines(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() && !key.chars().any(char::is_whitespace) {
                out.push((key.to_string(), val.to_string()));
            }
        }
    }
    out
}

pub fn format_http_response_body(raw: &str, max_bytes: usize) -> (String, bool) {
    let trimmed = raw.trim();
    let pretty = if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|v| serde_json::to_string_pretty(&v).ok())
            .unwrap_or_else(|| raw.to_string())
    } else {
        raw.to_string()
    };
    if pretty.len() <= max_bytes {
        (pretty, false)
    } else {
        let mut end = max_bytes;
        while end > 0 && !pretty.is_char_boundary(end) {
            end -= 1;
        }
        (pretty[..end].to_string(), true)
    }
}

const MAX_HTTP_SCRATCHPAD_READ_BYTES: usize = 256 * 1024;

fn is_cloud_metadata_or_link_local(host: &str) -> bool {
    let bare = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if matches!(
        bare.as_str(),
        "169.254.169.254"
            | "169.254.170.2"
            | "100.100.100.200"
            | "fd00:ec2::254"
            | "metadata.google.internal"
            | "metadata.goog"
            | "metadata.azure.internal"
            | "metadata.internal"
    ) || bare.ends_with(".internal")
    {
        return true;
    }
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => v4.is_link_local(),
            std::net::IpAddr::V6(v6) => {
                if let Some(v4) = v6.to_ipv4_mapped() {
                    v4.is_link_local()
                } else {
                    (v6.segments()[0] & 0xffc0) == 0xfe80 || bare == "fd00:ec2::254"
                }
            }
        };
    }
    false
}

pub fn validate_scratchpad_url(raw: &str) -> anyhow::Result<reqwest::Url> {
    use anyhow::Context as _;
    let parsed = reqwest::Url::parse(raw.trim()).context("Invalid HTTP URL")?;
    anyhow::ensure!(
        matches!(parsed.scheme(), "http" | "https"),
        "Only http:// and https:// URLs are allowed"
    );
    anyhow::ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        "Embedded credentials in URL are not allowed"
    );
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("URL must include a host"))?;
    anyhow::ensure!(
        !is_cloud_metadata_or_link_local(host),
        "Requests to cloud metadata or link-local endpoints are blocked"
    );
    Ok(parsed)
}

fn shared_scratchpad_http_client() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(15))
            .pool_idle_timeout(std::time::Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 5 {
                    return attempt.error("Too many HTTP redirects");
                }
                let next_url = attempt.url();
                if !matches!(next_url.scheme(), "http" | "https")
                    || !next_url.username().is_empty()
                    || next_url.password().is_some()
                    || next_url
                        .host_str()
                        .is_none_or(is_cloud_metadata_or_link_local)
                {
                    return attempt.error("Blocked unsafe redirect target");
                }
                if let Some(first) = attempt.previous().first() {
                    if first.host_str() != next_url.host_str()
                        || first.port_or_known_default() != next_url.port_or_known_default()
                    {
                        return attempt
                            .error("Cross-host redirect blocked by HTTP scratchpad policy");
                    }
                }
                attempt.follow()
            }))
            .build()
            .expect("failed to initialize HTTP scratchpad client")
    })
}

pub async fn execute_local_http_request(
    spec: LocalHttpRequestSpec,
) -> anyhow::Result<LocalHttpResponseView> {
    let parsed_url = validate_scratchpad_url(&spec.url)?;
    let method_str = spec.method.trim().to_ascii_uppercase();
    let method = match method_str.as_str() {
        "GET" | "" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "PATCH" => reqwest::Method::PATCH,
        "DELETE" => reqwest::Method::DELETE,
        "HEAD" => reqwest::Method::HEAD,
        other => anyhow::bail!("Unsupported HTTP method: {other}"),
    };
    let client = shared_scratchpad_http_client();
    let mut req = client.request(method.clone(), parsed_url);
    for (k, v) in parse_http_header_lines(&spec.headers_raw) {
        req = req.header(k, v);
    }
    if !spec.body.is_empty() && !matches!(method, reqwest::Method::GET | reqwest::Method::HEAD) {
        req = req.body(spec.body);
    }
    let started = std::time::Instant::now();
    let mut resp = req.send().await?;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let status = resp.status();
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .take(32)
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    let cap_hint = resp
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map_or(16 * 1024, |n| n.min(MAX_HTTP_SCRATCHPAD_READ_BYTES));
    let mut raw_bytes = Vec::with_capacity(cap_hint);
    let mut read_truncated = false;
    while let Some(chunk) = resp.chunk().await? {
        let remaining = MAX_HTTP_SCRATCHPAD_READ_BYTES.saturating_sub(raw_bytes.len());
        if remaining == 0 {
            read_truncated = true;
            break;
        }
        if chunk.len() > remaining {
            raw_bytes.extend_from_slice(&chunk[..remaining]);
            read_truncated = true;
            break;
        }
        raw_bytes.extend_from_slice(&chunk);
    }
    let raw_text = String::from_utf8_lossy(&raw_bytes).into_owned();
    let (body, fmt_truncated) = format_http_response_body(&raw_text, 128 * 1024);
    Ok(LocalHttpResponseView {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or("").to_string(),
        elapsed_ms,
        headers,
        body,
        truncated: read_truncated || fmt_truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminate_local_pid_rejects_system_and_overflow_pids() {
        assert!(terminate_local_pid(0).is_err());
        assert!(terminate_local_pid(1).is_err());
        assert!(terminate_local_pid(u32::MAX).is_err());
        assert!(terminate_local_pid((i32::MAX as u32) + 1).is_err());
    }

    #[test]
    fn scratchpad_url_validation_allows_localhost_and_blocks_metadata_and_credentials() {
        assert!(validate_scratchpad_url("http://127.0.0.1:8080/health").is_ok());
        assert!(validate_scratchpad_url("http://localhost:3000/api").is_ok());
        assert!(validate_scratchpad_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(
            validate_scratchpad_url("http://metadata.google.internal/computeMetadata/").is_err()
        );
        assert!(validate_scratchpad_url("http://user:pass@127.0.0.1:8080/").is_err());
        assert!(validate_scratchpad_url("file:///etc/passwd").is_err());
    }
}
