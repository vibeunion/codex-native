use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SqliteTableMeta {
    pub name: String,
    pub row_count: i64,
    pub columns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SqliteSchemaPreview {
    pub rel_path: String,
    pub tables: Vec<SqliteTableMeta>,
    pub active_table: Option<String>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub truncated: bool,
}

pub fn is_sqlite_path(rel_path: &str) -> bool {
    let lower = rel_path.trim().to_ascii_lowercase();
    lower.ends_with(".sqlite") || lower.ends_with(".sqlite3") || lower.ends_with(".db")
}

fn quote_sqlite_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

pub fn is_readonly_sql_statement(sql: &str) -> bool {
    let cleaned = sql.trim().trim_end_matches(';').trim();
    if cleaned.is_empty() || cleaned.contains(';') {
        return false;
    }
    let first = cleaned
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    if !matches!(first.as_str(), "SELECT" | "WITH" | "PRAGMA" | "EXPLAIN") {
        return false;
    }
    let upper = cleaned.to_ascii_uppercase();
    for forbidden in [
        "INSERT ", "UPDATE ", "DELETE ", "DROP ", "ALTER ", "CREATE ", "ATTACH ", "DETACH ",
        "VACUUM", "REPLACE ",
    ] {
        if upper.contains(forbidden) {
            return false;
        }
    }
    true
}

fn resolve_readonly_sqlite_abs(workspace: &Path, rel_path: &str) -> anyhow::Result<PathBuf> {
    let clean = rel_path.trim().trim_start_matches('/');
    anyhow::ensure!(!clean.is_empty(), "Empty sqlite path");
    let rel = Path::new(clean);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => anyhow::bail!("Invalid sqlite path: {rel_path}"),
        }
    }
    let abs = workspace.join(rel);
    anyhow::ensure!(abs.is_file(), "SQLite file not found: {rel_path}");
    let canon_ws = std::fs::canonicalize(workspace)?;
    let canon_file = std::fs::canonicalize(&abs)?;
    anyhow::ensure!(
        canon_file.starts_with(&canon_ws),
        "SQLite path escapes workspace"
    );
    Ok(canon_file)
}

pub const SQLITE_ROW_COUNT_CAP: i64 = 100_000;

