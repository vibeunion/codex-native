//! Minimal pure-Rust RFC 6455 WebSocket client for local Chrome DevTools Protocol (CDP) endpoints.

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rand::RngExt;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use url::Url;

const WS_MAGIC_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;

pub struct CdpWebSocket {
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
    writer: tokio::net::tcp::OwnedWriteHalf,
}

pub struct CdpWsReader {
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
}

pub struct CdpWsWriter {
    writer: tokio::net::tcp::OwnedWriteHalf,
}

impl CdpWebSocket {
    pub async fn connect(ws_url: &str) -> Result<Self> {
        let parsed = Url::parse(ws_url).context("Invalid CDP WebSocket URL")?;
        if parsed.scheme() != "ws" {
            bail!(
                "Only ws:// CDP endpoints are supported (got '{}')",
                parsed.scheme()
            );
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| anyhow::anyhow!("CDP WebSocket URL is missing host"))?;
        let port = parsed.port_or_known_default().unwrap_or(80);
        let addr = format!("{host}:{port}");
        let stream = TcpStream::connect(&addr)
            .await
            .with_context(|| format!("Failed to connect to CDP WebSocket at {addr}"))?;

        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);

        let mut nonce = [0u8; 16];
        rand::rng().fill(&mut nonce);
        let key = BASE64.encode(nonce);
        let expected_accept = compute_accept_key(&key);

        let mut path = parsed.path().to_string();
        if path.is_empty() {
            path.push('/');
        }
        if let Some(query) = parsed.query() {
            path.push('?');
            path.push_str(query);
        }

        let host_header = if parsed.port().is_some() {
            format!("{host}:{port}")
        } else {
            host.to_string()
        };

        let request = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: {host_header}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {key}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        write_half
            .write_all(request.as_bytes())
            .await
            .context("Failed to send WebSocket upgrade request")?;
        write_half.flush().await?;

        let mut status_line = String::new();
        reader
            .read_line(&mut status_line)
            .await
            .context("Failed to read WebSocket handshake status")?;
        if !status_line.contains("101") {
            bail!(
                "CDP WebSocket handshake rejected: {}",
                status_line.trim_end()
            );
        }

        let mut accept_header: Option<String> = None;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).await?;
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("sec-websocket-accept") {
                    accept_header = Some(value.trim().to_string());
                }
            }
        }

        match accept_header {
            Some(actual) if actual == expected_accept => Ok(Self {
                reader,
                writer: write_half,
            }),
            Some(actual) => bail!("Invalid Sec-WebSocket-Accept: {actual}"),
            None => bail!("Missing Sec-WebSocket-Accept header in CDP handshake"),
        }
    }

    /// Accepts an incoming RFC 6455 WebSocket upgrade on a local listener.
    /// Returns the socket plus the request target path/query (for example `/bridge?token=...`).
    pub async fn accept(stream: TcpStream) -> Result<(Self, String)> {
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);
        let mut head = String::new();
        loop {
            let mut line = String::new();
            let n = reader
                .read_line(&mut line)
                .await
                .context("Failed to read WebSocket upgrade request")?;
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            head.push_str(&line);
            if head.len() > 32 * 1024 {
                bail!("WebSocket upgrade request headers are too large");
            }
        }
        let first = head.lines().next().unwrap_or("");
        let mut parts = first.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("/");
        if method != "GET" {
            let _ = write_half
                .write_all(b"HTTP/1.1 405 Method Not Allowed\r\n\r\n")
                .await;
            bail!("WebSocket upgrade must use GET (got {method})");
        }
        let key = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("sec-websocket-key")
                    .then(|| value.trim().to_string())
            })
            .ok_or_else(|| anyhow::anyhow!("WebSocket upgrade is missing Sec-WebSocket-Key"))?;
        let accept = compute_accept_key(&key);
        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        write_half
            .write_all(response.as_bytes())
            .await
            .context("Failed to send WebSocket upgrade response")?;
        write_half.flush().await?;
        Ok((
            Self {
                reader,
                writer: write_half,
            },
            target.to_string(),
        ))
    }

    pub fn into_parts(self) -> (CdpWsReader, CdpWsWriter) {
        (
            CdpWsReader {
                reader: self.reader,
            },
            CdpWsWriter {
                writer: self.writer,
            },
        )
    }

    pub async fn send_text(&mut self, payload: &str) -> Result<()> {
        write_ws_frame(&mut self.writer, 0x1, payload.as_bytes(), true).await
    }

    pub async fn recv_text(&mut self) -> Result<String> {
        read_text_from_reader(&mut self.reader, Some(&mut self.writer), false).await
    }

    pub async fn close(&mut self) -> Result<()> {
        let _ = write_ws_frame(&mut self.writer, 0x8, &[], true).await;
        let _ = self.writer.shutdown().await;
        Ok(())
    }
}

