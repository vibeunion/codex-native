use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

use super::docx::character_reference;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableData {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug)]
pub struct TableQuery<'a> {
    pub filter_col: Option<&'a str>,
    pub filter_op: Option<&'a str>,
    pub filter_val: Option<&'a str>,
    pub select_cols: Option<&'a [String]>,
    pub sort_by: Option<&'a str>,
    pub ascending: bool,
    pub limit: Option<usize>,
}

impl TableData {
    pub fn new(headers: Vec<String>, rows: Vec<Vec<String>>) -> Self {
        Self { headers, rows }
    }

    pub fn parse_csv(content: &str, delimiter: char) -> Result<Self> {
        let mut rows = Vec::new();
        let mut current_row = Vec::new();
        let mut current_field = String::new();
        let mut in_quotes = false;
        let mut quote_closed = false;
        let mut record_started = false;
        let mut chars = content.chars().peekable();

        while let Some(ch) = chars.next() {
            record_started = true;
            if in_quotes {
                if ch == '"' {
                    if chars.peek() == Some(&'"') {
                        // Escaped quote: ""
                        chars.next();
                        current_field.push('"');
                    } else {
                        in_quotes = false;
                        quote_closed = true;
                    }
                } else {
                    current_field.push(ch);
                }
            } else {
                if ch == '"' {
                    if !current_field.is_empty() || quote_closed {
                        bail!("Unexpected quote in an unquoted CSV field");
                    }
                    in_quotes = true;
                } else if ch == delimiter {
                    current_row.push(std::mem::take(&mut current_field));
                    quote_closed = false;
                } else if ch == '\n' || ch == '\r' {
                    if ch == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    current_row.push(std::mem::take(&mut current_field));
                    rows.push(std::mem::take(&mut current_row));
                    record_started = false;
                    quote_closed = false;
                } else {
                    if quote_closed {
                        bail!("Unexpected character after a closing CSV quote");
                    }
                    current_field.push(ch);
                }
            }
        }

        if in_quotes {
            bail!("Unterminated quoted CSV field");
        }
        if record_started {
            current_row.push(current_field);
            rows.push(current_row);
        }

        if rows.is_empty() {
            bail!("CSV / TSV content is empty");
        }

        let headers = rows.remove(0);
        for (index, row) in rows.iter().enumerate() {
            if row.len() != headers.len() {
                bail!(
                    "CSV row {} has {} fields; expected {}",
                    index + 2,
                    row.len(),
                    headers.len()
                );
            }
        }
        Ok(Self { headers, rows })
    }

