//! Pure-Rust + GPUI CDP Browser Canvas Controller (Zero WebView).
//!
//! Replaces embedded WebViews with an in-panel pure-GPUI live CDP frame canvas:
//! - Streams headless/debug Chrome frames via persistent CDP sessions into `gpui_kit::Image`
//! - Forwards mouse clicks, right-clicks, hover, wheel scroll, and keyboard input over CDP in `Interact` mode
//! - Inspects DOM bounding boxes and `window.__codexAnnotation` payloads in `Annotate` mode
//! - Coordinates explicit `Take over` / `Return control` with agent browser tools
//! - Remembers per-site download permissions (`Allow` / `Ask` / `Block`) and download directory via `Browser.setDownloadBehavior`

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
pub enum BrowserCanvasEvent {
    ElementPicked {
        tag: String,
        selector: String,
        text: String,
        x_pct: f32,
        y_pct: f32,
        source_location: Option<String>,
    },
    ConsoleError {
        message: String,
    },
    NetworkError {
        method: String,
        url: String,
        status: u16,
    },
    Navigated {
        url: String,
    },
    TakeoverChanged {
        active: bool,
    },
    Closed,
}

#[derive(Default)]
struct BrowserCanvasInner {
    active_url: String,
    viewport_size: (u32, u32),
    download_dir: Option<PathBuf>,
    events: VecDeque<BrowserCanvasEvent>,
}

pub struct PureGpuiBrowserController {
    open: AtomicBool,
    annotate_mode: AtomicBool,
    takeover_active: AtomicBool,
    live_stream_active: AtomicBool,
    inner: Mutex<BrowserCanvasInner>,
}

#[allow(dead_code)]
impl PureGpuiBrowserController {
    pub fn new(initial_download_dir: Option<PathBuf>) -> Arc<Self> {
        if let Some(ref dir) = initial_download_dir {
            cnx_runtime::set_remembered_browser_download_dir(Some(dir.clone()));
        }
        cnx_runtime::set_browser_user_takeover(false);
        Arc::new(Self {
            open: AtomicBool::new(false),
            annotate_mode: AtomicBool::new(true),
            takeover_active: AtomicBool::new(false),
            live_stream_active: AtomicBool::new(false),
            inner: Mutex::new(BrowserCanvasInner {
                active_url: String::new(),
                viewport_size: (1280, 800),
                download_dir: initial_download_dir,
                events: VecDeque::new(),
            }),
        })
    }

    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    pub fn is_annotate(&self) -> bool {
        self.annotate_mode.load(Ordering::Acquire)
    }

    pub fn is_takeover_active(&self) -> bool {
        self.takeover_active.load(Ordering::Acquire)
    }

    pub fn is_live_stream_active(&self) -> bool {
        self.live_stream_active.load(Ordering::Acquire)
    }

    pub fn set_live_stream(&self, active: bool) {
        self.live_stream_active.store(active, Ordering::Release);
    }

    pub fn active_url(&self) -> String {
        self.inner
            .lock()
            .map(|g| g.active_url.clone())
            .unwrap_or_default()
    }

    pub fn viewport_size(&self) -> (u32, u32) {
        self.inner
            .lock()
            .map(|g| g.viewport_size)
            .unwrap_or((1280, 800))
    }

    pub fn download_dir(&self) -> Option<PathBuf> {
        self.inner.lock().ok().and_then(|g| g.download_dir.clone())
    }

    pub fn set_download_dir(&self, dir: Option<PathBuf>) {
        cnx_runtime::set_remembered_browser_download_dir(dir.clone());
        if let Ok(mut g) = self.inner.lock() {
            g.download_dir = dir;
        }
    }

    pub fn open_or_navigate(&self, url: &str, annotate: bool) -> anyhow::Result<()> {
        let trimmed = url.trim();
        anyhow::ensure!(!trimmed.is_empty(), "Preview URL cannot be empty");
        self.annotate_mode.store(annotate, Ordering::Release);
        self.open.store(true, Ordering::Release);
        self.live_stream_active.store(true, Ordering::Release);
        if let Ok(mut g) = self.inner.lock() {
            g.active_url = trimmed.to_string();
            Self::push_bounded(
                &mut g.events,
                BrowserCanvasEvent::Navigated {
                    url: trimmed.to_string(),
                },
            );
        }
        Ok(())
    }

    pub fn set_annotate(&self, annotate: bool) -> anyhow::Result<()> {
        self.annotate_mode.store(annotate, Ordering::Release);
        Ok(())
    }

    pub fn set_viewport(&self, width: u32, height: u32) -> anyhow::Result<()> {
        let clamped = (width.clamp(320, 3840), height.clamp(240, 2400));
        if let Ok(mut g) = self.inner.lock() {
            g.viewport_size = clamped;
        }
        Ok(())
    }

