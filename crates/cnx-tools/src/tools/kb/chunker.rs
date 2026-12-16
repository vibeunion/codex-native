//! Structure-preserving HTML-to-Markdown cleaner and Heading-Tree + Atomic Code-Fence chunker.

use url::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocChunk {
    pub doc_path: String,
    pub heading_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub content: String,
}

const DEFAULT_MAX_ATOMIC_FENCE_CHARS: usize = 3_600;

fn find_ascii_ci(haystack: &[u8], needle_lower: &[u8]) -> Option<usize> {
    if needle_lower.is_empty() || haystack.len() < needle_lower.len() {
        return None;
    }
    haystack
        .windows(needle_lower.len())
        .position(|w| w.eq_ignore_ascii_case(needle_lower))
}

fn match_ignored_block_end(bytes: &[u8]) -> Option<&'static [u8]> {
    let rest_after = |tag_len: usize| {
        bytes
            .get(tag_len)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
    };
    const IGNORED: &[(&[u8], &[u8])] = &[
        (b"<script", b"</script>"),
        (b"<style", b"</style>"),
        (b"<noscript", b"</noscript>"),
        (b"<svg", b"</svg>"),
        (b"<nav", b"</nav>"),
        (b"<footer", b"</footer>"),
    ];
    for &(open, close) in IGNORED {
        if bytes.len() > open.len()
            && bytes[..open.len()].eq_ignore_ascii_case(open)
            && rest_after(open.len())
        {
            return Some(close);
        }
    }
    None
}

fn decode_entity_at(rest: &[u8]) -> Option<(char, usize)> {
    const ENTITIES: &[(&[u8], char)] = &[
        (b"&amp;", '&'),
        (b"&lt;", '<'),
        (b"&gt;", '>'),
        (b"&quot;", '"'),
        (b"&#39;", '\''),
        (b"&apos;", '\''),
        (b"&nbsp;", ' '),
        (b"&mdash;", '—'),
        (b"&ndash;", '–'),
        (b"&rarr;", '→'),
    ];
    for &(pat, ch) in ENTITIES {
        if rest.starts_with(pat) {
            return Some((ch, pat.len()));
        }
    }
    if rest.starts_with(b"&#") {
        let semi = rest.iter().take(12).position(|&b| b == b';')?;
        let inner = std::str::from_utf8(&rest[2..semi]).ok()?;
        let code = if let Some(hex) = inner.strip_prefix('x').or_else(|| inner.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            inner.parse::<u32>().ok()?
        };
        let ch = char::from_u32(code)?;
        return Some((ch, semi + 1));
    }
    None
}

fn parse_tag_name(tag_raw: &[u8]) -> (bool, &[u8]) {
    let trimmed = tag_raw
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|start| &tag_raw[start..])
        .unwrap_or(&[]);
    let (is_closing, after_slash) = if let Some(rest) = trimmed.strip_prefix(b"/") {
        (true, rest)
    } else {
        (false, trimmed)
    };
    let name_end = after_slash
        .iter()
        .position(|b| b.is_ascii_whitespace() || *b == b'/')
        .unwrap_or(after_slash.len());
    (is_closing, &after_slash[..name_end])
}

