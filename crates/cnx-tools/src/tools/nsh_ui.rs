use crate::tools::Tool;
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use nsh_core::prelude::*;
use nsh_core::{ApproxTextEngine, MountBatch, MountItem, Points, Size};
use nsh_engine::{App, AppError, Bundle, Engine, EngineConfig, MountSink};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc, LazyLock, Mutex,
};
use std::time::{Duration, Instant};

pub const MAX_NSH_TSX_BYTES: usize = 128 * 1024;
const MAX_SUBMISSIONS_QUEUE: usize = 64;

pub const NSH_UI_GUIDE_PROMPT: &str = r#"# NSH UI Rules (`render_nsh_ui`)
- Write a single self-contained `App.tsx` ending with `mount(App);`.
- Allowed imports ONLY:
  - `"nsh"`: `mount`, `signal`, `effect`, `batch`, `untracked`, `nativeModule`, `View`, `Text`, `Scroll`, `List`
  - `"nsh/base"`: `Button`, `Input`, `NumberInput`, `Switch`, `Checkbox`, `Select`, `Tabs`, `Tab`, `Progress`, `Slider`, `Accordion`, `Collapsible`, `Radio`, `RadioGroup`, `Table`
  - `"nsh/base/plot"`: `Plot`, `Bar`, `Line`, `Area`, `PlotAxis`, `Grid`, `PlotLabel`, `Rule`
- Globals (no import): `<If when={...} else={...}>`, `<Each of={...} key={(item) => item.id}>{(item, index) => ...}</Each>` (IMPORTANT: `key` receives raw `item`, NOT an accessor `item()`!).
- Host callback:
  `const { Agent } = nativeModule<{ Agent: { submit(actionId: string, payloadJson: string): void; log(message: string): void } }>("host/agent");`
- Solid-style reactivity: component runs ONCE; call signals directly inside JSX (`{count()}`), never inside nested arrow functions (`{() => count()}` will not track).
- ALL visible text MUST be inside `<Text>...</Text>`.
- `nsh/base` components are unstyled: NO `variant` prop on `<Button>`. Style with Tailwind `class="..."` tokens (`bg-background`, `text-foreground`, `bg-card`, `text-card-foreground`, `border-border`, `bg-primary`, `text-primary-foreground`, `bg-secondary`, `text-secondary-foreground`, `bg-muted`, `text-muted-foreground`, `bg-destructive`, `text-destructive`) or object `style={{ height: 220 }}` (NEVER string `style="height: 220px"`).
- Event payloads: `Input`/`NumberInput`/`Select` `onChange={({ value }) => ...}`; `Switch`/`Checkbox` `onChange={({ checked }) => ...}`.
- FORBIDDEN: `"react"`, React hooks (`useState`/`useEffect`), relative imports (`"./..."`), HTML DOM tags (`<div>`, `<span>`, `<button>`, `<input>`)."#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NshAgentSubmission {
    pub seq: u64,
    pub action_id: String,
    pub payload_json: String,
}

static SUBMISSIONS: LazyLock<Mutex<VecDeque<NshAgentSubmission>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));
static SUBMISSION_SEQ: AtomicU64 = AtomicU64::new(0);

/// Returns a monotonic sequence number incremented on every `Agent.submit(...)` call.
pub fn submission_seq() -> u64 {
    SUBMISSION_SEQ.load(Ordering::Relaxed)
}

/// Drains all pending `Agent.submit(...)` calls emitted by embedded NSH surfaces.
pub fn drain_submissions() -> Vec<NshAgentSubmission> {
    SUBMISSIONS
        .lock()
        .map(|mut q| q.drain(..).collect())
        .unwrap_or_default()
}

/// Host bridge exposed to NSH TSX modules via `nativeModule("host/agent")`.
#[module]
pub struct Agent;

#[module]
impl Agent {
    /// Submits a structured UI interaction back to the coding agent host.
    pub fn submit(action_id: String, payload_json: String) {
        let seq = SUBMISSION_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut queue) = SUBMISSIONS.lock() {
            if queue.len() >= MAX_SUBMISSIONS_QUEUE {
                queue.pop_front();
            }
            queue.push_back(NshAgentSubmission {
                seq,
                action_id,
                payload_json,
            });
        }
    }

    /// Writes a diagnostic log from an NSH TSX widget.
    pub fn log(message: String) {
        tracing::debug!(target: "nsh::widget", "{message}");
    }
}