fn format_sqlite_value_ref(v: rusqlite::types::ValueRef<'_>) -> String {
    let s = match v {
        rusqlite::types::ValueRef::Null => "NULL".to_string(),
        rusqlite::types::ValueRef::Integer(i) => i.to_string(),
        rusqlite::types::ValueRef::Real(f) => format!("{f}"),
        rusqlite::types::ValueRef::Text(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        rusqlite::types::ValueRef::Blob(bytes) => format!("<BLOB {} bytes>", bytes.len()),
    };
    if let Some((byte_idx, _)) = s.char_indices().nth(120) {
        format!("{}...", &s[..byte_idx])
    } else {
        s
    }
}

fn collect_rows_from_stmt(
    stmt: &mut rusqlite::Statement<'_>,
    max_rows: usize,
) -> anyhow::Result<(Vec<String>, Vec<Vec<String>>, bool)> {
    let col_count = stmt.column_count();
    let columns: Vec<String> = (0..col_count)
        .map(|i| stmt.column_name(i).unwrap_or("").to_string())
        .collect();
    let mut rows_iter = stmt.query([])?;
    let mut rows = Vec::new();
    let mut truncated = false;
    while let Some(row) = rows_iter.next()? {
        if rows.len() >= max_rows {
            truncated = true;
            break;
        }
        let mut vals = Vec::with_capacity(col_count);
        for i in 0..col_count {
            vals.push(format_sqlite_value_ref(row.get_ref(i)?));
        }
        rows.push(vals);
    }
    Ok((columns, rows, truncated))
}

struct SqliteTimeoutGuard {
    state: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SqliteTimeoutGuard {
    fn arm(conn: &rusqlite::Connection, timeout: std::time::Duration) -> Self {
        let handle = conn.get_interrupt_handle();
        let state = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let thread_state = std::sync::Arc::clone(&state);
        let thread = std::thread::spawn(move || {
            let (lock, cvar) = &*thread_state;
            let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
            let started = std::time::Instant::now();
            while !*finished {
                let Some(remaining) = timeout.checked_sub(started.elapsed()) else {
                    handle.interrupt();
                    break;
                };
                if remaining.is_zero() {
                    handle.interrupt();
                    break;
                }
                let (guard, wait_res) = cvar
                    .wait_timeout(finished, remaining)
                    .unwrap_or_else(|e| e.into_inner());
                finished = guard;
                if wait_res.timed_out() && !*finished {
                    handle.interrupt();
                    break;
                }
            }
        });
        Self {
            state,
            thread: Some(thread),
        }
    }
}

impl Drop for SqliteTimeoutGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.state;
        if let Ok(mut finished) = lock.lock() {
            *finished = true;
            cvar.notify_one();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn run_sqlite_readonly_query_with_timeout(
    workspace: &Path,
    rel_path: &str,
    sql: &str,
    max_rows: usize,
    timeout: std::time::Duration,
) -> anyhow::Result<(Vec<String>, Vec<Vec<String>>, bool)> {
    anyhow::ensure!(
        is_readonly_sql_statement(sql),
        "Only single read-only SELECT / WITH / PRAGMA / EXPLAIN queries are allowed"
    );
    let abs = resolve_readonly_sqlite_abs(workspace, rel_path)?;
    let conn =
        rusqlite::Connection::open_with_flags(abs, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
    let _ = conn.execute_batch("PRAGMA query_only = ON;");
    let _interrupt_guard = SqliteTimeoutGuard::arm(&conn, timeout);
    let mut stmt = conn.prepare(sql.trim().trim_end_matches(';'))?;
    collect_rows_from_stmt(&mut stmt, max_rows.clamp(1, 200))
}

pub fn inspect_sqlite_schema_readonly(
    workspace: &Path,
    rel_path: &str,
    max_rows: usize,
) -> anyhow::Result<SqliteSchemaPreview> {
    let abs = resolve_readonly_sqlite_abs(workspace, rel_path)?;
    let conn =
        rusqlite::Connection::open_with_flags(abs, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
    let _ = conn.execute_batch("PRAGMA query_only = ON;");
    let _interrupt_guard = SqliteTimeoutGuard::arm(&conn, std::time::Duration::from_secs(5));

    let mut tbl_stmt = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name LIMIT 40",
    )?;
    let mut table_names = Vec::new();
    let mut trows = tbl_stmt.query([])?;
    while let Some(r) = trows.next()? {
        let name: String = r.get(0)?;
        table_names.push(name);
    }
    drop(trows);
    drop(tbl_stmt);

    let mut tables = Vec::with_capacity(table_names.len());
    for name in &table_names {
        let q_ident = quote_sqlite_ident(name);
        let count_sql = format!(
            "SELECT COUNT(*) FROM (SELECT 1 FROM {q_ident} LIMIT {})",
            SQLITE_ROW_COUNT_CAP + 1
        );
        let row_count: i64 = conn.query_row(&count_sql, [], |r| r.get(0)).unwrap_or(-1);
        let pragma_sql = format!("PRAGMA table_info({q_ident})");
        let mut cols = Vec::new();
        if let Ok(mut ps) = conn.prepare(&pragma_sql) {
            if let Ok(mut pr) = ps.query([]) {
                while let Ok(Some(row)) = pr.next() {
                    if let Ok(cname) = row.get::<_, String>(1) {
                        cols.push(cname);
                    }
                }
            }
        }
        tables.push(SqliteTableMeta {
            name: name.clone(),
            row_count,
            columns: cols,
        });
    }

    let active_table = table_names.first().cloned();
    let (columns, rows, truncated) = if let Some(first_tbl) = active_table.as_deref() {
        let q_ident = quote_sqlite_ident(first_tbl);
        let limit = max_rows.clamp(1, 200);
        let sql = format!("SELECT * FROM {q_ident} LIMIT {}", limit + 1);
        let mut stmt = conn.prepare(&sql)?;
        collect_rows_from_stmt(&mut stmt, limit)?
    } else {
        (Vec::new(), Vec::new(), false)
    };

    Ok(SqliteSchemaPreview {
        rel_path: rel_path.to_string(),
        tables,
        active_table,
        columns,
        rows,
        truncated,
    })
}

pub fn run_sqlite_readonly_query(
    workspace: &Path,
    rel_path: &str,
    sql: &str,
    max_rows: usize,
) -> anyhow::Result<(Vec<String>, Vec<Vec<String>>, bool)> {
    run_sqlite_readonly_query_with_timeout(
        workspace,
        rel_path,
        sql,
        max_rows,
        std::time::Duration::from_secs(5),
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabularFilePreview {
    pub format: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub truncated: bool,
    pub sheets: Vec<String>,
    pub active_sheet: Option<String>,
}

pub fn is_tabular_data_path(rel_path: &str) -> bool {
    let lower = rel_path.trim().to_ascii_lowercase();
    lower.ends_with(".csv")
        || lower.ends_with(".tsv")
        || lower.ends_with(".jsonl")
        || lower.ends_with(".ndjson")
}

pub fn parse_csv_line(line: &str, delimiter: char) -> Vec<String> {
    let line = line.trim_end_matches('\r');
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(ch);
            }
        } else if ch == '"' && cur.is_empty() {
            in_quotes = true;
        } else if ch == delimiter {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn format_json_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::Null => String::new(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn parse_tabular_preview(rel_path: &str, content: &str, max_rows: usize) -> TabularFilePreview {
    let lower = rel_path.trim().to_ascii_lowercase();
    let cap = max_rows.clamp(1, 500);
    if lower.ends_with(".jsonl") || lower.ends_with(".ndjson") {
        let mut parsed_vals = Vec::new();
        let mut headers = Vec::new();
        let mut has_object = false;
        let mut total_rows = 0usize;
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            total_rows += 1;
            if parsed_vals.len() >= cap {
                continue;
            }
            match serde_json::from_str::<serde_json::Value>(trimmed) {
                Ok(serde_json::Value::Object(map)) => {
                    has_object = true;
                    for k in map.keys() {
                        if headers.len() < 16 && !headers.iter().any(|h| h == k) {
                            headers.push(k.clone());
                        }
                    }
                    parsed_vals.push(serde_json::Value::Object(map));
                }
                Ok(v) => parsed_vals.push(v),
                Err(_) => parsed_vals.push(serde_json::Value::String(trimmed.to_string())),
            }
        }
        if !has_object {
            headers = vec!["value".into()];
        }
        let rows: Vec<Vec<String>> = parsed_vals
            .into_iter()
            .map(|v| match v {
                serde_json::Value::Object(map) => headers
                    .iter()
                    .map(|h| map.get(h).map(format_json_cell).unwrap_or_default())
                    .collect(),
                other => vec![format_json_cell(&other)],
            })
            .collect();
        return TabularFilePreview {
            format: "JSONL".into(),
            headers,
            truncated: total_rows > rows.len(),
            rows,
            total_rows,
            sheets: Vec::new(),
            active_sheet: None,
        };
    }

    let (delimiter, fmt) = if lower.ends_with(".tsv") {
        ('\t', "TSV")
    } else {
        (',', "CSV")
    };
    let mut non_empty = content.lines().filter(|l| !l.trim().is_empty());
    let Some(header_line) = non_empty.next() else {
        return TabularFilePreview {
            format: fmt.into(),
            ..Default::default()
        };
    };
    let headers = parse_csv_line(header_line, delimiter);
    let col_count = headers.len().max(1);
    let mut rows = Vec::new();
    let mut total_rows = 0usize;
    for line in non_empty {
        total_rows += 1;
        if rows.len() < cap {
            let mut row = parse_csv_line(line, delimiter);
            row.resize(col_count, String::new());
            rows.push(row);
        }
    }
    TabularFilePreview {
        format: fmt.into(),
        headers,
        truncated: total_rows > rows.len(),
        rows,
        total_rows,
        sheets: Vec::new(),
        active_sheet: None,
    }
}

pub fn filter_tabular_rows<'a>(
    preview: &'a TabularFilePreview,
    query: &str,
) -> Vec<(usize, &'a Vec<String>)> {
    let q = query.trim();
    preview
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            q.is_empty()
                || row
                    .iter()
                    .any(|cell| cnx_protocol::util::contains_ignore_case(cell, q))
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageFileMeta {
    pub rel_path: String,
    pub format: String,
    pub byte_size: usize,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub fn probe_image_dimensions(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    // PNG: 8-byte signature + IHDR width/height at 16..24 BE
    if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Some(("PNG", w, h));
    }
    // GIF87a / GIF89a: width/height LE u16 at 6..10
    if bytes.len() >= 10 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        return Some(("GIF", w, h));
    }
    // WebP: RIFF....WEBP
    if bytes.len() >= 25 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        if bytes.len() >= 30 && &bytes[12..16] == b"VP8X" {
            let w = 1 + (bytes[24] as u32 | ((bytes[25] as u32) << 8) | ((bytes[26] as u32) << 16));
            let h = 1 + (bytes[27] as u32 | ((bytes[28] as u32) << 8) | ((bytes[29] as u32) << 16));
            return Some(("WebP", w, h));
        }
        if bytes.len() >= 30 && &bytes[12..16] == b"VP8 " && bytes[23..26] == [0x9d, 0x01, 0x2a] {
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            return Some(("WebP", w, h));
        }
        if bytes.len() >= 25 && &bytes[12..16] == b"VP8L" && bytes[20] == 0x2F {
            let packed = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let w = (packed & 0x3FFF) + 1;
            let h = ((packed >> 14) & 0x3FFF) + 1;
            return Some(("WebP", w, h));
        }
    }
    // JPEG: SOI (FF D8) + SOF0/SOF1/SOF2 marker scan
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 1 < bytes.len() {
            while i < bytes.len() && bytes[i] != 0xFF {
                i += 1;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if matches!(marker, 0x00 | 0x01 | 0xD0..=0xD9) {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            if matches!(marker, 0xC0..=0xC2) && seg_len >= 7 {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                return Some(("JPEG", w, h));
            }
            i += seg_len;
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownPreviewBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    CodeBlock { lang: String, code: String },
    ListItem(String),
    TaskItem { checked: bool, text: String },
    Quote(String),
    Divider,
}

pub fn is_markdown_path(rel_path: &str) -> bool {
    let lower = rel_path.trim().to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".mdx") || lower.ends_with(".markdown")
}

pub fn parse_markdown_preview(content: &str) -> Vec<MarkdownPreviewBlock> {
    let mut blocks = Vec::new();
    let mut para_buf = Vec::new();
    let mut in_code = false;
    let mut code_lang = String::new();
    let mut code_lines = Vec::new();

    let flush_para = |buf: &mut Vec<String>, out: &mut Vec<MarkdownPreviewBlock>| {
        if !buf.is_empty() {
            out.push(MarkdownPreviewBlock::Paragraph(buf.join(" ")));
            buf.clear();
        }
    };

    for raw in content.lines() {
        if blocks.len() >= 300 {
            break;
        }
        let trimmed = raw.trim();
        if in_code {
            if trimmed.starts_with("```") {
                blocks.push(MarkdownPreviewBlock::CodeBlock {
                    lang: std::mem::take(&mut code_lang),
                    code: code_lines.join("\n"),
                });
                code_lines.clear();
                in_code = false;
            } else {
                code_lines.push(raw.to_string());
            }
            continue;
        }
        if let Some(after) = trimmed.strip_prefix("```") {
            flush_para(&mut para_buf, &mut blocks);
            in_code = true;
            code_lang = after.trim().to_string();
            code_lines.clear();
            continue;
        }
        if trimmed.is_empty() {
            flush_para(&mut para_buf, &mut blocks);
            continue;
        }
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MarkdownPreviewBlock::Divider);
            continue;
        }
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MarkdownPreviewBlock::Heading {
                level: hashes as u8,
                text: trimmed[hashes + 1..].trim().to_string(),
            });
            continue;
        }
        if let Some(q) = trimmed.strip_prefix("> ") {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MarkdownPreviewBlock::Quote(q.trim().to_string()));
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
        {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MarkdownPreviewBlock::TaskItem {
                checked: true,
                text: rest.trim().to_string(),
            });
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("* [ ] "))
        {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MarkdownPreviewBlock::TaskItem {
                checked: false,
                text: rest.trim().to_string(),
            });
            continue;
        }
        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MarkdownPreviewBlock::ListItem(item.trim().to_string()));
            continue;
        }
        if let Some((num, rest)) = trimmed.split_once(". ") {
            if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                flush_para(&mut para_buf, &mut blocks);
                blocks.push(MarkdownPreviewBlock::ListItem(format!(
                    "{num}. {}",
                    rest.trim()
                )));
                continue;
            }
        }
        para_buf.push(trimmed.to_string());
    }

    if in_code && blocks.len() < 300 {
        blocks.push(MarkdownPreviewBlock::CodeBlock {
            lang: code_lang,
            code: code_lines.join("\n"),
        });
    } else {
        flush_para(&mut para_buf, &mut blocks);
    }
    blocks
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JsonInspectResult {
    pub valid: bool,
    pub error: String,
    pub pretty: String,
    pub minified: String,
    pub top_keys: Vec<String>,
    pub key_paths: Vec<String>,
}