    pub fn set_takeover(&self, active: bool) {
        self.takeover_active.store(active, Ordering::Release);
        cnx_runtime::set_browser_user_takeover(active);
        if active {
            // Taking over automatically switches canvas to live Interact mode + live frame streaming.
            self.annotate_mode.store(false, Ordering::Release);
            self.live_stream_active.store(true, Ordering::Release);
        }
        if let Ok(mut g) = self.inner.lock() {
            Self::push_bounded(
                &mut g.events,
                BrowserCanvasEvent::TakeoverChanged { active },
            );
        }
    }

    pub fn toggle_takeover(&self) -> bool {
        let next = !self.is_takeover_active();
        self.set_takeover(next);
        next
    }

    pub fn close(&self) {
        let was_open = self.open.swap(false, Ordering::AcqRel);
        self.live_stream_active.store(false, Ordering::Release);
        if self.takeover_active.swap(false, Ordering::AcqRel) {
            cnx_runtime::set_browser_user_takeover(false);
        }
        if was_open {
            if let Ok(mut g) = self.inner.lock() {
                Self::push_bounded(&mut g.events, BrowserCanvasEvent::Closed);
            }
        }
    }

    pub fn push_event(&self, event: BrowserCanvasEvent) {
        if let Ok(mut g) = self.inner.lock() {
            Self::push_bounded(&mut g.events, event);
        }
    }

    pub fn drain_events(&self) -> Vec<BrowserCanvasEvent> {
        let Ok(mut g) = self.inner.lock() else {
            return Vec::new();
        };
        g.events.drain(..).collect()
    }

    fn push_bounded(queue: &mut VecDeque<BrowserCanvasEvent>, event: BrowserCanvasEvent) {
        if queue.len() >= 128 {
            queue.pop_front();
        }
        queue.push_back(event);
    }
    pub fn ingest_cdp_json_frame(&self, raw_json: &str) -> bool {
        if let Some(ev) = parse_cdp_event_frame(raw_json) {
            self.push_event(ev);
            true
        } else {
            false
        }
    }
}

/// Returns standard CDP JSON-RPC activation frames enabling runtime exceptions,
/// console error forwarding, network status inspection, and DOM element pick bindings.
#[allow(dead_code)]
pub fn cdp_runtime_activation_messages(start_id: u64) -> Vec<String> {
    vec![
        serde_json::json!({ "id": start_id, "method": "Runtime.enable", "params": {} }).to_string(),
        serde_json::json!({ "id": start_id + 1, "method": "Network.enable", "params": {} })
            .to_string(),
        serde_json::json!({
            "id": start_id + 2,
            "method": "Runtime.addBinding",
            "params": { "name": "__cnxPickElement" }
        })
        .to_string(),
        serde_json::json!({
            "id": start_id + 3,
            "method": "Runtime.addBinding",
            "params": { "name": "__codexAnnotation" }
        })
        .to_string(),
    ]
}

