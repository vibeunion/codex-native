//! Pure-GPUI Vector Brand Logos, Language-Colored File Type Icons, Vector Capability Badges,
//! Dynamic SVG Circular Context Rings, 9-Color Geometric Agent Tile Avatars, and Slot-Flip
//! Metric Motion (ZCode `ProviderLogo.tsx`, `fileDisplay.tsx`, `WorkflowAgentFace.tsx`,
//! and `flip-metric-value.tsx` parity).
//!
//! Renders 100% native vector SVGs (`gpui::ImageFormat::Svg`) cached in process memory with
//! zero WebView dependencies and zero cartoon OS emoji drift across macOS, Windows, and Linux.

use crate::theme::ThemeColors;
use cnx_runtime::auth::AuthProvider;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::{h_flex, Icon, StyledExt};
use gpui_kit::gpui::{self, AnimationExt as _, AnyElement};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    div, px, rgb, rgba, Div, Image, ImageFormat, IntoElement, ParentElement, Pixels, SharedString,
    Styled,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

const SVG_NS: &str = concat!("http://", "www.w3.org/2000/svg");

fn cached_svg_image(key: &str, build_svg: impl FnOnce() -> String) -> Arc<Image> {
    static SVG_CACHE: OnceLock<Mutex<HashMap<String, Arc<Image>>>> = OnceLock::new();
    let cache = SVG_CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(128)));
    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(key) {
            return Arc::clone(hit);
        }
    }
    let svg_bytes = build_svg().into_bytes();
    let img = Arc::new(Image::from_bytes(ImageFormat::Svg, svg_bytes));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() < 512 {
            guard.insert(key.to_string(), Arc::clone(&img));
        }
    }
    img
}

fn hex6(color: u32) -> String {
    let rgb24 = if color > 0x00ff_ffff {
        (color >> 8) & 0x00ff_ffff
    } else {
        color & 0x00ff_ffff
    };
    format!("#{:06x}", rgb24)
}

// ============================================================================
// 1. Vector Provider Brand Logos (ZCode `ProviderLogo.tsx` Parity)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProviderBrand {
    OpenAi,
    Anthropic,
    Gemini,
    DeepSeek,
    Zai,
    Kimi,
    Qwen,
    MiniMax,
    XAi,
    OpenRouter,
    Volcengine,
    SiliconFlow,
    Ollama,
    Azure,
    Bedrock,
    Codex,
    Generic,
}

pub fn infer_provider_brand(name: &str, endpoint_hint: &str) -> ProviderBrand {
    let hay = format!(
        "{} {}",
        name.to_ascii_lowercase(),
        endpoint_hint.to_ascii_lowercase()
    );
    if hay.contains("anthropic") || hay.contains("claude") {
        ProviderBrand::Anthropic
    } else if hay.contains("gemini")
        || hay.contains("generativelanguage.googleapis")
        || hay.contains("google")
        || hay.contains("vertex")
    {
        ProviderBrand::Gemini
    } else if hay.contains("deepseek") {
        ProviderBrand::DeepSeek
    } else if hay.contains("bigmodel")
        || hay.contains("zhipu")
        || hay.contains("z.ai")
        || hay.contains("zcode")
        || hay.contains("glm")
    {
        ProviderBrand::Zai
    } else if hay.contains("moonshot") || hay.contains("kimi") {
        ProviderBrand::Kimi
    } else if hay.contains("dashscope")
        || hay.contains("aliyun")
        || hay.contains("alibaba")
        || hay.contains("qwen")
        || hay.contains("bailian")
        || name.contains("百炼")
        || name.contains("通义")
    {
        ProviderBrand::Qwen
    } else if hay.contains("minimax") {
        ProviderBrand::MiniMax
    } else if hay.contains("x.ai") || hay.contains("xai") || hay.contains("grok") {
        ProviderBrand::XAi
    } else if hay.contains("openrouter") {
        ProviderBrand::OpenRouter
    } else if hay.contains("volces")
        || hay.contains("volcengine")
        || hay.contains("ark.")
        || hay.contains("doubao")
        || name.contains("火山")
    {
        ProviderBrand::Volcengine
    } else if hay.contains("siliconflow") || name.contains("硅基") {
        ProviderBrand::SiliconFlow
    } else if hay.contains("ollama")
        || hay.contains("11434")
        || hay.contains("1234")
        || hay.contains("lmstudio")
        || hay.contains("vllm")
        || hay.contains("localhost")
        || hay.contains("127.0.0.1")
    {
        ProviderBrand::Ollama
    } else if hay.contains("azure") {
        ProviderBrand::Azure
    } else if hay.contains("bedrock") || hay.contains("amazonaws") {
        ProviderBrand::Bedrock
    } else if hay.contains("codex") {
        ProviderBrand::Codex
    } else if hay.contains("openai") || hay.contains("chatgpt") {
        ProviderBrand::OpenAi
    } else {
        ProviderBrand::Generic
    }
}