pub fn is_json_path(rel_path: &str) -> bool {
    rel_path.trim().to_ascii_lowercase().ends_with(".json")
}

fn collect_json_paths(val: &serde_json::Value, prefix: &str, depth: usize, out: &mut Vec<String>) {
    if out.len() >= 40 || depth > 3 {
        return;
    }
    if let serde_json::Value::Object(map) = val {
        for (k, v) in map {
            if out.len() >= 40 {
                break;
            }
            let next = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            out.push(next.clone());
            collect_json_paths(v, &next, depth + 1, out);
        }
    }
}

pub fn inspect_json_document(content: &str) -> JsonInspectResult {
    match serde_json::from_str::<serde_json::Value>(content) {
        Ok(val) => {
            let pretty = serde_json::to_string_pretty(&val).unwrap_or_default();
            let minified = serde_json::to_string(&val).unwrap_or_default();
            let top_keys = match &val {
                serde_json::Value::Object(map) => map.keys().take(24).cloned().collect(),
                _ => Vec::new(),
            };
            let mut key_paths = Vec::new();
            collect_json_paths(&val, "", 1, &mut key_paths);
            JsonInspectResult {
                valid: true,
                error: String::new(),
                pretty,
                minified,
                top_keys,
                key_paths,
            }
        }
        Err(err) => JsonInspectResult {
            valid: false,
            error: err.to_string(),
            ..Default::default()
        },
    }
}

