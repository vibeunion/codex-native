//! Lightweight local HTTP/HTTPS forward proxy enforcing a domain allowlist for
//! sandboxed child commands (`HTTP_PROXY` / `HTTPS_PROXY` / `ALL_PROXY`).

use anyhow::{Context, Result};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::AbortHandle;

/// Returns `true` when `host` matches any entry in `allowed_domains`.
/// Supports exact hosts (`api.github.com`) and wildcard subdomains (`*.github.com`,
/// which matches both `sub.github.com` and `github.com`).
pub fn domain_matches_allowlist(host: &str, allowed_domains: &[String]) -> bool {
    let cleaned = normalize_host(host);
    if cleaned.is_empty() || allowed_domains.is_empty() {
        return false;
    }
    for raw_rule in allowed_domains {
        let rule = normalize_host(raw_rule);
        if rule.is_empty() {
            continue;
        }
        if rule == "*" {
            return true;
        }
        if let Some(suffix) = rule.strip_prefix("*.") {
            if cleaned == suffix || cleaned.ends_with(&format!(".{suffix}")) {
                return true;
            }
        } else if cleaned == rule {
            return true;
        }
    }
    false
}

fn normalize_host(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    if let Some(after_scheme) = s.split("://").nth(1) {
        s = after_scheme.to_string();
    }
    if let Some((before_slash, _)) = s.split_once('/') {
        s = before_slash.to_string();
    }
    if let Some((_, after_at)) = s.rsplit_once('@') {
        s = after_at.to_string();
    }
    if s.starts_with('[') {
        if let Some(end) = s.find(']') {
            return s[1..end].to_string();
        }
    }
    if let Some((host, _port)) = s.rsplit_once(':') {
        return host.trim_end_matches('.').to_string();
    }
    s.trim_end_matches('.').to_string()
}

/// Loopback forward proxy that aborts on drop when the sandboxed process exits.
pub struct DomainFilterProxy {
    port: u16,
    abort_handle: AbortHandle,
}

impl Drop for DomainFilterProxy {
    fn drop(&mut self) {
        self.abort_handle.abort();
    }
}

impl DomainFilterProxy {
    pub async fn start(allowed_domains: Vec<String>) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("Failed to bind sandbox domain filter proxy on 127.0.0.1")?;
        let port = listener.local_addr()?.port();
        let rules = Arc::new(allowed_domains);

        let handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _peer)) = listener.accept().await else {
                    break;
                };
                let rules_ref = Arc::clone(&rules);
                tokio::spawn(async move {
                    let _ = handle_proxy_client(stream, &rules_ref).await;
                });
            }
        });

        Ok(Self {
            port,
            abort_handle: handle.abort_handle(),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn proxy_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

async fn handle_proxy_client(stream: TcpStream, allowed_domains: &[String]) -> Result<()> {
    let mut reader = BufReader::new(stream);
    let mut first_line = String::new();
    if reader.read_line(&mut first_line).await? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = first_line.trim_end_matches(&['\r', '\n'][..]).split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let target = parts[1];

    if method.eq_ignore_ascii_case("CONNECT") {
        // Consume remaining headers until blank line.
        let mut hdr = String::new();
        loop {
            hdr.clear();
            if reader.read_line(&mut hdr).await? == 0 || hdr == "\r\n" || hdr == "\n" {
                break;
            }
        }
        let host = normalize_host(target);
        if !domain_matches_allowlist(&host, allowed_domains) {
            let mut client = reader.into_inner();
            let _ = client
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nBlocked by sandbox domain allowlist\n")
                .await;
            return Ok(());
        }
        let upstream_addr = if target.contains(':') {
            target.to_string()
        } else {
            format!("{target}:443")
        };
        let mut upstream = match TcpStream::connect(&upstream_addr).await {
            Ok(s) => s,
            Err(_) => {
                let mut client = reader.into_inner();
                let _ = client
                    .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                    .await;
                return Ok(());
            }
        };
        let mut client = reader.into_inner();
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        return Ok(());
    }

    // Plain HTTP request (e.g. `GET http://example.com/path HTTP/1.1`)
    let mut header_lines = Vec::new();
    let mut host_header: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("host") {
                host_header = Some(v.trim().to_string());
            }
            if k.trim().eq_ignore_ascii_case("proxy-connection") {
                continue;
            }
        }
        header_lines.push(line);
    }

    let (upstream_host_port, origin_path) = if let Some(after) = target
        .strip_prefix("http://")
        .or_else(|| target.strip_prefix("https://"))
    {
        if let Some((hp, rest)) = after.split_once('/') {
            (hp.to_string(), format!("/{rest}"))
        } else {
            (after.to_string(), "/".to_string())
        }
    } else if let Some(h) = &host_header {
        (h.clone(), target.to_string())
    } else {
        return Ok(());
    };

    if !domain_matches_allowlist(&upstream_host_port, allowed_domains) {
        let mut client = reader.into_inner();
        let _ = client
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nBlocked by sandbox domain allowlist\n")
            .await;
        return Ok(());
    }

    let addr = if upstream_host_port.contains(':') {
        upstream_host_port.clone()
    } else {
        format!("{upstream_host_port}:80")
    };
    let mut upstream = TcpStream::connect(&addr).await?;
    let http_ver = parts.get(2).copied().unwrap_or("HTTP/1.1");
    upstream
        .write_all(format!("{method} {origin_path} {http_ver}\r\n").as_bytes())
        .await?;
    for h in &header_lines {
        upstream.write_all(h.as_bytes()).await?;
    }
    upstream.write_all(b"\r\n").await?;

    let leftover = reader.buffer().to_vec();
    if !leftover.is_empty() {
        upstream.write_all(&leftover).await?;
    }
    let mut client = reader.into_inner();
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::domain_matches_allowlist;

    #[test]
    fn allowlist_matches_exact_and_wildcard_subdomains() {
        let rules = vec!["crates.io".into(), "*.github.com".into()];
        assert!(domain_matches_allowlist("crates.io:443", &rules));
        assert!(domain_matches_allowlist("api.github.com:443", &rules));
        assert!(domain_matches_allowlist("github.com", &rules));
        assert!(!domain_matches_allowlist("evilgithub.com", &rules));
        assert!(!domain_matches_allowlist("example.org", &rules));
    }
}