pub fn infer_oauth_brand(provider: AuthProvider) -> ProviderBrand {
    match provider {
        AuthProvider::ChatGpt => ProviderBrand::OpenAi,
        AuthProvider::DeepSeek => ProviderBrand::DeepSeek,
        AuthProvider::Anthropic => ProviderBrand::Anthropic,
        AuthProvider::Gemini => ProviderBrand::Gemini,
        AuthProvider::AzureOpenAi => ProviderBrand::Azure,
        AuthProvider::AwsBedrock => ProviderBrand::Bedrock,
        AuthProvider::Provider => ProviderBrand::Zai,
        AuthProvider::Pi => ProviderBrand::Codex,
        AuthProvider::Custom => ProviderBrand::Generic,
    }
}

impl ProviderBrand {
    pub fn display_group_label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Gemini => "Google Gemini",
            Self::DeepSeek => "DeepSeek",
            Self::Zai => "Z.ai / GLM",
            Self::Kimi => "Moonshot Kimi",
            Self::Qwen => "Qwen / Bailian",
            Self::MiniMax => "MiniMax",
            Self::XAi => "xAI",
            Self::OpenRouter => "OpenRouter",
            Self::Volcengine => "Volcengine Ark",
            Self::SiliconFlow => "SiliconFlow",
            Self::Ollama => "Local Runtime",
            Self::Azure => "Azure OpenAI",
            Self::Bedrock => "AWS Bedrock",
            Self::Codex => "Codex",
            Self::Generic => "Custom Gateway",
        }
    }

    /// Returns `(accent_rgb, surface_rgba, glyph_svg_body)` adapted to light/dark themes.
    fn visual_spec(self, is_dark: bool) -> (u32, u32, &'static str) {
        match self {
            Self::OpenAi => (
                if is_dark { 0x10b981 } else { 0x059669 },
                if is_dark { 0x10b98122 } else { 0x05966916 },
                r#"<circle cx="8" cy="8" r="4.6" stroke="FG" stroke-width="1.5" fill="none"/><path d="M8 2.2v3.1M8 10.7v3.1M2.9 5.1l2.7 1.5M10.4 9.4l2.7 1.5M13.1 5.1l-2.7 1.5M5.6 9.4l-2.7 1.5" stroke="FG" stroke-width="1.35" stroke-linecap="round"/>"#,
            ),
            Self::Anthropic => (
                if is_dark { 0xe59a6d } else { 0xc96442 },
                if is_dark { 0xe59a6d24 } else { 0xc9644218 },
                r#"<path d="M5.6 12.6L8 3.6l2.4 9M6.3 9.8h3.4M11.1 3.8l2.2 8.8" stroke="FG" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
            ),
            Self::Gemini => (
                if is_dark { 0x60a5fa } else { 0x2563eb },
                if is_dark { 0x60a5fa24 } else { 0x2563eb16 },
                r#"<path d="M8 2.2C8.5 5.6 10.4 7.5 13.8 8C10.4 8.5 8.5 10.4 8 13.8C7.5 10.4 5.6 8.5 2.2 8C5.6 7.5 7.5 5.6 8 2.2Z" fill="FG"/>"#,
            ),
            Self::DeepSeek => (
                if is_dark { 0x4f8cff } else { 0x1d4ed8 },
                if is_dark { 0x4f8cff24 } else { 0x1d4ed816 },
                r#"<path d="M3 8.8c0-3 2.4-5.2 5.5-5.2 2.4 0 4.3 1.4 4.8 3.6-1.1-.4-2.2-.2-3 .5-.8.8-1.1 2-.5 3.1-1.2.9-2.8 1.2-4.4.8L3.4 13l.5-2.1C3.3 10.3 3 9.6 3 8.8Z" stroke="FG" stroke-width="1.45" stroke-linejoin="round" fill="none"/><circle cx="9.6" cy="6.6" r="0.85" fill="FG"/>"#,
            ),
            Self::Zai => (
                if is_dark { 0xf4f4f6 } else { 0x18181b },
                if is_dark { 0xffffff1c } else { 0x0d0d0d12 },
                r#"<path d="M4.2 4.3h7.6L4.2 11.7h7.6" stroke="FG" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
            ),
            Self::Kimi => (
                if is_dark { 0x38bdf8 } else { 0x0284c7 },
                if is_dark { 0x38bdf824 } else { 0x0284c716 },
                r#"<path d="M4.6 3.5v9M4.6 8.2l5.6-4.7M6.8 6.6l4.2 5.9" stroke="FG" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/><circle cx="11.8" cy="4.2" r="1.1" fill="FG"/>"#,
            ),
            Self::Qwen => (
                if is_dark { 0x818cf8 } else { 0x4f46e5 },
                if is_dark { 0x818cf824 } else { 0x4f46e516 },
                r#"<polygon points="8,2.5 12.8,5.3 12.8,10.7 8,13.5 3.2,10.7 3.2,5.3" stroke="FG" stroke-width="1.45" fill="none"/><path d="M9.4 9.5l2.2 2.2" stroke="FG" stroke-width="1.5" stroke-linecap="round"/>"#,
            ),
            Self::MiniMax => (
                if is_dark { 0xfb7185 } else { 0xe11d48 },
                if is_dark { 0xfb718524 } else { 0xe11d4816 },
                r#"<path d="M2.8 11.8V4.6l2.6 4.2 2.6-4.2 2.6 4.2 2.6-4.2v7.2" stroke="FG" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
            ),
            Self::XAi => (
                if is_dark { 0xe4e4e7 } else { 0x27272a },
                if is_dark { 0xffffff1a } else { 0x0d0d0d10 },
                r#"<path d="M3.8 3.8l8.4 8.4M12.2 3.8l-8.4 8.4" stroke="FG" stroke-width="1.7" stroke-linecap="round"/>"#,
            ),
            Self::OpenRouter => (
                if is_dark { 0xa78bfa } else { 0x7c3aed },
                if is_dark { 0xa78bfa24 } else { 0x7c3aed16 },
                r#"<path d="M3 8h3.5l2.2-3.2h4.3M6.5 8l2.2 3.2h4.3" stroke="FG" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/><circle cx="12.5" cy="4.8" r="1.1" fill="FG"/><circle cx="12.5" cy="11.2" r="1.1" fill="FG"/>"#,
            ),
            Self::Volcengine => (
                if is_dark { 0xf97316 } else { 0xea580c },
                if is_dark { 0xf9731624 } else { 0xea580c16 },
                r#"<path d="M3.2 12.4L6.8 4l2.1 4.6L10.8 6l2.2 6.4H3.2Z" stroke="FG" stroke-width="1.45" stroke-linejoin="round" fill="none"/>"#,
            ),
            Self::SiliconFlow => (
                if is_dark { 0x2dd4bf } else { 0x0d9488 },
                if is_dark { 0x2dd4bf24 } else { 0x0d948816 },
                r#"<path d="M3.5 6c1.5-1.8 3.5-1.8 4.8 0s3.3 1.8 4.2 0M3.5 10c1.5-1.8 3.5-1.8 4.8 0s3.3 1.8 4.2 0" stroke="FG" stroke-width="1.55" stroke-linecap="round" fill="none"/>"#,
            ),
            Self::Ollama => (
                if is_dark { 0x34d399 } else { 0x059669 },
                if is_dark { 0x34d39922 } else { 0x05966916 },
                r#"<rect x="3.4" y="5.2" width="9.2" height="7.4" rx="2.6" stroke="FG" stroke-width="1.45" fill="none"/><path d="M5.4 5.2V3.3M10.6 5.2V3.3" stroke="FG" stroke-width="1.45" stroke-linecap="round"/><circle cx="6.4" cy="8.6" r="0.85" fill="FG"/><circle cx="9.6" cy="8.6" r="0.85" fill="FG"/>"#,
            ),
            Self::Azure => (
                if is_dark { 0x38bdf8 } else { 0x0284c7 },
                if is_dark { 0x38bdf824 } else { 0x0284c716 },
                r#"<path d="M7.2 3.2L3.2 12h3.2l2.4-5.4 1.9 3.6H7.9l-.8 1.8h5.7L8.8 3.2H7.2Z" fill="FG"/>"#,
            ),
            Self::Bedrock => (
                if is_dark { 0xfbbf24 } else { 0xd97706 },
                if is_dark { 0xfbbf2424 } else { 0xd9770616 },
                r#"<polygon points="8,2.6 13,5.5 13,10.5 8,13.4 3,10.5 3,5.5" stroke="FG" stroke-width="1.45" fill="none"/><path d="M3 5.5L8 8.3l5-2.8M8 8.3v5.1" stroke="FG" stroke-width="1.3" fill="none"/>"#,
            ),
            Self::Codex => (
                if is_dark { 0x60a5fa } else { 0x0066dd },
                if is_dark { 0x60a5fa24 } else { 0x0066dd16 },
                r#"<path d="M5.8 5.2L3 8l2.8 2.8M10.2 5.2L13 8l-2.8 2.8M8.8 4.2l-1.6 7.6" stroke="FG" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
            ),
            Self::Generic => (
                if is_dark { 0xa1a1aa } else { 0x52525b },
                if is_dark { 0xffffff14 } else { 0x0d0d0d0f },
                r#"<rect x="3.2" y="3.2" width="9.6" height="9.6" rx="2.4" stroke="FG" stroke-width="1.4" fill="none"/><circle cx="8" cy="8" r="1.8" fill="FG"/>"#,
            ),
        }
    }
}