// ---------------------------------------------------------------------------
// Wave 20 #10: Binary Hex Dump, Magic Sniffer & Pure-Rust SHA-256
// ---------------------------------------------------------------------------

pub struct Sha256Hasher {
    h: [u32; 8],
    block: [u8; 64],
    block_len: usize,
    total_bytes: u64,
}

impl Default for Sha256Hasher {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256Hasher {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    pub fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            block: [0u8; 64],
            block_len: 0,
            total_bytes: 0,
        }
    }

    fn compress_block(h: &mut [u32; 8], chunk: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        for (k_i, w_i) in Self::K.iter().copied().zip(w.iter().copied()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k_i)
                .wrapping_add(w_i);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.block_len > 0 {
            let need = 64 - self.block_len;
            if data.len() < need {
                self.block[self.block_len..self.block_len + data.len()].copy_from_slice(data);
                self.block_len += data.len();
                return;
            }
            self.block[self.block_len..64].copy_from_slice(&data[..need]);
            let full = self.block;
            Self::compress_block(&mut self.h, &full);
            self.block_len = 0;
            data = &data[need..];
        }
        let (chunks, rem) = data.as_chunks::<64>();
        for chunk in chunks {
            Self::compress_block(&mut self.h, chunk);
        }
        if !rem.is_empty() {
            self.block[..rem.len()].copy_from_slice(rem);
            self.block_len = rem.len();
        }
    }

    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total_bytes.wrapping_mul(8);
        self.block[self.block_len] = 0x80;
        self.block_len += 1;
        if self.block_len > 56 {
            self.block[self.block_len..64].fill(0);
            let full = self.block;
            Self::compress_block(&mut self.h, &full);
            self.block_len = 0;
        }
        self.block[self.block_len..56].fill(0);
        self.block[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let full = self.block;
        Self::compress_block(&mut self.h, &full);

        let mut hex = String::with_capacity(64);
        for word in self.h {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{word:08x}");
        }
        hex
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256Hasher::new();
    hasher.update(data);
    hasher.finalize_hex()
}

