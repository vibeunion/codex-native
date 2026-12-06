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
    shutdown_tx: tokio::sync::watch::Sender<bool>,
}

impl Drop for DomainFilterProxy {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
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
        let conn_sem = Arc::new(tokio::sync::Semaphore::new(64));
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        let handle = tokio::spawn(async move {
            let mut rx_outer = shutdown_rx;
            loop {
                tokio::select! {
                    biased;
                    _ = rx_outer.changed() => break,
                    accept_res = listener.accept() => {
                        let Ok((stream, _peer)) = accept_res else {
                            break;
                        };
                        let Ok(permit) = Arc::clone(&conn_sem).try_acquire_owned() else {
                            drop(stream);
                            continue;
                        };
                        let rules_ref = Arc::clone(&rules);
                        let mut rx_task = rx_outer.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            tokio::select! {
                                _ = rx_task.changed() => {}
                                _ = handle_proxy_client(stream, &rules_ref) => {}
                            }
                        });
                    }
                }
            }
        });

        Ok(Self {
            port,
            abort_handle: handle.abort_handle(),
            shutdown_tx,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn proxy_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

async fn read_line_capped<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_len: usize,
) -> Result<Option<String>> {
    buf.clear();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            return Ok(Some(String::from_utf8_lossy(buf).into_owned()));
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let chunk_len = pos + 1;
            anyhow::ensure!(
                buf.len().saturating_add(chunk_len) <= max_len,
                "Proxy HTTP line exceeds {max_len}-byte limit"
            );
            buf.extend_from_slice(&available[..chunk_len]);
            reader.consume(chunk_len);
            return Ok(Some(String::from_utf8_lossy(buf).into_owned()));
        }
        anyhow::ensure!(
            buf.len().saturating_add(available.len()) <= max_len,
            "Proxy HTTP line exceeds {max_len}-byte limit"
        );
        buf.extend_from_slice(available);
        let len = available.len();
        reader.consume(len);
    }
}

async fn connect_public_upstream(host_port: &str) -> Result<TcpStream> {
    let resolved: Vec<std::net::SocketAddr> = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        tokio::net::lookup_host(host_port),
    )
    .await
    .context("Upstream DNS resolution timed out")??
    .collect();
    anyhow::ensure!(
        !resolved.is_empty(),
        "No addresses resolved for {host_port}"
    );
    for addr in &resolved {
        anyhow::ensure!(
            !cnx_providers::proxy::is_forbidden_ip(addr.ip()),
            "Blocked private/loopback upstream IP ({}) for {host_port}",
            addr.ip()
        );
    }
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        TcpStream::connect(&resolved[..]),
    )
    .await
    .context("Upstream TCP connect timed out")?
    .map_err(Into::into)
}

async fn handle_proxy_client(stream: TcpStream, allowed_domains: &[String]) -> Result<()> {
    let mut reader = BufReader::new(stream);
    let mut line_buf = Vec::with_capacity(512);
    let io_timeout = std::time::Duration::from_secs(15);

    let Some(first_line) = tokio::time::timeout(
        io_timeout,
        read_line_capped(&mut reader, &mut line_buf, 8 * 1024),
    )
    .await
    .context("Proxy request line timed out")??
    else {
        return Ok(());
    };
    let parts: Vec<&str> = first_line
        .trim_end_matches(&['\r', '\n'][..])
        .split_whitespace()
        .collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let target = parts[1];

    if method.eq_ignore_ascii_case("CONNECT") {
        // Consume remaining headers until blank line.
        for _ in 0..64 {
            let Some(hdr) = tokio::time::timeout(
                io_timeout,
                read_line_capped(&mut reader, &mut line_buf, 8 * 1024),
            )
            .await
            .context("Proxy header read timed out")??
            else {
                break;
            };
            if hdr == "\r\n" || hdr == "\n" {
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
        let mut upstream = match connect_public_upstream(&upstream_addr).await {
            Ok(s) => s,
            Err(_) => {
                let mut client = reader.into_inner();
                let _ = client
                    .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                    .await;
                return Ok(());
            }
        };
        let leftover = reader.buffer().to_vec();
        let mut client = reader.into_inner();
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
        if !leftover.is_empty() {
            upstream.write_all(&leftover).await?;
        }
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        return Ok(());
    }

    // Plain HTTP request (e.g. `GET http://example.com/path HTTP/1.1`)
    let mut header_lines = Vec::new();
    let mut host_header: Option<String> = None;
    for _ in 0..64 {
        let Some(line) = tokio::time::timeout(
            io_timeout,
            read_line_capped(&mut reader, &mut line_buf, 8 * 1024),
        )
        .await
        .context("Proxy header read timed out")??
        else {
            break;
        };
        if line == "\r\n" || line == "\n" {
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
    let mut upstream = match connect_public_upstream(&addr).await {
        Ok(s) => s,
        Err(_) => {
            let mut client = reader.into_inner();
            let _ = client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                .await;
            return Ok(());
        }
    };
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