impl CdpWsReader {
    pub async fn recv_text(&mut self) -> Result<String> {
        read_text_from_reader(&mut self.reader, None, true).await
    }
}

impl CdpWsWriter {
    pub async fn send_text(&mut self, payload: &str) -> Result<()> {
        write_ws_frame(&mut self.writer, 0x1, payload.as_bytes(), false).await
    }

    pub async fn close(&mut self) -> Result<()> {
        let _ = write_ws_frame(&mut self.writer, 0x8, &[], false).await;
        let _ = self.writer.shutdown().await;
        Ok(())
    }
}

async fn read_text_from_reader(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
    mut writer: Option<&mut tokio::net::tcp::OwnedWriteHalf>,
    require_masked: bool,
) -> Result<String> {
    let mut message_buf = Vec::new();
    let mut collecting_text = false;

    loop {
        let (fin, opcode, payload, masked) = read_ws_frame(reader).await?;
        if require_masked && !masked {
            bail!("Rejected unmasked client WebSocket frame");
        }
        match opcode {
            0x1 => {
                if collecting_text {
                    bail!("Received new text frame before previous fragmented frame ended");
                }
                message_buf.clear();
                message_buf.extend_from_slice(&payload);
                if fin {
                    return String::from_utf8(std::mem::take(&mut message_buf))
                        .context("CDP text frame is not valid UTF-8");
                }
                collecting_text = true;
            }
            0x0 => {
                if !collecting_text {
                    continue;
                }
                if message_buf.len().saturating_add(payload.len()) > MAX_FRAME_BYTES {
                    bail!("Fragmented CDP message exceeds {MAX_FRAME_BYTES} bytes");
                }
                message_buf.extend_from_slice(&payload);
                if fin {
                    return String::from_utf8(std::mem::take(&mut message_buf))
                        .context("Fragmented CDP text frame is not valid UTF-8");
                }
            }
            0x8 => {
                if let Some(writer) = writer.as_deref_mut() {
                    let _ = write_ws_frame(writer, 0x8, &[], true).await;
                }
                bail!("CDP WebSocket closed by peer");
            }
            0x9 => {
                if let Some(writer) = writer.as_deref_mut() {
                    let _ = write_ws_frame(writer, 0xA, &payload, true).await;
                }
            }
            0xA => {}
            0x2 => {
                if !fin {
                    collecting_text = false;
                }
            }
            other => bail!("Unsupported WebSocket opcode {other:#x}"),
        }
    }
}