/// Renders a crisp rounded brand badge (`box_px × box_px`) with an embedded vector SVG mark.
pub fn provider_brand_badge(brand: ProviderBrand, box_px: f32, is_dark: bool) -> Div {
    let (fg_rgb, bg_rgba, body) = brand.visual_spec(is_dark);
    let cache_key = format!("brand:{:?}:{}", brand, u8::from(is_dark));
    let img = cached_svg_image(&cache_key, || {
        let fg = hex6(fg_rgb);
        let replaced = body.replace("FG", &fg);
        format!(r#"<svg xmlns="{SVG_NS}" viewBox="0 0 16 16" fill="none">{replaced}</svg>"#)
    });
    let glyph_px = (box_px * 0.72).round().max(11.0);
    let radius = (box_px * 0.28).round().clamp(4.0, 7.0);
    div()
        .w(px(box_px))
        .h(px(box_px))
        .rounded(px(radius))
        .bg(rgba(bg_rgba))
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .justify_center()
        .child(gpui_kit::img(img).w(px(glyph_px)).h(px(glyph_px)))
}

// ============================================================================
// 2. Language-Colored File Type Icons & `FileDisplayInline` (`ZCode fileDisplay.tsx` Parity)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileIconKind {
    Rust,
    TypeScript,
    JavaScript,
    Python,
    Go,
    Json,
    Config,
    Markdown,
    Web,
    Shell,
    Sql,
    Document,
    Image,
    Generic,
}