/// Convert HTML into structured Markdown preserving `#..######` headings, fenced `<pre>` blocks,
/// list items, and paragraph boundaries, capped at `max_chars`.
pub fn html_to_structured_markdown(html: &str, max_chars: usize) -> String {
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len().min(max_chars).min(256 * 1024));
    let mut out_chars = 0usize;
    let mut pending_newlines = 0usize;
    let mut pending_space = false;
    let mut in_pre = false;
    let mut i = 0usize;

    let push_str = |s: &str,
                    out: &mut String,
                    out_chars: &mut usize,
                    pending_newlines: &mut usize,
                    pending_space: &mut bool|
     -> bool {
        for ch in s.chars() {
            if *out_chars >= max_chars {
                return false;
            }
            out.push(ch);
            *out_chars += 1;
        }
        *pending_newlines = 0;
        *pending_space = false;
        true
    };

    while i < bytes.len() && out_chars < max_chars {
        if bytes[i..].starts_with(b"<!--") {
            if let Some(end) = find_ascii_ci(&bytes[i + 4..], b"-->") {
                i += 4 + end + 3;
                continue;
            }
        }
        if bytes[i] == b'<' {
            if !in_pre {
                if let Some(close_tag) = match_ignored_block_end(&bytes[i..]) {
                    if let Some(end) = find_ascii_ci(&bytes[i..], close_tag) {
                        i += end + close_tag.len();
                        continue;
                    }
                }
            }
            let Some(rel_gt) = bytes[i + 1..].iter().position(|&b| b == b'>') else {
                break;
            };
            let (is_closing, name) = parse_tag_name(&bytes[i + 1..i + 1 + rel_gt]);
            i += 1 + rel_gt + 1;

            if name.eq_ignore_ascii_case(b"pre") {
                if !is_closing && !in_pre {
                    in_pre = true;
                    let prefix = if out.is_empty() || out.ends_with('\n') {
                        "```\n"
                    } else {
                        "\n\n```\n"
                    };
                    if !push_str(
                        prefix,
                        &mut out,
                        &mut out_chars,
                        &mut pending_newlines,
                        &mut pending_space,
                    ) {
                        break;
                    }
                } else if is_closing && in_pre {
                    in_pre = false;
                    let suffix = if out.ends_with('\n') {
                        "```\n\n"
                    } else {
                        "\n```\n\n"
                    };
                    if !push_str(
                        suffix,
                        &mut out,
                        &mut out_chars,
                        &mut pending_newlines,
                        &mut pending_space,
                    ) {
                        break;
                    }
                }
                continue;
            }

            if in_pre {
                if name.eq_ignore_ascii_case(b"br") {
                    out.push('\n');
                    out_chars += 1;
                }
                continue;
            }

            let heading_level = match () {
                _ if name.eq_ignore_ascii_case(b"h1") => Some(1usize),
                _ if name.eq_ignore_ascii_case(b"h2") => Some(2),
                _ if name.eq_ignore_ascii_case(b"h3") => Some(3),
                _ if name.eq_ignore_ascii_case(b"h4") => Some(4),
                _ if name.eq_ignore_ascii_case(b"h5") => Some(5),
                _ if name.eq_ignore_ascii_case(b"h6") => Some(6),
                _ => None,
            };
            if let Some(level) = heading_level {
                if !is_closing {
                    let hashes = "#".repeat(level);
                    let prefix = if out.is_empty() || out.ends_with("\n\n") {
                        format!("{hashes} ")
                    } else if out.ends_with('\n') {
                        format!("\n{hashes} ")
                    } else {
                        format!("\n\n{hashes} ")
                    };
                    if !push_str(
                        &prefix,
                        &mut out,
                        &mut out_chars,
                        &mut pending_newlines,
                        &mut pending_space,
                    ) {
                        break;
                    }
                } else {
                    pending_newlines = 2;
                    pending_space = false;
                }
                continue;
            }

            if name.eq_ignore_ascii_case(b"li") {
                if !is_closing {
                    let prefix = if out.is_empty() || out.ends_with('\n') {
                        "- "
                    } else {
                        "\n- "
                    };
                    if !push_str(
                        prefix,
                        &mut out,
                        &mut out_chars,
                        &mut pending_newlines,
                        &mut pending_space,
                    ) {
                        break;
                    }
                } else {
                    pending_newlines = pending_newlines.max(1);
                    pending_space = false;
                }
                continue;
            }

            if name.eq_ignore_ascii_case(b"code") {
                if out_chars < max_chars {
                    if !is_closing && pending_space && !out.is_empty() && pending_newlines == 0 {
                        out.push(' ');
                        out_chars += 1;
                        pending_space = false;
                    }
                    if out_chars < max_chars {
                        out.push('`');
                        out_chars += 1;
                    }
                }
                continue;
            }

            let is_block = name.eq_ignore_ascii_case(b"p")
                || name.eq_ignore_ascii_case(b"div")
                || name.eq_ignore_ascii_case(b"br")
                || name.eq_ignore_ascii_case(b"tr")
                || name.eq_ignore_ascii_case(b"section")
                || name.eq_ignore_ascii_case(b"article")
                || name.eq_ignore_ascii_case(b"blockquote")
                || name.eq_ignore_ascii_case(b"hr")
                || name.eq_ignore_ascii_case(b"table");
            if is_block {
                pending_space = false;
                if !out.is_empty() {
                    let nl = if name.eq_ignore_ascii_case(b"br") || name.eq_ignore_ascii_case(b"tr")
                    {
                        1
                    } else {
                        2
                    };
                    pending_newlines = pending_newlines.max(nl);
                }
            } else if (name.eq_ignore_ascii_case(b"td") || name.eq_ignore_ascii_case(b"th"))
                && is_closing
                && !out.is_empty()
            {
                pending_space = true;
            }
            continue;
        }

        let (ch, adv) = if bytes[i] == b'&' {
            if let Some((decoded, len)) = decode_entity_at(&bytes[i..]) {
                (decoded, len)
            } else if let Some(c) = html[i..].chars().next() {
                (c, c.len_utf8())
            } else {
                break;
            }
        } else if let Some(c) = html[i..].chars().next() {
            (c, c.len_utf8())
        } else {
            break;
        };
        i += adv;

        if in_pre {
            if ch != '\r' {
                out.push(ch);
                out_chars += 1;
            }
            continue;
        }

        if ch == '\n' || ch == '\r' {
            if !out.is_empty() && pending_newlines == 0 {
                pending_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !out.is_empty() && pending_newlines == 0 {
                pending_space = true;
            }
            continue;
        }
        while pending_newlines > 0 {
            if out_chars >= max_chars {
                break;
            }
            out.push('\n');
            out_chars += 1;
            pending_newlines -= 1;
        }
        if pending_space {
            if out_chars >= max_chars {
                break;
            }
            if !out.ends_with(' ') && !out.ends_with('\n') {
                out.push(' ');
                out_chars += 1;
            }
            pending_space = false;
        }
        if out_chars >= max_chars {
            break;
        }
        out.push(ch);
        out_chars += 1;
    }

    if in_pre && !out.ends_with("```\n") {
        out.push_str("\n```");
    }
    out.trim().to_string()
}