async fn write_ws_frame(
    writer: &mut tokio::net::tcp::OwnedWriteHalf,
    opcode: u8,
    payload: &[u8],
    mask_frames: bool,
) -> Result<()> {
    let mut header = Vec::with_capacity(14);
    header.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    let mask_bit = if mask_frames { 0x80 } else { 0 };
    if len < 126 {
        header.push(mask_bit | (len as u8));
    } else if len <= u16::MAX as usize {
        header.push(mask_bit | 126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(mask_bit | 127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }

    if mask_frames {
        let mask: [u8; 4] = rand::rng().random();
        header.extend_from_slice(&mask);
        writer.write_all(&header).await?;
        if !payload.is_empty() {
            let mut masked = Vec::with_capacity(len);
            for (i, &byte) in payload.iter().enumerate() {
                masked.push(byte ^ mask[i & 3]);
            }
            writer.write_all(&masked).await?;
        }
    } else {
        writer.write_all(&header).await?;
        if !payload.is_empty() {
            writer.write_all(payload).await?;
        }
    }
    writer.flush().await?;
    Ok(())
}

async fn read_ws_frame(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
) -> Result<(bool, u8, Vec<u8>, bool)> {
    let mut head = [0u8; 2];
    reader
        .read_exact(&mut head)
        .await
        .context("Failed to read CDP WebSocket frame header")?;
    let fin = (head[0] & 0x80) != 0;
    let opcode = head[0] & 0x0F;
    let masked = (head[1] & 0x80) != 0;
    let len_code = head[1] & 0x7F;

    let len: usize = match len_code {
        126 => {
            let mut ext = [0u8; 2];
            reader.read_exact(&mut ext).await?;
            u16::from_be_bytes(ext) as usize
        }
        127 => {
            let mut ext = [0u8; 8];
            reader.read_exact(&mut ext).await?;
            usize::try_from(u64::from_be_bytes(ext))
                .context("WebSocket frame length exceeds addressable size")?
        }
        n => n as usize,
    };

    if len > MAX_FRAME_BYTES {
        bail!("CDP WebSocket frame ({len} bytes) exceeds limit of {MAX_FRAME_BYTES} bytes");
    }

    let mask = if masked {
        let mut m = [0u8; 4];
        reader.read_exact(&mut m).await?;
        Some(m)
    } else {
        None
    };

    let mut payload = vec![0u8; len];
    if len > 0 {
        reader
            .read_exact(&mut payload)
            .await
            .context("Failed to read CDP WebSocket frame payload")?;
    }
    if let Some(m) = mask {
        for (i, byte) in payload.iter_mut().enumerate() {
            *byte ^= m[i & 3];
        }
    }

    Ok((fin, opcode, payload, masked))
}

pub(crate) fn compute_accept_key(client_key: &str) -> String {
    let mut input = Vec::with_capacity(client_key.len() + WS_MAGIC_GUID.len());
    input.extend_from_slice(client_key.as_bytes());
    input.extend_from_slice(WS_MAGIC_GUID.as_bytes());
    BASE64.encode(sha1(&input))
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn rfc6455_accept_key_matches_spec_vector() {
        assert_eq!(
            compute_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[tokio::test]
    async fn websocket_server_accept_handshakes_and_uses_unmasked_frames() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (ws, target) = CdpWebSocket::accept(stream).await.unwrap();
            assert_eq!(target, "/bridge");
            let (mut reader, mut writer) = ws.into_parts();
            let msg = reader.recv_text().await.unwrap();
            assert_eq!(msg, "ping");
            writer.send_text("pong").await.unwrap();
            let large = reader.recv_text().await.unwrap();
            assert_eq!(large.len(), 300);
            writer.send_text(&large).await.unwrap();
        });
        let mut client = CdpWebSocket::connect(&format!("ws://{addr}/bridge"))
            .await
            .unwrap();
        client.send_text("ping").await.unwrap();
        assert_eq!(client.recv_text().await.unwrap(), "pong");
        let large = "x".repeat(300);
        client.send_text(&large).await.unwrap();
        assert_eq!(client.recv_text().await.unwrap(), large);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn websocket_client_handles_masked_send_ping_and_fragmented_frames() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 2048];
            loop {
                let n = stream.read(&mut buf).await.unwrap();
                req.extend_from_slice(&buf[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let req_text = String::from_utf8_lossy(&req);
            let key = req_text
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("sec-websocket-key")
                        .then(|| v.trim().to_string())
                })
                .unwrap();
            let accept = compute_accept_key(&key);
            let response = format!(
                "HTTP/1.1 101 Switching Protocols\r\n\
                 Upgrade: websocket\r\n\
                 Connection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            stream.write_all(response.as_bytes()).await.unwrap();

            // Read one masked client frame
            let mut head = [0u8; 2];
            stream.read_exact(&mut head).await.unwrap();
            assert_eq!(head[0], 0x81);
            assert!(head[1] & 0x80 != 0);
            let len = (head[1] & 0x7F) as usize;
            let mut mask = [0u8; 4];
            stream.read_exact(&mut mask).await.unwrap();
            let mut payload = vec![0u8; len];
            stream.read_exact(&mut payload).await.unwrap();
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
            assert_eq!(String::from_utf8(payload).unwrap(), "hello cdp");

            // Send Ping, expect Pong, then send fragmented text frame
            stream.write_all(&[0x89, 0x02, b'h', b'i']).await.unwrap();
            let mut pong_head = [0u8; 2];
            stream.read_exact(&mut pong_head).await.unwrap();
            assert_eq!(pong_head[0], 0x8A);
            let pong_len = (pong_head[1] & 0x7F) as usize;
            let mut pong_mask = [0u8; 4];
            stream.read_exact(&mut pong_mask).await.unwrap();
            let mut pong_payload = vec![0u8; pong_len];
            stream.read_exact(&mut pong_payload).await.unwrap();
            for (i, b) in pong_payload.iter_mut().enumerate() {
                *b ^= pong_mask[i & 3];
            }
            assert_eq!(pong_payload, b"hi");

            // Fragmented response: "part1-" + "part2"
            stream
                .write_all(&[0x01, 0x06, b'p', b'a', b'r', b't', b'1', b'-'])
                .await
                .unwrap();
            stream
                .write_all(&[0x80, 0x05, b'p', b'a', b'r', b't', b'2'])
                .await
                .unwrap();
        });

        let mut ws = CdpWebSocket::connect(&format!("ws://{addr}/devtools/page/1"))
            .await
            .unwrap();
        ws.send_text("hello cdp").await.unwrap();
        let reply = ws.recv_text().await.unwrap();
        assert_eq!(reply, "part1-part2");
        ws.close().await.unwrap();
        server.await.unwrap();
    }
}