pub fn classify_file_icon(path: &str) -> FileIconKind {
    let leaf = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .trim()
        .to_ascii_lowercase();
    if leaf == "cargo.toml" || leaf == "cargo.lock" || leaf.ends_with(".rs") {
        return FileIconKind::Rust;
    }
    if leaf == "dockerfile"
        || leaf.ends_with(".sh")
        || leaf.ends_with(".bash")
        || leaf.ends_with(".zsh")
        || leaf.ends_with(".ps1")
        || leaf.ends_with(".iss")
    {
        return FileIconKind::Shell;
    }
    let ext = leaf.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "ts" | "tsx" | "mts" | "cts" => FileIconKind::TypeScript,
        "js" | "jsx" | "mjs" | "cjs" => FileIconKind::JavaScript,
        "py" | "pyi" => FileIconKind::Python,
        "go" => FileIconKind::Go,
        "json" | "jsonl" => FileIconKind::Json,
        "toml" | "yaml" | "yml" | "ini" | "isl" | "env" | "lock" => FileIconKind::Config,
        "md" | "mdx" | "txt" | "rst" => FileIconKind::Markdown,
        "html" | "htm" | "css" | "scss" | "vue" | "svelte" => FileIconKind::Web,
        "sql" | "sqlite" | "db" => FileIconKind::Sql,
        "pdf" | "docx" | "doc" | "xlsx" | "xls" | "pptx" | "ppt" | "csv" => FileIconKind::Document,
        "png" | "jpg" | "jpeg" | "webp" | "svg" | "gif" | "ico" => FileIconKind::Image,
        _ => FileIconKind::Generic,
    }
}

impl FileIconKind {
    pub fn palette_and_tag(self, is_dark: bool) -> (u32, &'static str) {
        match self {
            Self::Rust => (if is_dark { 0xffb088 } else { 0xc25927 }, "RS"),
            Self::TypeScript => (if is_dark { 0x60a5fa } else { 0x2563eb }, "TS"),
            Self::JavaScript => (if is_dark { 0xfacc15 } else { 0xca8a04 }, "JS"),
            Self::Python => (if is_dark { 0x38bdf8 } else { 0x0284c7 }, "PY"),
            Self::Go => (if is_dark { 0x22d3ee } else { 0x0891b2 }, "GO"),
            Self::Json => (if is_dark { 0xfbbf24 } else { 0xd97706 }, "{}"),
            Self::Config => (if is_dark { 0xc084fc } else { 0x7c3aed }, "CF"),
            Self::Markdown => (if is_dark { 0x818cf8 } else { 0x4f46e5 }, "MD"),
            Self::Web => (if is_dark { 0xf472b6 } else { 0xdb2777 }, "<>"),
            Self::Shell => (if is_dark { 0x34d399 } else { 0x059669 }, "$_"),
            Self::Sql => (if is_dark { 0x2dd4bf } else { 0x0d9488 }, "DB"),
            Self::Document => (if is_dark { 0xf87171 } else { 0xdc2626 }, "DC"),
            Self::Image => (if is_dark { 0x2dd4bf } else { 0x0f766e }, "IM"),
            Self::Generic => (if is_dark { 0x94a3b8 } else { 0x64748b }, ""),
        }
    }