pub fn detect_binary_magic(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x7fELF") {
        "ELF Executable"
    } else if bytes.starts_with(b"\xfe\xed\xfa\xce")
        || bytes.starts_with(b"\xce\xfa\xed\xfe")
        || bytes.starts_with(b"\xfe\xed\xfa\xcf")
        || bytes.starts_with(b"\xcf\xfa\xed\xfe")
        || bytes.starts_with(b"\xca\xfe\xba\xbe")
    {
        "Mach-O Binary"
    } else if bytes.starts_with(b"MZ") {
        "PE/MZ Windows Executable"
    } else if bytes.starts_with(b"PK\x03\x04") {
        "ZIP Archive"
    } else if bytes.starts_with(b"\x1f\x8b") {
        "GZIP Archive"
    } else if bytes.starts_with(b"\0asm") {
        "WebAssembly (WASM)"
    } else if bytes.starts_with(b"%PDF-") {
        "PDF Document"
    } else if bytes.starts_with(b"SQLite format 3\0") {
        "SQLite 3 Database"
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "PNG Image"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "JPEG Image"
    } else if bytes.starts_with(b"GIF8") {
        "GIF Image"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "WebP Image"
    } else {
        "Unknown / Text"
    }
}

pub fn format_hex_dump(bytes: &[u8], max_bytes: usize) -> Vec<String> {
    let slice = &bytes[..bytes.len().min(max_bytes)];
    let mut rows = Vec::with_capacity(slice.len().div_ceil(16));
    for (row_idx, chunk) in slice.chunks(16).enumerate() {
        use std::fmt::Write;
        let offset = row_idx * 16;
        let mut line = format!("{offset:08x}  ");
        for i in 0..16 {
            if let Some(b) = chunk.get(i) {
                let _ = write!(&mut line, "{b:02x} ");
            } else {
                line.push_str("   ");
            }
            if i == 7 {
                line.push(' ');
            }
        }
        line.push_str(" |");
        for &b in chunk {
            let ch = if (0x20..=0x7e).contains(&b) {
                b as char
            } else {
                '.'
            };
            line.push(ch);
        }
        line.push('|');
        rows.push(line);
    }
    rows
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinaryFileInspect {
    pub rel_path: String,
    pub file_size: u64,
    pub magic: String,
    pub sha256_hex: String,
    pub sha256_truncated: bool,
    pub hex_lines: Vec<String>,
}

pub fn inspect_binary_file_head(
    workspace: &Path,
    rel_path: &str,
    max_hex_bytes: usize,
) -> anyhow::Result<BinaryFileInspect> {
    use std::io::Read;
    let clean = validate_safe_rel_path(rel_path)?;
    let full = workspace.join(&clean);
    let canon_ws = std::fs::canonicalize(workspace)?;
    let canon_target = std::fs::canonicalize(&full)?;
    anyhow::ensure!(
        canon_target.starts_with(&canon_ws),
        "Refusing to read outside workspace"
    );
    let meta = std::fs::metadata(&canon_target)?;
    let file_size = meta.len();
    const HASH_CAP: usize = 4 * 1024 * 1024;
    let sha256_truncated = file_size > HASH_CAP as u64;
    let head_cap = max_hex_bytes.clamp(64, 4096);
    let mut reader = std::fs::File::open(&canon_target)?.take(HASH_CAP as u64);
    let mut hasher = Sha256Hasher::new();
    let mut head_buf = Vec::with_capacity((file_size as usize).min(head_cap));
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        hasher.update(&chunk[..n]);
        if head_buf.len() < head_cap {
            let keep = n.min(head_cap - head_buf.len());
            head_buf.extend_from_slice(&chunk[..keep]);
        }
    }
    Ok(BinaryFileInspect {
        rel_path: clean.to_string_lossy().replace('\\', "/"),
        file_size,
        magic: detect_binary_magic(&head_buf).to_string(),
        sha256_hex: hasher.finalize_hex(),
        sha256_truncated,
        hex_lines: format_hex_dump(&head_buf, head_cap),
    })
}