/// Trimmed `nsh/base` component registry excluding heavy editor/terminal/emoji/picker subsystems.
pub fn base_registry() -> Registry {
    nsh_base::registry_of([
        nsh_base::parts::core,
        nsh_base::parts::select,
        nsh_base::parts::fields,
        nsh_base::parts::table,
        nsh_base::parts::plot,
    ])
}

/// Host bridge registry for `host/agent`.
pub fn host_agent_registry() -> Registry {
    let mut registry = Registry::ui_set("host/agent");
    registry.module::<Agent>();
    registry
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NshUiToolOutput {
    pub kind: String,
    pub id: String,
    pub title: String,
    pub placement: String,
    pub height_px: u32,
    pub tsx: String,
    pub compiled_js: String,
    pub node_count: usize,
    pub compile_ms: f64,
    pub runtime_ms: f64,
}

pub fn parse_nsh_ui_tool_output(output: &str) -> Option<NshUiToolOutput> {
    let parsed: NshUiToolOutput = serde_json::from_str(output).ok()?;
    if parsed.kind == "nsh_ui" && !parsed.compiled_js.is_empty() {
        Some(parsed)
    } else {
        None
    }
}

#[derive(Debug, Clone)]
pub struct VerifiedNshBundle {
    pub compiled_js: String,
    pub node_count: usize,
    pub compile_ms: f64,
    pub runtime_ms: f64,
}

static RE_MOUNT_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bmount\s*\(").expect("valid mount regex"));
static RE_REACT_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"from\s+["']react(?:/[^"']*)?["']"#).expect("valid react regex"));
static RE_RELATIVE_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"from\s+["']\.\.?/"#).expect("valid rel import regex"));
static RE_REACT_HOOKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:useState|useEffect|useMemo|useCallback|useRef)\s*\(")
        .expect("valid hooks regex")
});
static RE_HTML_TAGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<(?:div|span|button|input|form|select|table|p|h1|h2|h3|ul|li)(?:[\s>/])")
        .expect("valid html tag regex")
});
static RE_STRING_STYLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bstyle\s*=\s*["']"#).expect("valid style regex"));
static RE_BUTTON_VARIANT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Button\b[^>]*\bvariant\s*=").expect("valid button variant regex")
});
static RE_EACH_KEY_ACCESSOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<Each\b[^>]*\bkey\s*=\s*\{\s*\(?([A-Za-z_$][\w$]*)\)?\s*=>")
        .expect("valid each key regex")
});