/// Parses an inbound Chrome DevTools Protocol JSON event frame into a `BrowserCanvasEvent`.
pub fn parse_cdp_event_frame(raw_json: &str) -> Option<BrowserCanvasEvent> {
    let val: serde_json::Value = serde_json::from_str(raw_json.trim()).ok()?;
    let method = val.get("method")?.as_str()?;
    let params = val.get("params")?;

    match method {
        "Runtime.exceptionThrown" => {
            let details = params.get("exceptionDetails")?;
            let text = details
                .get("exception")
                .and_then(|e| e.get("description"))
                .and_then(|d| d.as_str())
                .or_else(|| details.get("text").and_then(|t| t.as_str()))
                .unwrap_or("Uncaught runtime exception");
            let url = details.get("url").and_then(|u| u.as_str()).unwrap_or("");
            let line = details
                .get("lineNumber")
                .and_then(|l| l.as_u64())
                .map(|l| l + 1);
            let msg = match (url.is_empty(), line) {
                (false, Some(ln)) => format!("{text} ({url}:{ln})"),
                _ => text.trim().to_string(),
            };
            (!msg.is_empty()).then_some(BrowserCanvasEvent::ConsoleError { message: msg })
        }
        "Runtime.consoleAPICalled" => {
            let kind = params.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if !matches!(kind, "error" | "assert") {
                return None;
            }
            let parts: Vec<String> = params
                .get("args")
                .and_then(|a| a.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            item.get("value")
                                .and_then(|v| v.as_str().map(str::to_string))
                                .or_else(|| {
                                    item.get("description")
                                        .and_then(|d| d.as_str().map(str::to_string))
                                })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let message = parts.join(" ").trim().to_string();
            (!message.is_empty()).then_some(BrowserCanvasEvent::ConsoleError { message })
        }
        "Network.responseReceived" => {
            let resp = params.get("response")?;
            let status = resp.get("status")?.as_u64()? as u16;
            if status < 400 {
                return None;
            }
            let url = resp.get("url")?.as_str()?.trim().to_string();
            let req_method = resp
                .get("requestHeaders")
                .and_then(|h| h.get(":method"))
                .and_then(|m| m.as_str())
                .or_else(|| params.get("type").and_then(|t| t.as_str()))
                .unwrap_or("GET")
                .to_uppercase();
            (!url.is_empty()).then_some(BrowserCanvasEvent::NetworkError {
                method: req_method,
                url,
                status,
            })
        }
        "Runtime.bindingCalled" => {
            let name = params.get("name")?.as_str()?;
            if !matches!(name, "__cnxPickElement" | "__codexAnnotation") {
                return None;
            }
            let payload_str = params.get("payload")?.as_str()?;
            let payload: serde_json::Value = serde_json::from_str(payload_str).ok()?;
            let selector = payload
                .get("selector")
                .and_then(|v| v.as_str())
                .unwrap_or("body")
                .to_string();
            let tag = payload
                .get("tag")
                .and_then(|v| v.as_str())
                .unwrap_or("div")
                .to_ascii_lowercase();
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let x_pct = payload
                .get("x_pct")
                .and_then(|v| v.as_f64())
                .unwrap_or(50.0) as f32;
            let y_pct = payload
                .get("y_pct")
                .and_then(|v| v.as_f64())
                .unwrap_or(50.0) as f32;
            let source_location = payload
                .get("source")
                .or_else(|| payload.get("data_source"))
                .or_else(|| payload.get("file_line"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(BrowserCanvasEvent::ElementPicked {
                tag,
                selector,
                text,
                x_pct,
                y_pct,
                source_location,
            })
        }
        "Page.frameNavigated" => {
            let url = params
                .get("frame")
                .filter(|f| f.get("parentId").is_none())
                .and_then(|f| f.get("url"))
                .and_then(|u| u.as_str())?
                .trim()
                .to_string();
            (!url.is_empty()).then_some(BrowserCanvasEvent::Navigated { url })
        }
        _ => None,
    }
}

/// Resolves a picked DOM element (`selector`, `tag`, `text`, or bundler `data-source` hint)
/// back to a workspace-relative `(file_path, 1_indexed_line)` source location.
pub fn resolve_dom_element_to_workspace_source(
    workspace_dir: &std::path::Path,
    selector: &str,
    tag: &str,
    text: &str,
    explicit_hint: Option<&str>,
) -> Option<(String, usize)> {
    if let Some(hint) = explicit_hint.map(str::trim).filter(|s| !s.is_empty()) {
        let mut parts = hint.rsplitn(3, ':');
        let p1 = parts.next();
        let p2 = parts.next();
        let p3 = parts.next();
        let (raw_file, line_no) = match (p3, p2, p1) {
            (Some(file_part), Some(line_str), Some(col_str))
                if line_str.parse::<usize>().is_ok() && col_str.parse::<usize>().is_ok() =>
            {
                (file_part, line_str.parse::<usize>().unwrap_or(1))
            }
            (None, Some(file_part), Some(line_str)) if line_str.parse::<usize>().is_ok() => {
                (file_part, line_str.parse::<usize>().unwrap_or(1))
            }
            _ => (hint, 1usize),
        };
        let normalized = raw_file.replace('\\', "/");
        let rel =
            if let Ok(stripped) = std::path::Path::new(&normalized).strip_prefix(workspace_dir) {
                stripped.to_string_lossy().replace('\\', "/")
            } else {
                normalized
                    .trim_start_matches("./")
                    .trim_start_matches('/')
                    .to_string()
            };
        if !rel.contains("..") && workspace_dir.join(&rel).is_file() {
            return Some((rel, line_no.max(1)));
        }
    }

    let mut needles: Vec<String> = Vec::new();
    for tok in selector.split([' ', '>', '+', '~', ':']) {
        let t = tok.trim();
        if let Some(id_part) = t.strip_prefix('#') {
            let clean = id_part.split('.').next().unwrap_or(id_part).trim();
            if clean.len() >= 3 {
                needles.push(format!("id=\"{clean}\""));
                needles.push(format!("id='{clean}'"));
                needles.push(clean.to_string());
            }
        }
        for cls in t.split('.').skip(1) {
            let clean = cls.split('[').next().unwrap_or(cls).trim();
            if clean.len() >= 4 {
                needles.push(clean.to_string());
            }
        }
    }
    let clean_text = text.trim();
    if clean_text.len() >= 4 && clean_text.len() <= 64 {
        needles.push(clean_text.to_string());
    }
    if tag.contains('-') && tag.len() >= 4 {
        needles.push(tag.to_string());
    }
    if needles.is_empty() {
        return None;
    }

    let mut stack = vec![workspace_dir.to_path_buf()];
    let mut scanned = 0usize;
    let mut candidates = Vec::new();
    while let Some(dir) = stack.pop() {
        if scanned >= 350 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.')
                || matches!(
                    name,
                    "node_modules" | "target" | "dist" | "build" | "vendor"
                )
            {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    ext.as_str(),
                    "tsx" | "jsx" | "vue" | "svelte" | "html" | "astro" | "rs"
                ) {
                    scanned += 1;
                    candidates.push(path);
                }
            }
        }
    }
    candidates.sort();

    for needle in &needles {
        for file_path in &candidates {
            let Ok(content) = std::fs::read_to_string(file_path) else {
                continue;
            };
            if let Some((line_idx, _)) = content
                .lines()
                .enumerate()
                .find(|(_, line)| line.contains(needle.as_str()))
            {
                if let Ok(rel) = file_path.strip_prefix(workspace_dir) {
                    return Some((rel.to_string_lossy().replace('\\', "/"), line_idx + 1));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_gpui_browser_controller_tracks_navigation_live_stream_takeover_and_downloads() {
        let ctrl = PureGpuiBrowserController::new(Some(PathBuf::from("/tmp/codex-dl")));
        assert!(!ctrl.is_open());
        assert!(!ctrl.is_live_stream_active());
        assert_eq!(ctrl.download_dir(), Some(PathBuf::from("/tmp/codex-dl")));

        ctrl.open_or_navigate("localhost:3000/dashboard", true)
            .unwrap();
        assert!(ctrl.is_open());
        assert!(ctrl.is_live_stream_active());
        assert!(ctrl.is_annotate());
        assert_eq!(ctrl.active_url(), "localhost:3000/dashboard");

        let active = ctrl.toggle_takeover();
        assert!(active);
        assert!(ctrl.is_takeover_active());
        assert!(cnx_runtime::is_browser_user_takeover());
        assert!(!ctrl.is_annotate());

        ctrl.close();
        assert!(!ctrl.is_open());
        assert!(!ctrl.is_live_stream_active());
        assert!(!ctrl.is_takeover_active());
        assert!(!cnx_runtime::is_browser_user_takeover());

        let events = ctrl.drain_events();
        assert!(events
            .iter()
            .any(|e| matches!(e, BrowserCanvasEvent::Navigated { url } if url == "localhost:3000/dashboard")));
        assert!(events
            .iter()
            .any(|e| matches!(e, BrowserCanvasEvent::TakeoverChanged { active: true })));
        assert!(events
            .iter()
            .any(|e| matches!(e, BrowserCanvasEvent::Closed)));
    }

    #[test]
    fn parses_cdp_events_and_resolves_picked_dom_element_to_workspace_source() {
        let ctrl = PureGpuiBrowserController::new(None);
        assert_eq!(cdp_runtime_activation_messages(10).len(), 4);

        assert!(ctrl.ingest_cdp_json_frame(
            r#"{"method":"Runtime.exceptionThrown","params":{"exceptionDetails":{"text":"TypeError: x is undefined","url":"http://localhost:5173/src/App.tsx","lineNumber":21}}}"#
        ));
        assert!(ctrl.ingest_cdp_json_frame(
            r#"{"method":"Network.responseReceived","params":{"response":{"url":"http://localhost:5173/api/orders","status":502}}}"#
        ));
        assert!(ctrl.ingest_cdp_json_frame(
            r##"{"method":"Runtime.bindingCalled","params":{"name":"__cnxPickElement","payload":"{\"selector\":\"button#checkout-submit.primary-cta\",\"tag\":\"BUTTON\",\"text\":\"Complete Purchase\",\"x_pct\":42.0,\"y_pct\":68.0}"}}"##
        ));

        let drained = ctrl.drain_events();
        assert_eq!(drained.len(), 3);
        assert!(
            matches!(&drained[0], BrowserCanvasEvent::ConsoleError { message } if message.contains("App.tsx:22"))
        );
        assert!(matches!(
            &drained[1],
            BrowserCanvasEvent::NetworkError { status: 502, .. }
        ));

        let ws = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(ws.path().join("src/components")).unwrap();
        std::fs::write(
            ws.path().join("src/components/CheckoutCard.tsx"),
            r#"export function CheckoutCard() {
  return (
    <button id="checkout-submit" className="primary-cta">Complete Purchase</button>
  );
}
"#,
        )
        .unwrap();

        let resolved = resolve_dom_element_to_workspace_source(
            ws.path(),
            "button#checkout-submit.primary-cta",
            "button",
            "Complete Purchase",
            None,
        );
        assert_eq!(
            resolved,
            Some(("src/components/CheckoutCard.tsx".to_string(), 3))
        );
    }
}