    pub fn human_kind_label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Markdown, true) => "Markdown 文档",
            (Self::Markdown, false) => "Markdown",
            (Self::Web, true) => "网页视图",
            (Self::Web, false) => "Web Page",
            (Self::Document, true) => "办公交付物",
            (Self::Document, false) => "Document",
            (Self::Json, true) => "JSON 数据",
            (Self::Json, false) => "JSON Data",
            (Self::Config, true) => "配置文件",
            (Self::Config, false) => "Config",
            (Self::Image, true) => "图像资源",
            (Self::Image, false) => "Image",
            (_, true) => "代码文件",
            (_, false) => "Source File",
        }
    }
}

/// Splits a workspace path into `(filename_leaf, optional_parent_directory)` without allocation.
pub fn split_display_path(path: &str) -> (&str, Option<&str>) {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    if let Some(idx) = trimmed.rfind(['/', '\\']) {
        let parent = &trimmed[..idx];
        let leaf = &trimmed[idx + 1..];
        if !leaf.is_empty() {
            return (leaf, (!parent.is_empty()).then_some(parent));
        }
    }
    (trimmed, None)
}

/// Renders a crisp language-colored vector file icon (`size_px × size_px`) via cached SVG.
pub fn file_type_icon(path: &str, size_px: f32, is_dark: bool) -> Div {
    let kind = classify_file_icon(path);
    let (stroke_rgb, _) = kind.palette_and_tag(is_dark);
    let cache_key = format!("fileicon:{:?}:{}", kind, u8::from(is_dark));
    let img = cached_svg_image(&cache_key, || {
        let col = hex6(stroke_rgb);
        let inner = match kind {
            FileIconKind::Json => format!(
                r#"<path d="M6.3 6.6c-.7 0-.9.4-.9 1v.5c0 .5-.3.8-.8.8.5 0 .8.3.8.8v.5c0 .6.2 1 .9 1M9.7 6.6c.7 0 .9.4.9 1v.5c0 .5.3.8.8.8-.5 0-.8.3-.8.8v.5c0 .6-.2 1-.9 1" stroke="{col}" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#
            ),
            FileIconKind::Markdown => format!(
                r#"<path d="M5.2 11V7.3l1.6 2 1.6-2V11M10.8 7.3v3.5m-1.1-1.1l1.1 1.2 1.1-1.2" stroke="{col}" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            FileIconKind::Web | FileIconKind::TypeScript | FileIconKind::JavaScript => format!(
                r#"<path d="M6.8 7.4L5 9.1l1.8 1.7M9.2 7.4L11 9.1l-1.8 1.7" stroke="{col}" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            FileIconKind::Shell => format!(
                r#"<path d="M5.4 7.6L7.3 9.2 5.4 10.8M8.3 10.8h2.5" stroke="{col}" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
            ),
            FileIconKind::Config => format!(
                r#"<circle cx="8" cy="9.2" r="1.8" stroke="{col}" stroke-width="1.25" fill="none"/><path d="M8 6.4v.9M8 11.1v.9M5.2 9.2h.9M9.9 9.2h.9" stroke="{col}" stroke-width="1.2" stroke-linecap="round"/>"#
            ),
            FileIconKind::Rust | FileIconKind::Python | FileIconKind::Go => format!(
                r#"<circle cx="8" cy="9.2" r="2.0" fill="{col}" fill-opacity="0.28" stroke="{col}" stroke-width="1.25"/>"#
            ),
            _ => format!(
                r#"<path d="M5.6 8h4.8M5.6 10.2h3.4" stroke="{col}" stroke-width="1.2" stroke-linecap="round"/>"#
            ),
        };
        format!(
            r#"<svg xmlns="{SVG_NS}" viewBox="0 0 16 16" fill="none"><path d="M4.2 1.8h4.8L12.4 5.2V13a1.4 1.4 0 0 1-1.4 1.4H5.6A1.4 1.4 0 0 1 4.2 13V3.2a1.4 1.4 0 0 1 1.4-1.4Z" stroke="{col}" stroke-width="1.25" stroke-linejoin="round" fill="{col}" fill-opacity="0.09"/><path d="M8.8 1.9V5.3h3.4" stroke="{col}" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/>{inner}</svg>"#
        )
    });
    div()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .justify_center()
        .child(gpui_kit::img(img).w(px(size_px)).h(px(size_px)))
}