/// Performs fast static checks for common LLM NSH TSX mistakes before compilation.
pub fn lint_nsh_tsx(tsx: &str) -> Vec<String> {
    let mut issues = Vec::new();
    if tsx.trim().is_empty() {
        issues.push("TSX source is empty.".to_string());
        return issues;
    }
    if tsx.len() > MAX_NSH_TSX_BYTES {
        issues.push(format!(
            "TSX source ({} bytes) exceeds {} byte limit.",
            tsx.len(),
            MAX_NSH_TSX_BYTES
        ));
    }
    if !RE_MOUNT_CALL.is_match(tsx) {
        issues.push("Missing `mount(App);` bootstrap call.".to_string());
    }
    if RE_REACT_IMPORT.is_match(tsx) {
        issues.push("Do not import from \"react\". Use \"nsh\" and \"nsh/base\".".to_string());
    }
    if RE_RELATIVE_IMPORT.is_match(tsx) {
        issues.push(
            "Relative imports (\"./...\" / \"../...\") are forbidden in single-module NSH UI."
                .to_string(),
        );
    }
    if RE_REACT_HOOKS.is_match(tsx) {
        issues.push(
            "React hooks (useState/useEffect/etc.) are not supported. Use `signal` / `effect` from \"nsh\"."
                .to_string(),
        );
    }
    if let Some(m) = RE_HTML_TAGS.find(tsx) {
        issues.push(format!(
            "HTML DOM tag `{}` is forbidden. Use NSH components (`<View>`, `<Text>`, `<Button>`, `<Input>`, etc.).",
            m.as_str().trim()
        ));
    }
    if RE_STRING_STYLE.is_match(tsx) {
        issues.push(
            "String `style=\"...\"` is invalid in NSH. Use Tailwind `class=\"...\"` or object `style={{ height: 220 }}`."
                .to_string(),
        );
    }
    if RE_BUTTON_VARIANT.is_match(tsx) {
        issues.push(
            "`<Button>` in `nsh/base` has NO `variant` prop. Style it using Tailwind `class=\"...\"`."
                .to_string(),
        );
    }
    for cap in RE_EACH_KEY_ACCESSOR.captures_iter(tsx) {
        if let (Some(full), Some(param)) = (cap.get(0), cap.get(1)) {
            let tail = &tsx[full.end()..];
            let mut end_idx = tail.find('}').unwrap_or(tail.len().min(80));
            while end_idx > 0 && !tail.is_char_boundary(end_idx) {
                end_idx -= 1;
            }
            let body = &tail[..end_idx];
            let bad_call = format!("{}()", param.as_str());
            if body.contains(&bad_call) {
                issues.push(format!(
                    "In `<Each key={{...}}>`, `{}` is the raw item, NOT an accessor function; write `{}.field` instead of `{}`.",
                    param.as_str(),
                    param.as_str(),
                    bad_call
                ));
            }
        }
    }
    issues
}

struct HeadlessMountSink {
    mounted: Arc<AtomicBool>,
    nodes: Arc<AtomicUsize>,
    errors: Arc<Mutex<Vec<String>>>,
    tx: std::sync::mpsc::Sender<()>,
}

impl MountSink for HeadlessMountSink {
    fn submit(&self, batch: MountBatch) {
        let created = batch
            .items
            .iter()
            .filter(|item| matches!(item, MountItem::Create { .. }))
            .count();
        if created > 0 {
            self.nodes.fetch_add(created, Ordering::Relaxed);
            self.mounted.store(true, Ordering::Release);
            let _ = self.tx.send(());
        }
    }

    fn report_error(&self, message: &str) {
        if let Ok(mut errs) = self.errors.lock() {
            errs.push(message.to_string());
        }
        let _ = self.tx.send(());
    }

    fn report(&self, error: &AppError) {
        self.report_error(&error.to_string());
    }
}

/// Runs static lint, in-process `oxc` compilation, and headless QuickJS mount verification.
pub fn compile_and_verify_nsh_tsx(tsx: &str) -> std::result::Result<VerifiedNshBundle, String> {
    let issues = lint_nsh_tsx(tsx);
    if !issues.is_empty() {
        return Err(issues
            .into_iter()
            .enumerate()
            .map(|(i, msg)| format!("{}. {msg}", i + 1))
            .collect::<Vec<_>>()
            .join("\n"));
    }

    let t_compile = Instant::now();
    let ui_sets = [base_registry().into(), host_agent_registry().into()];
    let compiled_js = nsh_bundler::compile_module("App.tsx", tsx, &ui_sets)
        .map_err(|err| format!("TSX compile error:\n{err}"))?;
    let compile_ms = t_compile.elapsed().as_secs_f64() * 1000.0;

    let t_runtime = Instant::now();
    let mounted = Arc::new(AtomicBool::new(false));
    let nodes = Arc::new(AtomicUsize::new(0));
    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let (tx, rx) = std::sync::mpsc::channel();

    let mut cfg = EngineConfig::new(App::Js(Bundle::source(compiled_js.clone())));
    cfg.context = nsh_engine::with_inline_root(cfg.context);
    cfg.ui_sets = vec![base_registry(), host_agent_registry()];
    cfg.viewport = Size::new(Points(800.0), Points(540.0));

    let sink = HeadlessMountSink {
        mounted: Arc::clone(&mounted),
        nodes: Arc::clone(&nodes),
        errors: Arc::clone(&errors),
        tx,
    };
    let _engine = Engine::start(cfg, || ApproxTextEngine, sink)
        .map_err(|e| format!("Failed to start NSH engine: {e}"))?;

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if errors.lock().is_ok_and(|e| !e.is_empty()) {
            break;
        }
        if mounted.load(Ordering::Acquire) {
            let _ = rx.recv_timeout(Duration::from_millis(60));
            break;
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        let _ = rx.recv_timeout(rem.min(Duration::from_millis(40)));
    }

    let runtime_ms = t_runtime.elapsed().as_secs_f64() * 1000.0;
    let errs = errors.lock().map(|e| e.clone()).unwrap_or_default();
    if !errs.is_empty() {
        return Err(format!("QuickJS runtime error:\n{}", errs.join("\n")));
    }

    let node_count = nodes.load(Ordering::Relaxed);
    if node_count == 0 {
        return Err(
            "No UI nodes were mounted within 3s. Ensure `mount(App);` renders `<View>`/`<Text>` elements."
                .to_string(),
        );
    }

    Ok(VerifiedNshBundle {
        compiled_js,
        node_count,
        compile_ms,
        runtime_ms,
    })
}

