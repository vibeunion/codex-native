use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignAuditSeverity {
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignAuditCategory {
    HardcodedColor,
    OffGridSpacing,
    LowContrast,
    MissingAccessibility,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignAuditFinding {
    pub file: String,
    pub line: usize,
    pub severity: DesignAuditSeverity,
    pub category: DesignAuditCategory,
    pub message: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputedDomNodeStyle {
    pub selector: String,
    pub tag: String,
    pub foreground_hex: Option<String>,
    pub background_hex: Option<String>,
    pub aria_label: Option<String>,
    pub has_visible_text: bool,
    pub has_focus_indicator: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignAuditReport {
    pub files_scanned: usize,
    pub dom_nodes_scanned: usize,
    pub findings: Vec<DesignAuditFinding>,
}

impl DesignAuditReport {
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty()
    }

    pub fn count_by_category(&self, cat: DesignAuditCategory) -> usize {
        self.findings.iter().filter(|f| f.category == cat).count()
    }
}

fn parse_hex_rgb(raw: &str) -> Option<(u8, u8, u8)> {
    let hex = raw.trim().strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
            Some((r * 17, g * 17, b * 17))
        }
        6 | 8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b))
        }
        _ => None,
    }
}

fn srgb_channel_luminance(c: u8) -> f64 {
    let v = (c as f64) / 255.0;
    if v <= 0.03928 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Computes the WCAG 2.1 contrast ratio (`1.0..=21.0`) between two hex colors.
pub fn check_wcag_contrast_ratio(fg_hex: &str, bg_hex: &str) -> Option<f64> {
    let (fr, fg, fb) = parse_hex_rgb(fg_hex)?;
    let (br, bg, bb) = parse_hex_rgb(bg_hex)?;
    let l1 = 0.2126 * srgb_channel_luminance(fr)
        + 0.7152 * srgb_channel_luminance(fg)
        + 0.0722 * srgb_channel_luminance(fb);
    let l2 = 0.2126 * srgb_channel_luminance(br)
        + 0.7152 * srgb_channel_luminance(bg)
        + 0.0722 * srgb_channel_luminance(bb);
    let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    Some((lighter + 0.05) / (darker + 0.05))
}

fn is_token_definition_file(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    lower.ends_with("theme.rs")
        || lower.contains("tokens.")
        || lower.contains("variables.")
        || lower.contains("palette.")
        || lower.contains("tailwind.config")
}

fn is_ui_source_file(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    [".tsx", ".jsx", ".vue", ".svelte", ".css", ".scss", ".rs"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn extract_hex_tokens_in_line(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if prev_ok {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end].is_ascii_hexdigit() {
                    end += 1;
                }
                let len = end - start;
                let next_ok = end >= bytes.len()
                    || (!bytes[end].is_ascii_alphanumeric() && bytes[end] != b'_');
                if matches!(len, 3 | 6 | 8) && next_ok {
                    out.push(line[i..end].to_string());
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn extract_css_prop_hex(line_lower: &str, prop_name: &str) -> Option<String> {
    for (idx, _) in line_lower.match_indices(prop_name) {
        if idx > 0 {
            let prev = line_lower.as_bytes()[idx - 1];
            if prev == b'-' || prev.is_ascii_alphanumeric() {
                continue;
            }
        }
        let after = line_lower[idx + prop_name.len()..].trim_start();
        if let Some(val) = after.strip_prefix(':') {
            let segment = val.split(';').next().unwrap_or(val);
            let hexes = extract_hex_tokens_in_line(segment);
            if let Some(first) = hexes.into_iter().next() {
                return Some(first);
            }
        }
    }
    None
}

fn detect_off_grid_px_value(line: &str) -> Option<u32> {
    let lower = line.to_ascii_lowercase();
    let is_spacing_ctx = lower.contains("margin")
        || lower.contains("padding")
        || lower.contains("gap")
        || lower.contains(".p(")
        || lower.contains(".px(")
        || lower.contains(".py(")
        || lower.contains(".m(")
        || lower.contains(".mx(")
        || lower.contains(".my(");
    if !is_spacing_ctx {
        return None;
    }
    let check_num = |n: u32| -> bool { n > 4 && !matches!(n, 6 | 10 | 14) && !n.is_multiple_of(4) };
    // Check CSS `<N>px`
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i + 2 < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 2 <= bytes.len() && &bytes[i..i + 2] == b"px" {
                let after_px_ok = i + 2 >= bytes.len() || !bytes[i + 2].is_ascii_alphabetic();
                if after_px_ok {
                    if let Ok(val) = lower[start..i].parse::<u32>() {
                        if check_num(val) {
                            return Some(val);
                        }
                    }
                }
            }
        }
        i += 1;
    }
    // Check GPUI `px(17.)`
    if let Some(pos) = lower.find("px(") {
        let rest = &lower[pos + 3..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(val) = digits.parse::<u32>() {
            if check_num(val) {
                return Some(val);
            }
        }
    }
    None
}

/// Performs static design-system & accessibility checks on a single UI source file.
pub fn audit_source_design_tokens(rel_path: &str, content: &str) -> Vec<DesignAuditFinding> {
    if !is_ui_source_file(rel_path) {
        return Vec::new();
    }
    let skip_color_literals = is_token_definition_file(rel_path);
    let is_style_or_markup = !rel_path.to_ascii_lowercase().ends_with(".rs");
    let mut findings = Vec::new();

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();

        if !skip_color_literals && !lower.contains("var(--") {
            if is_style_or_markup {
                let hexes = extract_hex_tokens_in_line(trimmed);
                if let Some(first_hex) = hexes.first() {
                    findings.push(DesignAuditFinding {
                        file: rel_path.to_string(),
                        line: line_no,
                        severity: DesignAuditSeverity::Warning,
                        category: DesignAuditCategory::HardcodedColor,
                        message: format!(
                            "Hardcoded color literal `{first_hex}` bypasses semantic theme tokens"
                        ),
                        snippet: trimmed.chars().take(120).collect(),
                    });
                }
            } else if trimmed.contains("rgb(0x") || trimmed.contains("rgba(0x") {
                findings.push(DesignAuditFinding {
                    file: rel_path.to_string(),
                    line: line_no,
                    severity: DesignAuditSeverity::Warning,
                    category: DesignAuditCategory::HardcodedColor,
                    message: "Hardcoded GPUI hex color `rgb(0x...)` bypasses `ThemeColors` semantic fields".into(),
                    snippet: trimmed.chars().take(120).collect(),
                });
            }
        }

        if let (Some(fg), Some(bg)) = (
            extract_css_prop_hex(&lower, "color"),
            extract_css_prop_hex(&lower, "background-color")
                .or_else(|| extract_css_prop_hex(&lower, "background")),
        ) {
            if let Some(ratio) = check_wcag_contrast_ratio(&fg, &bg) {
                if ratio < 4.5 {
                    findings.push(DesignAuditFinding {
                        file: rel_path.to_string(),
                        line: line_no,
                        severity: DesignAuditSeverity::Error,
                        category: DesignAuditCategory::LowContrast,
                        message: format!(
                            "Foreground `{fg}` on `{bg}` has contrast ratio {ratio:.2}:1 (below WCAG AA 4.5:1)"
                        ),
                        snippet: trimmed.chars().take(120).collect(),
                    });
                }
            }
        }

        if let Some(px_val) = detect_off_grid_px_value(trimmed) {
            findings.push(DesignAuditFinding {
                file: rel_path.to_string(),
                line: line_no,
                severity: DesignAuditSeverity::Warning,
                category: DesignAuditCategory::OffGridSpacing,
                message: format!("Off-grid spacing `{px_val}px` breaks the 4pt/8pt spacing scale"),
                snippet: trimmed.chars().take(120).collect(),
            });
        }

        if is_style_or_markup {
            if lower.contains("<img ") && !lower.contains("alt=") && !lower.contains("aria-hidden")
            {
                findings.push(DesignAuditFinding {
                    file: rel_path.to_string(),
                    line: line_no,
                    severity: DesignAuditSeverity::Error,
                    category: DesignAuditCategory::MissingAccessibility,
                    message: "`<img>` element is missing an `alt` attribute".into(),
                    snippet: trimmed.chars().take(120).collect(),
                });
            }
            if (lower.contains("<button") && lower.contains("/>"))
                && !lower.contains("aria-label")
                && !lower.contains("title=")
            {
                findings.push(DesignAuditFinding {
                    file: rel_path.to_string(),
                    line: line_no,
                    severity: DesignAuditSeverity::Error,
                    category: DesignAuditCategory::MissingAccessibility,
                    message: "Self-closing `<button />` is missing `aria-label`".into(),
                    snippet: trimmed.chars().take(120).collect(),
                });
            }
            if (lower.contains("outline: none") || lower.contains("outline:none"))
                && !content.to_ascii_lowercase().contains("focus-visible")
            {
                findings.push(DesignAuditFinding {
                    file: rel_path.to_string(),
                    line: line_no,
                    severity: DesignAuditSeverity::Warning,
                    category: DesignAuditCategory::MissingAccessibility,
                    message: "`outline: none` removes keyboard focus ring without `:focus-visible` fallback".into(),
                    snippet: trimmed.chars().take(120).collect(),
                });
            }
        }
    }

    findings
}

/// Evaluates live CDP computed DOM nodes for contrast and interactive accessibility compliance.
pub fn audit_computed_dom_styles(dom_nodes: &[ComputedDomNodeStyle]) -> Vec<DesignAuditFinding> {
    let mut findings = Vec::new();
    for (idx, node) in dom_nodes.iter().enumerate() {
        if let (Some(fg), Some(bg)) = (&node.foreground_hex, &node.background_hex) {
            if let Some(ratio) = check_wcag_contrast_ratio(fg, bg) {
                if ratio < 4.5 {
                    findings.push(DesignAuditFinding {
                        file: format!("cdp://dom/{}", node.selector),
                        line: idx + 1,
                        severity: DesignAuditSeverity::Error,
                        category: DesignAuditCategory::LowContrast,
                        message: format!(
                            "Computed DOM contrast on `{}` (`{fg}` over `{bg}`) is {ratio:.2}:1 (< 4.5:1)",
                            node.selector
                        ),
                        snippet: format!("<{}> {}", node.tag, node.selector),
                    });
                }
            }
        }
        let tag_l = node.tag.to_ascii_lowercase();
        let interactive = matches!(
            tag_l.as_str(),
            "button" | "a" | "input" | "select" | "textarea"
        );
        let has_aria = node
            .aria_label
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if interactive && !node.has_visible_text && !has_aria {
            findings.push(DesignAuditFinding {
                file: format!("cdp://dom/{}", node.selector),
                line: idx + 1,
                severity: DesignAuditSeverity::Error,
                category: DesignAuditCategory::MissingAccessibility,
                message: format!(
                    "Interactive `<{}>` (`{}`) lacks visible label and `aria-label`",
                    node.tag, node.selector
                ),
                snippet: node.selector.clone(),
            });
        }
        if interactive && !node.has_focus_indicator {
            findings.push(DesignAuditFinding {
                file: format!("cdp://dom/{}", node.selector),
                line: idx + 1,
                severity: DesignAuditSeverity::Warning,
                category: DesignAuditCategory::MissingAccessibility,
                message: format!(
                    "Interactive `<{}>` (`{}`) has no keyboard focus indicator",
                    node.tag, node.selector
                ),
                snippet: node.selector.clone(),
            });
        }
    }
    findings
}

/// Audits a list of modified workspace UI files plus optional live CDP computed DOM nodes.
pub fn audit_workspace_design_system(
    workspace: &Path,
    target_files: &[String],
    dom_nodes: &[ComputedDomNodeStyle],
) -> DesignAuditReport {
    let mut findings = Vec::new();
    let mut files_scanned = 0usize;
    for rel in target_files.iter().take(64) {
        if !is_ui_source_file(rel) {
            continue;
        }
        let full = workspace.join(rel);
        let Ok(meta) = std::fs::metadata(&full) else {
            continue;
        };
        if !meta.is_file() || meta.len() > 512 * 1024 {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&full) else {
            continue;
        };
        files_scanned += 1;
        findings.extend(audit_source_design_tokens(rel, &content));
    }
    findings.extend(audit_computed_dom_styles(dom_nodes));
    DesignAuditReport {
        files_scanned,
        dom_nodes_scanned: dom_nodes.len(),
        findings,
    }
}

/// Formats a ready-to-send agent remediation prompt for non-empty design audit findings.
pub fn build_design_fix_prompt(report: &DesignAuditReport) -> String {
    if report.findings.is_empty() {
        return "Design-system and accessibility audit passed with 0 issues.".into();
    }
    let mut lines = vec![format!(
        "Fix the following {} design-system & accessibility issue(s) using semantic theme tokens, 4pt/8pt spacing grid values, WCAG AA (>= 4.5:1) contrast, and accessible labels/focus rings:",
        report.findings.len()
    )];
    for f in report.findings.iter().take(25) {
        lines.push(format!(
            "- `{}:{}` [{:?}/{:?}] {} (`{}`)",
            f.file, f.line, f.severity, f.category, f.message, f.snippet
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wcag_contrast_and_static_ui_audit_catch_tokens_spacing_and_a11y() {
        let high = check_wcag_contrast_ratio("#111827", "#ffffff").unwrap();
        assert!(high > 15.0);
        let low = check_wcag_contrast_ratio("#9ca3af", "#ffffff").unwrap();
        assert!(low < 4.5);

        let sample_tsx = r#"
export function Card() {
  return (
    <div style="color: #999999; background-color: #ffffff; padding: 17px; outline: none;">
      <img src="/hero.png" />
      <button className="icon-btn" />
    </div>
  );
}
"#;
        let findings = audit_source_design_tokens("src/components/Card.tsx", sample_tsx);
        assert!(findings
            .iter()
            .any(|f| f.category == DesignAuditCategory::HardcodedColor));
        assert!(findings
            .iter()
            .any(|f| f.category == DesignAuditCategory::LowContrast));
        assert!(findings
            .iter()
            .any(|f| f.category == DesignAuditCategory::OffGridSpacing));
        assert!(findings
            .iter()
            .any(|f| f.category == DesignAuditCategory::MissingAccessibility));

        // Token definition files are exempt from raw hex warnings.
        let token_findings =
            audit_source_design_tokens("src/styles/tokens.css", ":root { --brand: #2563eb; }");
        assert!(token_findings.is_empty());
    }
}