/// Renders `[Colored Vector File Icon] + [Medium Filename Leaf] + [Muted Parent Dir]`,
/// matching ZCode's `FileDisplayInline`.
pub fn file_display_inline(
    path: &str,
    font_size: Pixels,
    show_parent: bool,
    is_dark: bool,
    c: &ThemeColors,
) -> Div {
    let (leaf, parent) = split_display_path(path);
    let icon_px = (f32::from(font_size) + 1.0).clamp(13.0, 16.0);
    let dir_size = px((f32::from(font_size) - 1.5).max(11.0));
    h_flex()
        .min_w_0()
        .items_center()
        .gap(px(6.))
        .child(file_type_icon(path, icon_px, is_dark))
        .child(
            div()
                .font_medium()
                .text_size(font_size)
                .text_color(rgb(c.text_primary))
                .flex_shrink_0()
                .child(leaf.to_string()),
        )
        .when_some(parent.filter(|_| show_parent), |row, dir| {
            row.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(dir_size)
                    .text_color(rgba(c.foreground_subtlest))
                    .child(dir.to_string()),
            )
        })
}

// ============================================================================
// 3. Vector Capability & Status Capsule Badges + SVG Circular Context Ring
// ============================================================================

/// Monochrome vector capability/status capsule matching ZCode's `ModelInputCapabilityBadge`
/// (`rounded-full border border-border bg-surface px-1.5 py-0.5`), replacing raw OS emojis.
pub fn vector_capability_pill(
    icon: Glyph,
    label: impl Into<SharedString>,
    accent_rgb: Option<u32>,
    c: &ThemeColors,
) -> Div {
    let fg = accent_rgb
        .map(rgb)
        .unwrap_or_else(|| rgba(c.foreground_subtle));
    let bg = if accent_rgb.is_some() {
        rgba(c.selected)
    } else {
        rgba(c.card_user_bg)
    };
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(3.5))
        .px(px(6.5))
        .py(px(1.5))
        .rounded_full()
        .border_1()
        .border_color(rgba(c.card_border))
        .bg(bg)
        .text_size(px(10.5))
        .font_medium()
        .text_color(fg)
        .whitespace_nowrap()
        .child(
            Icon::new(icon)
                .size(px(10.5))
                .flex_shrink_0()
                .text_color(fg),
        )
        .child(label.into())
}

/// Custom vector SVG glyph (`12×12`) for lightning/target/shield/bookmark badges without OS emojis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VectorMicroGlyph {
    Bolt,
    Target,
    Shield,
    Bookmark,
    Clock,
}