pub fn extract_html_title(html: &str) -> Option<String> {
    let bytes = html.as_bytes();
    let start = find_ascii_ci(bytes, b"<title")?;
    let after_open = html[start..].find('>')? + start + 1;
    let close = find_ascii_ci(&bytes[after_open..], b"</title>")? + after_open;
    let title = html_to_structured_markdown(&html[after_open..close], 240);
    let clean = title.replace('\n', " ").trim().to_string();
    (!clean.is_empty()).then_some(clean)
}

/// Extract same-origin, same-directory-prefix documentation links from HTML.
pub fn extract_same_prefix_links(html: &str, base_url: &Url, max_links: usize) -> Vec<String> {
    let base_host = base_url.host_str().unwrap_or("");
    if base_host.is_empty() || max_links == 0 {
        return Vec::new();
    }
    let base_path = base_url.path();
    let prefix = match base_path.rfind('/') {
        Some(idx) if idx > 0 => &base_path[..=idx],
        _ => base_path,
    };

    let bytes = html.as_bytes();
    let mut seen = std::collections::HashSet::new();
    let mut base_no_frag = base_url.clone();
    base_no_frag.set_fragment(None);
    seen.insert(base_no_frag.to_string());

    let mut links = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() && links.len() < max_links {
        let Some(rel) = find_ascii_ci(&bytes[pos..], b"href=") else {
            break;
        };
        let val_start = pos + rel + 5;
        pos = val_start;
        let Some(&quote) = bytes.get(val_start) else {
            break;
        };
        let raw_href = if quote == b'"' || quote == b'\'' {
            let rest = &html[val_start + 1..];
            let Some(end_q) = rest.find(quote as char) else {
                continue;
            };
            pos = val_start + 1 + end_q + 1;
            &rest[..end_q]
        } else {
            continue;
        };
        let trimmed = raw_href.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("javascript:")
            || trimmed.starts_with("mailto:")
        {
            continue;
        }
        let Ok(mut resolved) = base_url.join(trimmed) else {
            continue;
        };
        if !matches!(resolved.scheme(), "http" | "https") {
            continue;
        }
        if resolved.host_str() != Some(base_host) {
            continue;
        }
        resolved.set_fragment(None);
        let rpath = resolved.path();
        if !prefix.is_empty() && prefix != "/" && !rpath.starts_with(prefix) {
            continue;
        }
        let lower_path = rpath.to_ascii_lowercase();
        if [
            ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".ico", ".css", ".js", ".woff",
            ".woff2", ".ttf", ".zip", ".tar", ".gz", ".pdf",
        ]
        .iter()
        .any(|ext| lower_path.ends_with(ext))
        {
            continue;
        }
        let s = resolved.to_string();
        if seen.insert(s.clone()) {
            links.push(s);
        }
    }
    links
}

fn parse_markdown_heading(line: &str) -> Option<(usize, String)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim().to_string();
    (!text.is_empty()).then_some((hashes, text))
}

fn is_fence_marker(line: &str) -> Option<&'static str> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
        Some("```")
    } else if trimmed.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