    pub fn to_csv(&self, delimiter: char) -> String {
        let mut out = String::new();
        let quote_field = |s: &str| -> String {
            if s.contains(delimiter) || s.contains('"') || s.contains('\n') || s.contains('\r') {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };

        let header_line = self
            .headers
            .iter()
            .map(|h| quote_field(h))
            .collect::<Vec<_>>()
            .join(&delimiter.to_string());
        out.push_str(&header_line);
        out.push('\n');

        for row in &self.rows {
            let row_line = row
                .iter()
                .map(|f| quote_field(f))
                .collect::<Vec<_>>()
                .join(&delimiter.to_string());
            out.push_str(&row_line);
            out.push('\n');
        }

        out
    }

    pub fn to_markdown(&self) -> String {
        if self.headers.is_empty() {
            return String::new();
        }

        let headers: Vec<String> = self
            .headers
            .iter()
            .map(|cell| markdown_cell(cell))
            .collect();
        let rows: Vec<Vec<String>> = self
            .rows
            .iter()
            .map(|row| row.iter().map(|cell| markdown_cell(cell)).collect())
            .collect();
        let col_count = headers.len();
        let mut col_widths = vec![3; col_count];

        for (i, h) in headers.iter().enumerate() {
            col_widths[i] = col_widths[i].max(unicode_width(h));
        }

        for row in &rows {
            for (i, cell) in row.iter().enumerate() {
                if i < col_count {
                    col_widths[i] = col_widths[i].max(unicode_width(cell));
                }
            }
        }

        let mut out = String::new();

        // Header row
        out.push_str("| ");
        for (i, h) in headers.iter().enumerate() {
            out.push_str(h);
            out.push_str(&" ".repeat(col_widths[i].saturating_sub(unicode_width(h))));
            out.push_str(" | ");
        }
        out.pop();
        out.push('\n');

        // Separator row
        out.push_str("| ");
        for width in &col_widths {
            out.push_str(&"-".repeat(*width));
            out.push_str(" | ");
        }
        out.pop();
        out.push('\n');

        // Data rows
        for row in &rows {
            out.push_str("| ");
            for (i, width) in col_widths.iter().enumerate().take(col_count) {
                let cell = row.get(i).map(|s| s.as_str()).unwrap_or("");
                out.push_str(cell);
                out.push_str(&" ".repeat(width.saturating_sub(unicode_width(cell))));
                out.push_str(" | ");
            }
            out.pop();
            out.push('\n');
        }

        out
    }

    pub fn parse_markdown(md: &str) -> Result<Self> {
        let lines: Vec<&str> = md
            .lines()
            .map(|l| l.trim())
            .filter(|l| l.starts_with('|'))
            .collect();
        if lines.len() < 2 {
            bail!("Markdown table must contain at least a header row and a separator line");
        }

        let headers = markdown_row(lines[0])?;
        let separators = markdown_row(lines[1])?;
        if separators.len() != headers.len()
            || !separators.iter().all(|cell| markdown_separator(cell))
        {
            bail!("Invalid Markdown table separator");
        }
        let rows = lines[2..]
            .iter()
            .map(|line| markdown_row(line))
            .collect::<Result<Vec<_>>>()?;
        for (index, row) in rows.iter().enumerate() {
            if row.len() != headers.len() {
                bail!(
                    "Markdown row {} has {} cells; expected {}",
                    index + 3,
                    row.len(),
                    headers.len()
                );
            }
        }

        Ok(Self { headers, rows })
    }

    pub fn query(&self, query: TableQuery<'_>) -> Result<Self> {
        let TableQuery {
            filter_col,
            filter_op,
            filter_val,
            select_cols,
            sort_by,
            ascending,
            limit,
        } = query;
        match (filter_col, filter_op, filter_val) {
            (None, None, None) => {}
            (
                Some(_),
                Some(
                    "=" | "==" | "eq" | "!=" | "neq" | "contains" | ">" | "gt" | "<" | "lt" | ">="
                    | "gte" | "<=" | "lte",
                ),
                Some(_),
            ) => {}
            (Some(_), Some(op), Some(_)) => bail!("Unknown filter operator: '{}'", op),
            _ => bail!("Filter requires column, operator and value together"),
        }
        for col in sort_by
            .into_iter()
            .chain(select_cols.into_iter().flatten().map(String::as_str))
        {
            if !self.headers.iter().any(|header| header == col) {
                bail!("Unknown column: '{}'", col);
            }
        }
        let col_idx_map: HashMap<&str, usize> = self
            .headers
            .iter()
            .enumerate()
            .map(|(i, h)| (h.as_str(), i))
            .collect();

        // 1. Filter rows by index to avoid cloning rows that will be discarded
        let mut row_indices: Vec<usize> = if let (Some(col), Some(op), Some(val)) =
            (filter_col, filter_op, filter_val)
        {
            let col_idx = *col_idx_map
                .get(col)
                .ok_or_else(|| anyhow!("Filter column '{}' not found in headers", col))?;
            let val_lower = (op == "contains").then(|| val.to_lowercase());
            let val_num = if matches!(op, ">" | "gt" | "<" | "lt" | ">=" | "gte" | "<=" | "lte") {
                val.parse::<f64>().ok()
            } else {
                None
            };
            self.rows
                .iter()
                .enumerate()
                .filter_map(|(ridx, row)| {
                    let cell = row.get(col_idx).map(|s| s.as_str()).unwrap_or("");
                    let matched = match op {
                        "=" | "==" | "eq" => cell == val,
                        "!=" | "neq" => cell != val,
                        "contains" => val_lower
                            .as_deref()
                            .is_some_and(|v| cnx_protocol::util::contains_ignore_case(cell, v)),
                        ">" | "gt" => {
                            if let (Ok(c_num), Some(v_num)) = (cell.parse::<f64>(), val_num) {
                                c_num > v_num
                            } else {
                                cell > val
                            }
                        }
                        "<" | "lt" => {
                            if let (Ok(c_num), Some(v_num)) = (cell.parse::<f64>(), val_num) {
                                c_num < v_num
                            } else {
                                cell < val
                            }
                        }
                        ">=" | "gte" => {
                            if let (Ok(c_num), Some(v_num)) = (cell.parse::<f64>(), val_num) {
                                c_num >= v_num
                            } else {
                                cell >= val
                            }
                        }
                        "<=" | "lte" => {
                            if let (Ok(c_num), Some(v_num)) = (cell.parse::<f64>(), val_num) {
                                c_num <= v_num
                            } else {
                                cell <= val
                            }
                        }
                        _ => unreachable!("filter operator validated above"),
                    };
                    matched.then_some(ridx)
                })
                .collect()
        } else {
            (0..self.rows.len()).collect()
        };

        // 2. Sort row indices with pre-parsed numeric sort keys (Schwartzian transform)
        if let Some(sort_col) = sort_by {
            if let Some(&col_idx) = col_idx_map.get(sort_col) {
                let mut keyed: Vec<(usize, Option<f64>)> = row_indices
                    .into_iter()
                    .map(|idx| {
                        let parsed = self.rows[idx]
                            .get(col_idx)
                            .and_then(|s| s.parse::<f64>().ok());
                        (idx, parsed)
                    })
                    .collect();
                keyed.sort_by(|&(idx_a, num_a), &(idx_b, num_b)| {
                    let val_a = self.rows[idx_a]
                        .get(col_idx)
                        .map(|s| s.as_str())
                        .unwrap_or("");
                    let val_b = self.rows[idx_b]
                        .get(col_idx)
                        .map(|s| s.as_str())
                        .unwrap_or("");
                    let ord = match (num_a, num_b) {
                        (Some(na), Some(nb)) => na.total_cmp(&nb),
                        _ => val_a.cmp(val_b),
                    };
                    if ascending {
                        ord
                    } else {
                        ord.reverse()
                    }
                });
                row_indices = keyed.into_iter().map(|(idx, _)| idx).collect();
            }
        }

        // 3. Limit before cloning or projecting rows
        if let Some(lim) = limit {
            row_indices.truncate(lim);
        }

        // 4. Project & materialize selected rows once
        if let Some(sel) = select_cols {
            let mut new_headers = Vec::new();
            let mut new_indices = Vec::new();
            for s in sel {
                if let Some(&idx) = col_idx_map.get(s.as_str()) {
                    new_headers.push(s.clone());
                    new_indices.push(idx);
                }
            }
            let projected_rows = row_indices
                .into_iter()
                .map(|ridx| {
                    let r = &self.rows[ridx];
                    new_indices
                        .iter()
                        .map(|&i| r.get(i).cloned().unwrap_or_default())
                        .collect()
                })
                .collect();
            Ok(Self {
                headers: new_headers,
                rows: projected_rows,
            })
        } else {
            let rows = row_indices
                .into_iter()
                .map(|ridx| self.rows[ridx].clone())
                .collect();
            Ok(Self {
                headers: self.headers.clone(),
                rows,
            })
        }
    }

    pub fn column_stats(&self, col_name: &str) -> Result<Value> {
        let col_idx = self
            .headers
            .iter()
            .position(|h| h == col_name)
            .ok_or_else(|| anyhow!("Column '{}' not found in table", col_name))?;

        let mut nums = Vec::new();
        let mut non_empty_count = 0;

        for row in &self.rows {
            if let Some(val) = row.get(col_idx) {
                if !val.trim().is_empty() {
                    non_empty_count += 1;
                    if let Ok(n) = val.trim().replace(',', "").parse::<f64>() {
                        if n.is_finite() {
                            nums.push(n);
                        }
                    }
                }
            }
        }

        if nums.is_empty() {
            return Ok(json!({
                "column": col_name,
                "total_rows": self.rows.len(),
                "non_empty_rows": non_empty_count,
                "is_numeric": false,
            }));
        }

        nums.sort_by(f64::total_cmp);
        let count = nums.len();
        let sum: f64 = nums.iter().sum();
        let mean = sum / (count as f64);
        let min = nums[0];
        let max = nums[count - 1];
        let median = if count % 2 == 1 {
            nums[count / 2]
        } else {
            (nums[count / 2 - 1] + nums[count / 2]) / 2.0
        };

        Ok(json!({
            "column": col_name,
            "total_rows": self.rows.len(),
            "numeric_count": count,
            "sum": sum,
            "mean": mean,
            "median": median,
            "min": min,
            "max": max,
            "range": max - min
        }))
    }
}

pub(super) fn unicode_width(s: &str) -> usize {
    s.chars().map(|c| if c as u32 > 0x7f { 2 } else { 1 }).sum()
}

fn markdown_cell(cell: &str) -> String {
    let content_start = cell.len() - cell.trim_start().len();
    let content_end = cell.trim_end().len();
    let mut escaped = String::new();
    for (index, ch) in cell.char_indices() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '|' => escaped.push_str("\\|"),
            '\n' => escaped.push_str("<br>"),
            '\r' => escaped.push_str("&#13;"),
            '\t' => escaped.push_str("&#9;"),
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            ch if ch.is_whitespace() && (index < content_start || index >= content_end) => {
                escaped.push_str(&format!("&#{};", ch as u32));
            }
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn markdown_row(line: &str) -> Result<Vec<String>> {
    let inner = line
        .strip_prefix('|')
        .and_then(|inner| inner.strip_suffix('|'))
        .ok_or_else(|| anyhow!("Markdown rows require opening and closing pipes"))?;
    let trailing_backslashes = inner
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'\\')
        .count();
    if trailing_backslashes % 2 == 1 {
        bail!("Markdown rows require an unescaped closing pipe");
    }
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if matches!(chars.peek(), Some('\\' | '|')) => cell.push(chars.next().unwrap()),
            '|' => cells.push(markdown_cell_text(&std::mem::take(&mut cell))),
            _ => cell.push(ch),
        }
    }
    cells.push(markdown_cell_text(&cell));
    Ok(cells)
}

fn markdown_separator(cell: &str) -> bool {
    let cell = cell.strip_prefix(':').unwrap_or(cell);
    let cell = cell.strip_suffix(':').unwrap_or(cell);
    cell.len() >= 3 && cell.chars().all(|ch| ch == '-')
}

fn markdown_cell_text(cell: &str) -> String {
    let with_breaks = cell
        .trim()
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n");
    let mut remaining = with_breaks.as_str();
    let mut decoded = String::new();
    while let Some(ch) = remaining.chars().next() {
        if let Some((character, bytes)) = character_reference(remaining) {
            decoded.push(character);
            remaining = &remaining[bytes..];
        } else {
            decoded.push(ch);
            remaining = &remaining[ch.len_utf8()..];
        }
    }
    decoded
}
