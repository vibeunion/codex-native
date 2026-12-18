# Codex Harness and OAuth

Codex Native exposes two runtime engines from one desktop client. The desktop
application starts new and legacy sessions in the Codex Harness-compatible
runtime by default:

- `codex_compatible`: the default session engine, with Codex-style thread/turn
  lifecycle and a JSON-RPC stdio/TCP/Unix-socket harness. The embedded desktop
  path uses the same `CodexStrict` policy and session contract without
  requiring a child process.
- `pi_native`: a pure-Rust native runtime surface for environments where no
  Codex-branded dependency may ship (e.g. CNX-only deployments).
  `cnx-harness` keeps the stable Codex-style `thread/*` / `turn/*` JSON-RPC
  contract (plus `session/*` aliases), and Pi-native turns execute through the
  same embedded Rust `PiAgent` turn loop as the desktop client — there is no
  external process, no Node.js/Bun/Python runtime requirement, and no OMP
  dependency.

The desktop setting is persisted as a session preference. Engine changes are
blocked while a turn is running. A Pi session created from a Codex session is a
fork and retains `parent_session_id`; it does not mutate the original Codex
thread.

## Build-time runtime selection

The default desktop build includes both runtime features:

```bash
cargo build -p cnx-desktop
```

Single-runtime builds with full desktop interactive UI (`nsh-ui`) and the matching Rust JSON-RPC / IDE bridge (`cnx-harness` for `cnx-only`, `codex-harness` for `codex-only`) are available via bundle features:

```bash
cargo build -p cnx-desktop --no-default-features --features codex-only
cargo build -p cnx-desktop --no-default-features --features cnx-only
```

Slim builds without `nsh-ui` remain available via `--no-default-features --features codex-harness` or `--no-default-features --features cnx-native`.

With only one feature enabled, the desktop hides the runtime selector,
normalizes restored/imported sessions to the compiled runtime, and rejects
Harness forks targeting a runtime that was not compiled.

Release packaging also bundles a zstd-compressed `codex-harness` payload
(`codex-harness.zst`), extracted on startup to
`~/.codex-native/bin/codex-harness[.exe]`. When no local official `codex`
binary is found, that bundled `codex-harness` is treated as the installed local
engine: the desktop skips the automatic managed download (no GitHub/`gh-proxy`
access, suitable for intranet deployments) and turns keep using the built-in Pi
runtime. Official Codex auto-install only runs for builds that do not ship the
bundled harness payload. For `cnx-only` packaging set
`CODEX_NATIVE_PACKAGE_VARIANT=cnx-only` (or `CODEX_NATIVE_CNX_ONLY=1`) so scripts and installers skip the
`codex-harness.zst` payload while the feature build already compiles out the
Codex engine and harness code.

## Harness

Default builds ship both `codex-harness` (`CodexHarnessServer`, `codex_compatible` default) and `cnx-harness` (`PiHarnessServer`, `pi_native` default with `session/*` aliases and `tools/list`). Single-engine builds ship the matching harness binary:

```bash
cargo run -p cnx-cli --bin codex-harness -- --workspace . --model gpt-5.4
cargo run -p cnx-cli --bin cnx-harness --no-default-features --features cnx-only -- --workspace .
```

The server accepts newline-delimited JSON-RPC requests over stdio, TCP, or Unix
domain sockets:

- `initialize`
- `thread/list`, `thread/start`, `thread/read`, `thread/resume`, `thread/import`, `thread/export`
  (`cnx-harness` also exposes `session/list`, `session/start`, `session/read`,
  `session/resume`, `session/import`, `session/export` aliases)
- `session/fork`
- `turn/start`, `turn/steer`, `turn/interrupt`, `turn/diff`
- `approval/respond`, `question/respond`
- `model/list`, `model/select`
- `tools/list`, `skills/list`, `mcpServer/list`, `mcpServer/connect`, `mcpServer/disconnect`
- `lsp/diagnostics`, `review/start`
- `ide/context`, `ide/context/read`
- `auth/providers`
- `shutdown`

Streaming execution is emitted as `turn/event` notifications (alongside
`approval/request`, `question/request`, and `turn/steered` notifications when
interactive gates or live steering fire) followed by a `turn/completed`
notification. The harness never accepts an API key in a thread/turn request;
credentials are supplied through the process environment, `providers.json`, or
the local credential store.

All turns — `codex_compatible` and `pi_native` alike — execute through the
embedded Rust `PiAgent` inside the harness process. Cross-turn context lives
on the host session transcript, `model/select` updates the thread's active
model/provider for subsequent turns, expired OAuth account tokens refresh
automatically and multi-account provider pools rotate on 401/403/429 across
Desktop, Harness, MCP Server, `cnx-cli`, and `cnx-exec`, steering is drained
from the host-side steer queue, and `turn/interrupt` deterministically aborts
the in-process turn task along with its pending approval/question channels and
steer registration. There is no child process to negotiate with, and the whole
runtime is pure Rust.