fn format_heading_stack(stack: &[(usize, String)]) -> String {
    stack
        .iter()
        .map(|(_, title)| title.as_str())
        .collect::<Vec<_>>()
        .join(" > ")
}

/// Split a Markdown/reference document into context-enriched chunks along `#..######` headings
/// while keeping fenced code blocks (` ``` ` / `~~~`) atomic unless a single block exceeds 3,600 chars.
pub fn chunk_document_by_headings(
    doc_path: &str,
    markdown: &str,
    target_chars: usize,
) -> Vec<DocChunk> {
    let target = target_chars.max(320);
    let max_fence = DEFAULT_MAX_ATOMIC_FENCE_CHARS.max(target);
    let lines: Vec<&str> = markdown.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    // Group lines into atomic blocks: either a single regular line / heading, or an entire fenced block.
    #[derive(Debug)]
    struct AtomicBlock<'a> {
        start_line: usize,
        end_line: usize,
        heading: Option<(usize, String)>,
        lines: Vec<&'a str>,
        char_len: usize,
        is_fence: bool,
    }

    let mut blocks: Vec<AtomicBlock<'_>> = Vec::new();
    let mut idx = 0usize;
    while idx < lines.len() {
        let line = lines[idx];
        if let Some(fence) = is_fence_marker(line) {
            let start = idx + 1;
            let mut fence_lines = vec![line];
            let mut chars = line.len() + 1;
            idx += 1;
            while idx < lines.len() {
                let l = lines[idx];
                fence_lines.push(l);
                chars += l.len() + 1;
                idx += 1;
                if l.trim_start().starts_with(fence) {
                    break;
                }
            }
            let end = idx;
            if chars <= max_fence {
                blocks.push(AtomicBlock {
                    start_line: start,
                    end_line: end,
                    heading: None,
                    lines: fence_lines,
                    char_len: chars,
                    is_fence: true,
                });
            } else {
                // Oversized code block (> 3,600 chars): split cleanly by line batches while preserving fences.
                let header_line = fence_lines[0];
                let has_closing = fence_lines
                    .last()
                    .is_some_and(|l| fence_lines.len() > 1 && l.trim_start().starts_with(fence));
                let body_end = if has_closing {
                    fence_lines.len() - 1
                } else {
                    fence_lines.len()
                };
                let body = &fence_lines[1..body_end];
                let mut b_start = 0usize;
                while b_start < body.len() {
                    let mut sub = vec![header_line];
                    let mut sub_chars = header_line.len() + fence.len() + 2;
                    let mut b_end = b_start;
                    while b_end < body.len() {
                        let candidate_len = body[b_end].len() + 1;
                        if b_end > b_start && sub_chars + candidate_len > max_fence {
                            break;
                        }
                        sub.push(body[b_end]);
                        sub_chars += candidate_len;
                        b_end += 1;
                    }
                    sub.push(fence);
                    blocks.push(AtomicBlock {
                        start_line: start + b_start,
                        end_line: (start + b_end).min(end),
                        heading: None,
                        lines: sub,
                        char_len: sub_chars,
                        is_fence: true,
                    });
                    b_start = b_end;
                }
            }
            continue;
        }

        let heading = parse_markdown_heading(line);
        blocks.push(AtomicBlock {
            start_line: idx + 1,
            end_line: idx + 1,
            heading,
            lines: vec![line],
            char_len: line.len() + 1,
            is_fence: false,
        });
        idx += 1;
    }

    let mut heading_stack: Vec<(usize, String)> = Vec::new();
    let mut chunks: Vec<DocChunk> = Vec::new();
    let mut cur_lines: Vec<&str> = Vec::new();
    let mut cur_chars = 0usize;
    let mut cur_start = 1usize;
    let mut cur_end = 1usize;
    let mut cur_heading_path = String::new();

    let flush = |chunks: &mut Vec<DocChunk>,
                 cur_lines: &mut Vec<&str>,
                 cur_chars: &mut usize,
                 cur_start: usize,
                 cur_end: usize,
                 heading_path: &str| {
        let body = cur_lines.join("\n");
        let trimmed = body.trim();
        if !trimmed.is_empty() {
            let enriched = if heading_path.is_empty() {
                trimmed.to_string()
            } else {
                format!("[Section: {heading_path}]\n{trimmed}")
            };
            chunks.push(DocChunk {
                doc_path: doc_path.to_string(),
                heading_path: heading_path.to_string(),
                start_line: cur_start,
                end_line: cur_end.max(cur_start),
                content: enriched,
            });
        }
        cur_lines.clear();
        *cur_chars = 0;
    };

    for block in blocks {
        if let Some((level, ref title)) = block.heading {
            // Flush accumulated content before starting a new section if non-trivial.
            if !cur_lines.is_empty() && cur_chars >= 120 {
                flush(
                    &mut chunks,
                    &mut cur_lines,
                    &mut cur_chars,
                    cur_start,
                    cur_end,
                    &cur_heading_path,
                );
            }
            while heading_stack.last().is_some_and(|(lvl, _)| *lvl >= level) {
                heading_stack.pop();
            }
            heading_stack.push((level, title.clone()));
            let next_path = format_heading_stack(&heading_stack);
            if cur_lines.is_empty() {
                cur_start = block.start_line;
            }
            cur_heading_path = next_path;
            cur_lines.extend(block.lines);
            cur_chars += block.char_len;
            cur_end = block.end_line;
            continue;
        }

        // If adding this block overflows target_chars (and we already have content), flush first.
        let limit_for_block = if block.is_fence {
            target.saturating_add(target / 2)
        } else {
            target
        };
        if !cur_lines.is_empty() && cur_chars + block.char_len > limit_for_block {
            flush(
                &mut chunks,
                &mut cur_lines,
                &mut cur_chars,
                cur_start,
                cur_end,
                &cur_heading_path,
            );
        }
        if cur_lines.is_empty() {
            cur_start = block.start_line;
            cur_heading_path = format_heading_stack(&heading_stack);
        }
        cur_lines.extend(block.lines);
        cur_chars += block.char_len;
        cur_end = block.end_line;
    }

    if !cur_lines.is_empty() {
        flush(
            &mut chunks,
            &mut cur_lines,
            &mut cur_chars,
            cur_start,
            cur_end,
            &cur_heading_path,
        );
    }

    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_to_structured_markdown_preserves_headings_pre_code_and_lists() {
        let html = r#"
        <html><head><title>GPUI Architecture</title><style>.x{color:red}</style></head>
        <body>
          <nav>Ignore Nav</nav>
          <h1>GPUI Core</h1>
          <p>Pure Rust &amp; GPU-accelerated UI.</p>
          <h2>Render Loop</h2>
          <ul><li>Zero WebView</li><li>120fps Metal/Blade</li></ul>
          <pre><code>fn render(&amp;mut self) {
    // inside code
    println!("fast");
}</code></pre>
        </body></html>
        "#;
        assert_eq!(
            extract_html_title(html).as_deref(),
            Some("GPUI Architecture")
        );
        let md = html_to_structured_markdown(html, 65_536);
        assert!(!md.contains("Ignore Nav"));
        assert!(md.contains("# GPUI Core"), "md={md}");
        assert!(md.contains("## Render Loop"), "md={md}");
        assert!(md.contains("- Zero WebView"), "md={md}");
        assert!(md.contains("```"), "md={md}");
        assert!(md.contains("fn render(&mut self)"), "md={md}");
    }

    #[test]
    fn chunker_keeps_code_fences_atomic_and_attaches_heading_breadcrumbs() {
        let md = "\
# Storage Engine

Intro paragraph explaining WAL mode.

## Transactions

Always run writes inside an immediate transaction:

```rust
# Not a markdown heading inside code!
let tx = conn.transaction()?;
for i in 0..10 {
    tx.execute(\"INSERT INTO t VALUES (?1)\", [i])?;
}
tx.commit()?;
```

## Recovery

Checkpoints flush WAL frames safely.
";
        let chunks = chunk_document_by_headings("storage.md", md, 350);
        assert!(chunks.len() >= 2, "chunks={chunks:#?}");
        let tx_chunk = chunks
            .iter()
            .find(|c| c.content.contains("conn.transaction()"))
            .expect("code fence chunk present");
        assert_eq!(tx_chunk.heading_path, "Storage Engine > Transactions");
        assert!(tx_chunk
            .content
            .starts_with("[Section: Storage Engine > Transactions]"));
        // Verify atomic code fence: opening and closing ``` stay in the same chunk,
        // and `# Not a markdown heading inside code!` did NOT corrupt the heading stack!
        assert_eq!(tx_chunk.content.matches("```").count(), 2);
        let rec_chunk = chunks
            .iter()
            .find(|c| c.content.contains("Checkpoints flush WAL"))
            .expect("recovery chunk present");
        assert_eq!(rec_chunk.heading_path, "Storage Engine > Recovery");
    }
}