pub fn vector_micro_icon(kind: VectorMicroGlyph, size_px: f32, color_rgb: u32) -> Div {
    let key = format!("micro:{:?}:{color_rgb:06x}", kind);
    let img = cached_svg_image(&key, || {
        let col = hex6(color_rgb);
        let path = match kind {
            VectorMicroGlyph::Bolt => {
                format!(
                    r#"<path d="M9.2 1.8L3.6 8.8h3.8l-.6 5.4 5.6-7H8.6l.6-5.4Z" stroke="{col}" stroke-width="1.35" stroke-linejoin="round" fill="{col}" fill-opacity="0.2"/>"#
                )
            }
            VectorMicroGlyph::Target => {
                format!(
                    r#"<circle cx="8" cy="8" r="5.5" stroke="{col}" stroke-width="1.35" fill="none"/><circle cx="8" cy="8" r="2.2" fill="{col}"/>"#
                )
            }
            VectorMicroGlyph::Shield => {
                format!(
                    r#"<path d="M8 2.1l5 2v3.7c0 3.2-2.1 5.3-5 6.3-2.9-1-5-3.1-5-6.3V4.1l5-2Z" stroke="{col}" stroke-width="1.35" stroke-linejoin="round" fill="{col}" fill-opacity="0.16"/>"#
                )
            }
            VectorMicroGlyph::Bookmark => {
                format!(
                    r#"<path d="M4.2 2.5h7.6v11L8 10.7l-3.8 2.8v-11Z" stroke="{col}" stroke-width="1.35" stroke-linejoin="round" fill="{col}" fill-opacity="0.16"/>"#
                )
            }
            VectorMicroGlyph::Clock => {
                format!(
                    r#"<circle cx="8" cy="8" r="5.5" stroke="{col}" stroke-width="1.35" fill="none"/><path d="M8 4.8V8l2.2 1.4" stroke="{col}" stroke-width="1.35" stroke-linecap="round"/>"#
                )
            }
        };
        format!(r#"<svg xmlns="{SVG_NS}" viewBox="0 0 16 16" fill="none">{path}</svg>"#)
    });
    div()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .justify_center()
        .child(gpui_kit::img(img).w(px(size_px)).h(px(size_px)))
}

/// Generates a cached `16×16` circular progress ring SVG for the Composer context meter.
pub fn context_ring_svg_image(pct: u8, stroke_rgb: u32, is_dark: bool) -> Arc<Image> {
    let clamped = pct.min(100);
    let key = format!("ctxring:{clamped}:{stroke_rgb:06x}:{}", u8::from(is_dark));
    cached_svg_image(&key, || {
        // Radius = 5.6 => circumference = 2 * pi * 5.6 ~= 35.186
        let circ = 35.186_f32;
        let dash = (f32::from(clamped).max(4.0) / 100.0) * circ;
        let gap = (circ - dash).max(0.0);
        let stroke = hex6(stroke_rgb);
        let track = if is_dark {
            "rgba(255,255,255,0.16)"
        } else {
            "rgba(13,13,13,0.14)"
        };
        format!(
            r#"<svg xmlns="{SVG_NS}" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="5.6" stroke="{track}" stroke-width="2.1"/><circle cx="8" cy="8" r="5.6" stroke="{stroke}" stroke-width="2.1" stroke-linecap="round" stroke-dasharray="{dash:.2} {gap:.2}" transform="rotate(-90 8 8)"/></svg>"#
        )
    })
}

// ============================================================================
// 4. 9-Color Geometric Agent Tile Avatar (`ZCode WorkflowAgentFace.tsx` Parity)
// ============================================================================

/// ZCode's exact 9-color geometric agent avatar palette (`WorkflowAgentFace.tsx` `FACE_COLORS`).
pub const WORKFLOW_FACE_COLORS: [u32; 9] = [
    0x54b9a6, // Teal
    0xf19d38, // Amber
    0x6464ef, // Indigo
    0x885cf5, // Violet
    0x3c82f6, // Blue
    0xed712e, // Orange
    0xeb4699, // Pink
    0x5bc67a, // Emerald
    0xea4045, // Coral Red
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentFaceExpression {
    Focused,
    Happy,
    Sleepy,
    Sad,
    Confused,
}

/// Deterministic slot index (`0..9`) matching ZCode's `resolveAgentAvatarSlot`.
pub fn resolve_agent_face_slot(avatar_index: Option<i32>, name: &str) -> usize {
    match avatar_index {
        Some(idx) => idx.rem_euclid(9) as usize,
        None => {
            let hash = name
                .chars()
                .fold(0u32, |acc, ch| (acc.wrapping_mul(31) + ch as u32) % 360);
            (hash as usize) % 9
        }
    }
}

/// Renders a crisp `size_px × size_px` rounded-square geometric agent avatar tile with
/// expressive eyes (`Focused`, `Happy`, `Sleepy`, `Sad`, `Confused`) via cached SVG.
pub fn workflow_agent_face(
    avatar_index: Option<i32>,
    name: &str,
    expr: AgentFaceExpression,
    size_px: f32,
) -> Div {
    let slot = resolve_agent_face_slot(avatar_index, name);
    let tile_rgb = WORKFLOW_FACE_COLORS[slot];
    let key = format!("agentface:{slot}:{expr:?}");
    let img = cached_svg_image(&key, || {
        let bg = hex6(tile_rgb);
        let eyes = match expr {
            AgentFaceExpression::Focused => {
                r##"<rect x="5.6" y="6.4" width="3.2" height="5.6" rx="1.6" fill="#ffffff"/><rect x="11.2" y="6.4" width="3.2" height="5.6" rx="1.6" fill="#ffffff"/>"##
            }
            AgentFaceExpression::Happy => {
                r##"<path d="M5.4 10.6C5.6 8.3 8.4 8.3 8.6 10.6" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round" fill="none"/><path d="M11.4 10.6C11.6 8.3 14.4 8.3 14.6 10.6" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round" fill="none"/>"##
            }
            AgentFaceExpression::Sleepy => {
                r##"<circle cx="5.2" cy="10.2" r="1.35" fill="#ffffff"/><circle cx="10.0" cy="10.2" r="1.35" fill="#ffffff"/><circle cx="14.8" cy="10.2" r="1.35" fill="#ffffff"/>"##
            }
            AgentFaceExpression::Sad => {
                r##"<path d="M8.6 7.8L5.4 9.5V11.2C5.4 12.0 6.1 12.6 7.0 12.6C7.9 12.6 8.6 12.0 8.6 11.2V7.8Z" fill="#ffffff"/><path d="M11.4 7.8L14.6 9.5V11.2C14.6 12.0 13.9 12.6 13.0 12.6C12.1 12.6 11.4 12.0 11.4 11.2V7.8Z" fill="#ffffff"/>"##
            }
            AgentFaceExpression::Confused => {
                r##"<rect x="5.4" y="6.8" width="3.2" height="5.2" rx="1.6" fill="#ffffff"/><circle cx="13.0" cy="9.8" r="1.8" fill="#ffffff"/>"##
            }
        };
        format!(
            r#"<svg xmlns="{SVG_NS}" viewBox="0 0 20 20" fill="none"><rect x="0.5" y="0.5" width="19" height="19" rx="6.2" fill="{bg}"/>{eyes}</svg>"#
        )
    });
    div()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .justify_center()
        .child(gpui_kit::img(img).w(px(size_px)).h(px(size_px)))
}

// ============================================================================
// 5. Slot-Flip Metric Counter (`ZCode flip-metric-value.tsx` Parity)
// ============================================================================

/// Renders a signed numeric metric (`+add` / `-del` / count) with a `160ms` `cubic-bezier(0.4, 0, 0.2, 1)`
/// vertical slot-roll entrance when the number changes, stabilized by OpenType `tabular_nums()`.
pub fn flip_metric_delta(
    id_prefix: &str,
    prefix: &'static str,
    value: usize,
    color_rgb: u32,
    font_size: Pixels,
    reduced_motion: bool,
) -> AnyElement {
    let text = format!("{prefix}{value}");
    let slot_height = px((f32::from(font_size) * 1.28).round().max(13.0));
    let label = div()
        .text_size(font_size)
        .line_height(slot_height)
        .font_medium()
        .font_features(crate::theme::tabular_nums())
        .text_color(rgb(color_rgb))
        .whitespace_nowrap()
        .child(text);
    if reduced_motion {
        return div()
            .h(slot_height)
            .flex_shrink_0()
            .h_flex()
            .items_center()
            .child(label)
            .into_any_element();
    }
    let anim_id = SharedString::from(format!("flip-metric:{id_prefix}:{prefix}{value}"));
    div()
        .h(slot_height)
        .flex_shrink_0()
        .overflow_hidden()
        .h_flex()
        .items_center()
        .child(
            label.with_animation(
                anim_id,
                gpui::Animation::new(std::time::Duration::from_millis(160))
                    .with_easing(gpui_kit::base::animation::cubic_bezier(0.4, 0.0, 0.2, 1.0)),
                |el, delta| el.opacity(0.32 + 0.68 * delta).mt(px((1.0 - delta) * 4.5)),
            ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_provider_brands_from_names_and_endpoint_hints() {
        assert_eq!(
            infer_provider_brand("OpenAI", "openai/v1"),
            ProviderBrand::OpenAi
        );
        assert_eq!(
            infer_provider_brand("Anthropic Claude", "anthropic"),
            ProviderBrand::Anthropic
        );
        assert_eq!(
            infer_provider_brand("DeepSeek", "deepseek"),
            ProviderBrand::DeepSeek
        );
        assert_eq!(
            infer_provider_brand("智谱 BigModel", "bigmodel/paas/v4"),
            ProviderBrand::Zai
        );
        assert_eq!(
            infer_provider_brand("Local Server", "127.0.0.1:11434"),
            ProviderBrand::Ollama
        );
        assert_eq!(
            infer_provider_brand("OpenRouter", "openrouter"),
            ProviderBrand::OpenRouter
        );
    }

    #[test]
    fn classifies_file_icons_and_splits_leaf_from_parent() {
        assert_eq!(
            classify_file_icon("crates/cnx-desktop/src/theme.rs"),
            FileIconKind::Rust
        );
        assert_eq!(classify_file_icon("Cargo.toml"), FileIconKind::Rust);
        assert_eq!(
            classify_file_icon("packages/ui/src/App.tsx"),
            FileIconKind::TypeScript
        );
        assert_eq!(
            classify_file_icon("docs/ui/zai-themes.md"),
            FileIconKind::Markdown
        );
        assert_eq!(
            classify_file_icon("scripts/installer.iss"),
            FileIconKind::Shell
        );
        assert_eq!(
            split_display_path("crates/cnx-desktop/src/theme.rs"),
            ("theme.rs", Some("crates/cnx-desktop/src"))
        );
        assert_eq!(split_display_path("Cargo.toml"), ("Cargo.toml", None));
    }

    #[test]
    fn resolves_deterministic_9_color_agent_face_slots() {
        assert_eq!(resolve_agent_face_slot(Some(0), "any"), 0);
        assert_eq!(resolve_agent_face_slot(Some(10), "any"), 1);
        assert_eq!(resolve_agent_face_slot(Some(-1), "any"), 8);
        let s1 = resolve_agent_face_slot(None, "Security Auditor");
        let s2 = resolve_agent_face_slot(None, "Security Auditor");
        assert_eq!(s1, s2);
        assert!(s1 < WORKFLOW_FACE_COLORS.len());
    }
}