#[derive(Default)]
pub struct RenderNshUiTool;

impl RenderNshUiTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for RenderNshUiTool {
    fn name(&self) -> &str {
        "render_nsh_ui"
    }

    fn description(&self) -> &str {
        "Compile, verify in a headless QuickJS sandbox, and render a stateful native GPU interactive UI panel (TSX using nsh, nsh/base, nsh/base/plot, and host/agent)."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Optional stable identifier for updating an existing panel."
                },
                "title": {
                    "type": "string",
                    "description": "Short human-readable title for the interactive panel."
                },
                "tsx": {
                    "type": "string",
                    "description": "Single-module NSH TSX source ending with `mount(App);`. Must only import from \"nsh\", \"nsh/base\", \"nsh/base/plot\", and call `nativeModule(\"host/agent\").Agent.submit(actionId, payloadJson)` for user actions."
                },
                "placement": {
                    "type": "string",
                    "enum": ["inline", "sidebar"],
                    "description": "Where to present the UI: `inline` in the transcript (default) or `sidebar` in the right artifact pane."
                },
                "height_px": {
                    "type": "integer",
                    "minimum": 180,
                    "maximum": 720,
                    "description": "Preferred height in logical pixels for inline cards (default 380)."
                }
            },
            "required": ["title", "tsx"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let title = arguments
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("Missing required `title` string")?
            .to_string();
        let tsx = arguments
            .get("tsx")
            .and_then(|v| v.as_str())
            .context("Missing required `tsx` string")?
            .to_string();
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("nsh_panel")
            .to_string();
        let placement = match arguments.get("placement").and_then(|v| v.as_str()) {
            Some("sidebar") => "sidebar".to_string(),
            _ => "inline".to_string(),
        };
        let height_px = arguments
            .get("height_px")
            .and_then(|v| v.as_u64())
            .map(|h| h.clamp(180, 720) as u32)
            .unwrap_or(380);

        let tsx_for_verify = tsx.clone();
        let verified =
            tokio::task::spawn_blocking(move || compile_and_verify_nsh_tsx(&tsx_for_verify))
                .await
                .context("NSH UI verification task panicked")?;

        let verified = match verified {
            Ok(v) => v,
            Err(err) => {
                bail!(
                    "NSH UI validation failed. Fix the issues below and call `render_nsh_ui` again:\n{err}"
                );
            }
        };

        let output = NshUiToolOutput {
            kind: "nsh_ui".to_string(),
            id,
            title,
            placement,
            height_px,
            tsx,
            compiled_js: verified.compiled_js,
            node_count: verified.node_count,
            compile_ms: verified.compile_ms,
            runtime_ms: verified.runtime_ms,
        };
        serde_json::to_string(&output).context("Failed to serialize NSH UI tool output")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_TSX: &str = r#"
import { mount, signal, Text, View, nativeModule } from "nsh";
import { Button, Input, Switch } from "nsh/base";

const { Agent } = nativeModule<{ Agent: { submit(a: string, b: string): void } }>("host/agent");

function App() {
  const dryRun = signal(false);
  const note = signal("staging");
  return (
    <View class="flex-1 p-4 gap-3 bg-background">
      <Text class="text-base font-semibold text-foreground">NSH Panel</Text>
      <Switch checked={dryRun()} onChange={({ checked }) => dryRun.set(checked)} />
      <Input value={note()} onChange={({ value }) => note.set(value)} />
      <Button
        onPress={() => Agent.submit("confirm", JSON.stringify({ dryRun: dryRun(), note: note() }))}
        class="rounded bg-primary px-3 py-2"
      >
        <Text class="text-sm text-primary-foreground">Submit</Text>
      </Button>
    </View>
  );
}

mount(App);
"#;

    #[test]
    fn valid_tsx_passes_lint_compile_and_headless_mount() {
        let verified = compile_and_verify_nsh_tsx(VALID_TSX).expect("valid TSX should pass");
        assert!(verified.node_count > 0);
        assert!(!verified.compiled_js.is_empty());
    }

    #[test]
    fn static_lint_rejects_common_llm_mistakes() {
        let bad_style = r#"
import { mount, View, Text } from "nsh";
function App() { return <View style="height: 220px"><Text>Hi</Text></View>; }
mount(App);
"#;
        let issues = lint_nsh_tsx(bad_style);
        assert!(issues.iter().any(|i| i.contains("style=\"...\"")));

        let bad_hooks = r#"
import { mount, View, Text } from "nsh";
function App() { const [x] = useState(0); return <View><Text>{x}</Text></View>; }
mount(App);
"#;
        let issues = lint_nsh_tsx(bad_hooks);
        assert!(issues.iter().any(|i| i.contains("React hooks")));

        let bad_each = r#"
import { mount, View, Text } from "nsh";
function App() {
  const rows = [{ id: "1" }];
  return <View><Each of={rows} key={item => item().id}>{(r) => <Text>{r().id}</Text>}</Each></View>;
}
mount(App);
"#;
        let issues = lint_nsh_tsx(bad_each);
        assert!(issues.iter().any(|i| i.contains("NOT an accessor")));

        let bad_button_variant = r#"
import { mount, Text } from "nsh";
import { Button } from "nsh/base";
function App() { return <Button variant="primary"><Text>Go</Text></Button>; }
mount(App);
"#;
        let issues = lint_nsh_tsx(bad_button_variant);
        assert!(issues.iter().any(|i| i.contains("variant")));
    }

    #[test]
    fn headless_runtime_catches_js_exceptions() {
        let runtime_boom = r#"
import { mount, View, Text } from "nsh";
function App() {
  const obj: any = null;
  return <View><Text>{obj.missing.prop}</Text></View>;
}
mount(App);
"#;
        let err = compile_and_verify_nsh_tsx(runtime_boom).expect_err("runtime throw should fail");
        assert!(err.contains("QuickJS runtime error"));
    }

    #[tokio::test]
    async fn render_nsh_ui_tool_roundtrip_and_self_repair_error() {
        let tool = RenderNshUiTool::new();
        let ok_json = tool
            .execute(json!({
                "title": "Deploy",
                "tsx": VALID_TSX,
                "placement": "sidebar",
                "height_px": 420
            }))
            .await
            .expect("tool execute should succeed");
        let parsed = parse_nsh_ui_tool_output(&ok_json).expect("output should parse");
        assert_eq!(parsed.title, "Deploy");
        assert_eq!(parsed.placement, "sidebar");
        assert_eq!(parsed.height_px, 420);
        assert!(parsed.node_count > 0);

        let err = tool
            .execute(json!({
                "title": "Broken",
                "tsx": "import { mount, View } from 'nsh'; function App(){ return <div>bad</div>; } mount(App);"
            }))
            .await
            .expect_err("HTML div should trigger validation failure");
        assert!(err.to_string().contains("call `render_nsh_ui` again"));
    }

    #[test]
    fn lint_nsh_tsx_handles_cjk_without_closing_brace_safely() {
        let padding = "中文内容".repeat(25);
        let tsx = format!("<Each key={{item => item.id + '{padding}'");
        let _ = lint_nsh_tsx(&tsx);
    }
}