// ---------------------------------------------------------------------------
// Wave 20 #11: TOML / YAML Pre-flight Validator & Section Outline
// ---------------------------------------------------------------------------

pub fn is_toml_or_yaml_path(rel_path: &str) -> bool {
    let lower = rel_path.trim().to_ascii_lowercase();
    lower.ends_with(".toml") || lower.ends_with(".yml") || lower.ends_with(".yaml")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigLintFinding {
    pub line: usize,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigSectionItem {
    pub path: String,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigInspectResult {
    pub format: String,
    pub findings: Vec<ConfigLintFinding>,
    pub sections: Vec<ConfigSectionItem>,
}

fn strip_hash_comment_outside_quotes(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_escape = false;
    for ch in line.chars() {
        if prev_escape {
            out.push(ch);
            prev_escape = false;
            continue;
        }
        if ch == '\\' && in_double {
            out.push(ch);
            prev_escape = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        } else if ch == '#' && !in_single && !in_double {
            break;
        }
        out.push(ch);
    }
    out
}

fn has_unclosed_single_line_quotes(line: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_escape = false;
    for ch in line.chars() {
        if prev_escape {
            prev_escape = false;
            continue;
        }
        if ch == '\\' && in_double {
            prev_escape = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        }
    }
    in_single || in_double
}

pub fn inspect_toml_or_yaml(rel_path: &str, content: &str) -> ConfigInspectResult {
    let lower = rel_path.trim().to_ascii_lowercase();
    let is_toml = lower.ends_with(".toml");
    let mut findings = Vec::new();
    let mut sections = Vec::new();

    if is_toml {
        let mut seen_tables: HashSet<String> = HashSet::new();
        let mut bracket_depth: i32 = 0;
        let mut brace_depth: i32 = 0;
        let mut in_multiline_double = false;
        let mut in_multiline_single = false;

        for (idx, raw_line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed_raw = raw_line.trim();
            if in_multiline_double {
                if trimmed_raw.contains("\"\"\"") {
                    in_multiline_double = false;
                }
                continue;
            }
            if in_multiline_single {
                if trimmed_raw.contains("'''") {
                    in_multiline_single = false;
                }
                continue;
            }

            if raw_line.contains("\"\"\"") {
                let count = raw_line.matches("\"\"\"").count();
                if count % 2 == 1 {
                    in_multiline_double = true;
                }
                continue;
            }
            if raw_line.contains("'''") {
                let count = raw_line.matches("'''").count();
                if count % 2 == 1 {
                    in_multiline_single = true;
                }
                continue;
            }

            let clean = strip_hash_comment_outside_quotes(raw_line);
            let trimmed = clean.trim();
            if trimmed.is_empty() {
                continue;
            }

            // Track brackets/braces outside strings
            let mut in_sq = false;
            let mut in_dq = false;
            let mut esc = false;
            for ch in trimmed.chars() {
                if esc {
                    esc = false;
                    continue;
                }
                if ch == '\\' && in_dq {
                    esc = true;
                    continue;
                }
                if ch == '\'' && !in_dq {
                    in_sq = !in_sq;
                } else if ch == '"' && !in_sq {
                    in_dq = !in_dq;
                } else if !in_sq && !in_dq {
                    match ch {
                        '[' => bracket_depth += 1,
                        ']' => bracket_depth -= 1,
                        '{' => brace_depth += 1,
                        '}' => brace_depth -= 1,
                        _ => {}
                    }
                }
            }

            if trimmed.starts_with('[') && bracket_depth == 0 {
                if trimmed.starts_with("[[") && trimmed.ends_with("]]") {
                    let name = trimmed[2..trimmed.len() - 2].trim();
                    if !name.is_empty() {
                        sections.push(ConfigSectionItem {
                            path: format!("[[{name}]]"),
                            line: line_no,
                        });
                    }
                } else if trimmed.ends_with(']') && trimmed.len() >= 2 {
                    let name = trimmed[1..trimmed.len() - 1].trim();
                    if name.is_empty() {
                        findings.push(ConfigLintFinding {
                            line: line_no,
                            message: "Empty TOML table header".to_string(),
                        });
                    } else {
                        if !seen_tables.insert(name.to_string()) {
                            findings.push(ConfigLintFinding {
                                line: line_no,
                                message: format!("Duplicate TOML table [{name}]"),
                            });
                        }
                        sections.push(ConfigSectionItem {
                            path: format!("[{name}]"),
                            line: line_no,
                        });
                    }
                } else {
                    findings.push(ConfigLintFinding {
                        line: line_no,
                        message: "Malformed TOML section header".to_string(),
                    });
                }
                continue;
            }

            if has_unclosed_single_line_quotes(trimmed) {
                findings.push(ConfigLintFinding {
                    line: line_no,
                    message: "Unclosed string literal".to_string(),
                });
            } else if bracket_depth == 0
                && brace_depth == 0
                && !trimmed.contains('=')
                && !trimmed.starts_with('[')
            {
                findings.push(ConfigLintFinding {
                    line: line_no,
                    message: "Expected `key = value` in TOML line".to_string(),
                });
            }
        }
        if bracket_depth != 0 || brace_depth != 0 {
            findings.push(ConfigLintFinding {
                line: content.lines().count().max(1),
                message: "Unbalanced `[` or `{` in TOML file".to_string(),
            });
        }
        return ConfigInspectResult {
            format: "TOML".to_string(),
            findings,
            sections,
        };
    }

    // YAML checks & top/second level outline
    let mut seen_top_keys: HashSet<String> = HashSet::new();
    let mut top_key = String::new();
    let mut in_block_scalar_indent: Option<usize> = None;

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        if raw_line.starts_with('\t')
            || raw_line
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .any(|c| c == '\t')
        {
            findings.push(ConfigLintFinding {
                line: line_no,
                message: "YAML forbids tab characters for indentation".to_string(),
            });
        }
        let clean = strip_hash_comment_outside_quotes(raw_line);
        let trimmed = clean.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed == "..." {
            if trimmed == "---" {
                seen_top_keys.clear();
                top_key.clear();
                in_block_scalar_indent = None;
            }
            continue;
        }
        let indent = raw_line.chars().take_while(|c| *c == ' ').count();
        if let Some(base_indent) = in_block_scalar_indent {
            if indent > base_indent {
                continue;
            }
            in_block_scalar_indent = None;
        }

        if has_unclosed_single_line_quotes(trimmed) {
            findings.push(ConfigLintFinding {
                line: line_no,
                message: "Unclosed quote in YAML line".to_string(),
            });
        }

        if !trimmed.starts_with('-') {
            if let Some((k, rest)) = trimmed.split_once(':') {
                let key = k.trim();
                let after = rest.trim();
                if after == "|" || after == ">" || after == "|-" || after == ">-" {
                    in_block_scalar_indent = Some(indent);
                }
                if !key.is_empty() && (after.is_empty() || rest.starts_with(' ')) {
                    if indent == 0 {
                        if !seen_top_keys.insert(key.to_string()) {
                            findings.push(ConfigLintFinding {
                                line: line_no,
                                message: format!("Duplicate top-level YAML key `{key}`"),
                            });
                        }
                        top_key = key.to_string();
                        sections.push(ConfigSectionItem {
                            path: key.to_string(),
                            line: line_no,
                        });
                    } else if indent == 2 && !top_key.is_empty() && sections.len() < 40 {
                        sections.push(ConfigSectionItem {
                            path: format!("{top_key}.{key}"),
                            line: line_no,
                        });
                    }
                }
            }
        }
    }

    ConfigInspectResult {
        format: "YAML".to_string(),
        findings,
        sections,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_readonly_query_aborts_recursive_cte_on_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("test.sqlite");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch("CREATE TABLE t(x INTEGER); INSERT INTO t VALUES (1);")
                .unwrap();
        }
        let err = run_sqlite_readonly_query_with_timeout(
            dir.path(),
            "test.sqlite",
            "WITH RECURSIVE r(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM r) SELECT max(x) FROM r",
            10,
            std::time::Duration::from_millis(120),
        )
        .unwrap_err();
        assert!(
            err.to_string().to_ascii_lowercase().contains("interrupt")
                || err.to_string().to_ascii_lowercase().contains("query"),
            "unexpected error: {err:#}"
        );
    }
}