### Approval & sandbox semantics

`initialize` reports `capabilities.approvals == true` for both engines: the
host's own `approval/respond` channel gates tool execution through the
embedded Rust policy engine (`CodexStrict` for `codex_compatible`,
`PiBalanced` for `pi_native`). `turn/start` enables interactive
`approval/request` forwarding by default (`interactive_approvals: true`), and
`allow_for_session` / `allow_all_for_session` decisions persist across turns on
that thread. If a non-interactive caller explicitly passes
`"interactive_approvals": false` under `CodexStrict`, any tool verdict requiring
interactive approval fails closed rather than silently executing writes or
non-whitelisted shell commands. Interactive questions raised by tools surface
as `question/request` notifications resolved via `question/respond` in both
modes.

`turn/start` accepts structured input and execution controls beyond plain text:

- `images` (or `attachments`) entries as
  `{"mime_type": "image/png", "data_base64": "..."}` — carried on the user
  message and passed to multimodal providers in their native image form.
- `skills` / `files` string arrays — recorded on the host transcript, wired
  into active context paths for scoped `AGENTS.md` / rule discovery, and
  expanded into the prompt by the embedded agent's attachment pipeline.
- `ide_context` (or `ideContext`, falling back to the latest `ide/context`
  snapshot) — injects active editor file, cursor selection, and diagnostics
  into the turn's system context without mutating the stored user transcript.
- `cwd`, `sandbox` (`read_only`, `workspace_write`, `danger_full_access`),
  `policy` (`codex_strict`, `pi_balanced`, `pi_unrestricted`), and `model` /
  `provider` overrides, with tool execution recorded to the local audit log.

Assistant message usage telemetry (input/output/cached tokens) is surfaced as
standard `turn/event` `ProviderTelemetry`/`Completed` events, and provider
retries/fallbacks map onto `ProviderRetry`/error events.

### Transcript fidelity

Tool activity is recorded on the host transcript directly by the embedded
agent: tool calls attach as structured `tool_calls` on the assistant message,
and tool results persist as `tool_result` messages with output/error/images
split out, so review, rewind, and audit surfaces see the same shape in both
engines.

## Session import

`thread/import` accepts either a JSON object, a JSON string, or JSONL. The
importer understands common Codex `messages` and `items` records, preserves the
original items in `raw_events`, and exports a normalized Codex-compatible
document with `thread/export`.

Imported sessions are kept as Codex-compatible sessions. Use `session/fork` with
`"engine": "pi_native"` when continuing the work under the pure-Rust native
runtime. Both engines authenticate through the same embedded Rust provider
client and credential store.

## OAuth PKCE

API keys remain supported. ChatGPT uses the public OAuth client configuration
used by the official Codex client by default. Generic OAuth uses
authorization-code + PKCE with a local `127.0.0.1` callback and stores tokens
outside `desktop.json` in a file with user-only permissions.

Select a provider in **Settings → Model providers → Authentication** and then
choose **OAuth login**:

```bash
export CODEX_NATIVE_DEEPSEEK_OAUTH_AUTH_URL='https://official.example/authorize'
export CODEX_NATIVE_DEEPSEEK_OAUTH_TOKEN_URL='https://official.example/token'
export CODEX_NATIVE_DEEPSEEK_OAUTH_CLIENT_ID='official-public-client-id'
export CODEX_NATIVE_DEEPSEEK_OAUTH_SCOPES='openid profile'
```

The same variables exist for `CHATGPT`, `DEEPSEEK`, `PI`, and `CUSTOM`:

```text
CODEX_NATIVE_<PROVIDER>_OAUTH_AUTH_URL
CODEX_NATIVE_<PROVIDER>_OAUTH_TOKEN_URL
CODEX_NATIVE_<PROVIDER>_OAUTH_CLIENT_ID
CODEX_NATIVE_<PROVIDER>_OAUTH_SCOPES
```

Provider OAuth uses the provider's official CLI OAuth device/polling flow. It
reads its base URL from `CODEX_NATIVE_PROVIDER_OAUTH_BASE_URL`; no built-in endpoint is assumed. The browser authorization URL is obtained from
the provider and is never guessed.

The desktop login flow does not read browser cookies, private desktop
databases, API keys from web storage, or undocumented client secrets. After a
successful login, set `CODEX_NATIVE_AUTH_PROVIDER=chatgpt` (or `deepseek`, `provider`,
`custom`) when starting the standalone harness so it can reuse the stored
token.

The Settings page also exposes Codex session import/export. Imported JSON and
JSONL sessions preserve the original events; continuing in Pi mode creates a
fork with `parent_session_id` instead of mutating the imported Codex thread.

If a provider does not publish a public OAuth/OIDC client contract, the app
will report that the official endpoint configuration is missing instead of
pretending to support a private login flow.
