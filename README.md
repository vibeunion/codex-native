# Codex Native (Native AI Coding Agent)

A blazing-fast, lightweight native desktop AI coding assistant with a configurable application identity.

---

## Interface Preview

Captured from the native GPUI desktop build at a 1200 × 800 logical window size.

### 中文界面

![Codex Native Chinese interface](docs/screenshots/codex-native-zh.png)

### English Interface

![Codex Native English interface](docs/screenshots/codex-native-en.png)

## ⚡ Tech Stack Architecture

* **Desktop UI & Rendering**: Native GPU rendering engine (120 FPS hardware acceleration).
* **Agent Core**: Native autonomous runtime (`cnx-runtime`):
  * Full autonomous tool execution loop (`read_file`, `write_file`, `edit_file`, `bash`, `grep`, `find`, `office`, `calc`).
  * Built-in **10+ Native High-Performance Skills**: Office spreadsheet/table analytics, Word (.docx) unpacker & text extractor, presentation slide decks (Marp/Slidev), ASCII charting, scientific math evaluator, descriptive statistics, linear regression, linear algebra/matrix math, loan PMT / financial modeling, unit conversion, and calendar business days.
  * Streaming providers through an OpenAI-compatible Chat Completions endpoint.
  * Session history management and serialization.
* **Built-in Standalone CLIs (Pure Rust)**:
  * `office-cli`: High-speed tabular filtering, statistics, CSV/TSV <-> Markdown table conversion, docx text extraction, slides generation, and ASCII charts.
  * `calc-cli`: Scientific expression solver, sample statistics, bivariate linear regression, matrix operations, mortgage PMT & compound interest, unit converter, and business days calculation.
* **Ultra-Low Overhead**: Zero Electron, zero Node/V8 runtime overhead, native process startup without a bundled browser runtime. Performance depends on the workload and platform; no benchmark claims are made here.
* **No External Codex CLI**: Standalone native agent runtime without dependencies on npm or proprietary wrappers.
* **AgentConfig Bundle compatibility**: Import/export of VibeUnion `.acfg` bundles and `agentconfig://` deep-link payloads, with credential-free shared exchange, encrypted self backups, and plaintext API-key deep links and backups for one-step import.
* **Codex Harness compatibility**: Codex Harness is the default desktop runtime, with the same CodexStrict session contract plus a stdio JSON-RPC harness for external hosts; sessions support import/export/fork and Pi-native runtime forks.
* **Authentication**: API keys, ChatGPT OAuth, Provider OAuth account authorization, and OAuth 2.0 PKCE for configured providers.
* **CC Switch link import/export**: Paste a `ccswitch://v1/import?resource=provider&app=codex` link in Provider Settings to preview and import its Codex provider, endpoint, model, and API key; copy the current configuration or a provider channel back into a ccswitch link.

Provider OAuth uses the provider browser login flow. It authorizes a provider account but does not configure model access in this app. For GLM model requests, configure a separate Coding Plan API key and its matching endpoint.

### One-click brand configuration

The default display name is `Codex Native`. Override the identity without changing
source files:

```bash
APP_BRAND_NAME="Example Labs" cargo run -p cnx-desktop
```

`APP_AGENT_NAME` defaults to `<brand> Agent`, and `APP_DESCRIPTION` defaults to
`Native AI coding desktop`. Both can be set explicitly at startup. These settings
apply to the window title, interface prompts, agent identity, and generated office
artifacts. The executable and internal module names remain stable for compatibility.

### Runtime build features

The desktop build enables both runtimes by default:

```bash
cargo build -p cnx-desktop
```

For a full single-runtime build (including `nsh-ui` interactive components and the matching JSON-RPC / IDE harness binary: `cnx-harness` for `cnx-only`, `codex-harness` for `codex-only`), disable defaults and select one bundle feature:

```bash
cargo build -p cnx-desktop --no-default-features --features codex-only
cargo build -p cnx-desktop --no-default-features --features cnx-only
```

For slim builds without `nsh-ui`, use `--no-default-features --features codex-harness` or `--no-default-features --features cnx-native`.

When only one runtime is compiled, the Settings page removes the runtime
selector and persisted sessions/preferences are normalized to that runtime.

### Bundled codex-harness and CNX-only packaging

Release packages ship `codex-harness` as a zstd archive (`codex-harness.zst`, about
13 MB for the 42 MB binary). On startup the desktop app extracts it to
`~/.codex-native/bin/codex-harness[.exe]` when the app version or archive changes.
When no official `codex app-server` binary is found, that bundled
`codex-harness` is reported as the installed local engine: the desktop never
attempts an automatic network download, and turns keep running on the built-in
Pi runtime (intranet-safe, no GitHub/gh-proxy access). The official Codex engine
is only auto-installed for builds that do not package `codex-harness.zst`.

CNX-only builds (`--no-default-features --features cnx-only`) compile out the
official Codex engine and bundled-harness wiring. Set
`CODEX_NATIVE_PACKAGE_VARIANT=cnx-only` (or `CODEX_NATIVE_CNX_ONLY=1`, or the
matching GitHub repository variable) for packaging so release scripts and
installers omit `codex-harness.zst` entirely.

### Managed deployment policy (Elygate)

Standalone mode remains the default. Point `CODEX_NATIVE_MANAGED_POLICY` at a
signed `agent-policy/v1` JSON file (or place one at the platform default managed
path) together with `CODEX_NATIVE_POLICY_PUBLIC_KEYS` to enroll a device in
ManagedGateway mode. Model requests then route through the Elygate gateway with
short-lived credentials and trace headers, network egress is governed by the
shared self-resolved-domain/IP-pinning policy, MCP tools are filtered and schema
pinned, DLP is enforced, and signed audit events are queued and uploaded.

See [docs/managed-deployment-policy.md](docs/managed-deployment-policy.md) for the
schema, fail-closed matrix, gateway endpoints, offline grace/cache behavior, and
configuration variables.

### Common document inputs

PDF (text layer + OS-native OCR fallback), DOCX, XLSX, PPTX, and image files are
accepted in chat attachments, `@` workspace file references, and the `read_file`
tool. Images are sent as native multimodal input for vision-capable models, with
OS OCR text fallback for explicitly text-only models.

---

## 📁 Workspace Layout

```text
.
├── Cargo.toml                  # 14-crate Cargo workspace definition (0 cyclic dependencies)
├── crates/
│   ├── cnx-protocol/            # Layer 0: Domain types, session/workflow DTOs, tool trait, JSON Schema & path utils
│   ├── cnx-providers/           # Layer 1: Streaming LLM wire providers, OAuth/JWT auth, keychain & provider registry
│   ├── cnx-sandbox/             # Layer 1: OS/container/remote sandbox, command & network guards, SSH bridge & processes
│   ├── cnx-mcp/                 # Layer 1: MCP client & OAuth integration
│   ├── cnx-tools/               # Layer 2: Builtin tools (fs, bash, search, browser/CDP, desktop, office, calc, web), LSP & skills
│   ├── cnx-policy/              # Layer 3: Policy evaluation, Codex rules, hooks, DLP redaction, audit log & output spool
│   ├── cnx-integrations/        # Layer 4: Worktrees, Codex/Claude/Cursor import, plugins, automations, marketplace, rewind & sync
│   ├── cnx-runtime/          # Layer 5: Autonomous agent turn loop, TurnMiddleware, compaction, delegation & SessionRuntime
│   ├── cnx-workspace/           # Layer 5: Workspace file browser, Git diff/review engine, AI code review & GitHub DevOps
│   ├── cnx-app/                 # Layer 6: UI-free application service, SQLite state/session store, FTS search, i18n & failover
│   ├── cnx-harness/             # Layer 6: JSON-RPC app-server harnesses (codex-harness, cnx-harness), MCP stdio server & headless
│   ├── cnx-cli/                 # Layer 7: CLI & harness binaries (cnx-cli, cnx-exec, codex-harness, cnx-harness, office-cli, calc-cli)
│   ├── cnx-desktop/             # Layer 7: Native GPUI desktop application (workbench, panels, settings, interactions, workflow UI)
│   └── cnx-sandboxd/   # Layer 7: Standalone remote sandbox HTTP daemon
└── .github/workflows/
    └── build.yml               # Multi-platform CI pipeline (macOS + Windows)
```

---

## 🚀 Quick Start

### Prerequisites
* Rust toolchain (1.80+ or latest stable)
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

### Run Tests
```bash
cargo test --workspace
cargo test --locked -p cnx-protocol --test architecture_guardrails -- --nocapture
```

### Run Desktop App
```bash
cargo run -p cnx-desktop
# 或者直接运行编译出的原生二进制文件：
./codex-native
```

### Local Whisper voice input

The Composer microphone button records from the default input device, converts
audio to 16 kHz mono, segments speech locally, and invokes the installed
`whisper-cli` with a multilingual Whisper `base` model. Transcription is placed
in the current draft and is never submitted automatically.

Install `whisper.cpp` and download the higher-precision quantized small model:

```bash
brew install whisper-cpp
mkdir -p "$HOME/Library/Application Support/Codex Native/models"
curl -fL \
  https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin \
  -o "$HOME/Library/Application Support/Codex Native/models/ggml-small-q5_1.bin"
```

The macOS default model path is the directory above. Override it when needed:

```bash
export WHISPER_CLI_PATH=/opt/homebrew/bin/whisper-cli
export WHISPER_MODEL_PATH="$HOME/Library/Application Support/Codex Native/models/ggml-small-q5_1.bin"
export WHISPER_LANGUAGE=auto
cargo run -p cnx-desktop
```

The first use may require granting microphone access to the app in macOS
Privacy & Security settings.

Release builds download and SHA-256 verify the same model in CI. The macOS app
bundle and Windows zip include it under `models/`; the standalone model is also
published as a separate release asset.

---

## 🪟 Windows 安装与系统集成 (Inno Setup & System Integration)

> **系统要求**：Windows 10 x64 1809（build 17763）及以上；不支持 32 位或 ARM 架构。

Codex Native 在 Windows 上提供了标准的 **Inno Setup 6 图形化安装向导（推荐）**，支持免管理员权限用户级安装（参考 VS Code User Setup）：

### 1. 标准图形化安装向导（推荐）
直接从 Release 下载并双击运行 **`codex-native-windows-x64-setup.exe`**：
* 完整的原生 Windows 向导界面（简体中文 / English），支持自定义安装路径、勾选桌面快捷方式与用户 `PATH`；
* 一次打包主程序 `codex-native.exe`、`office-cli.exe`、`calc-cli.exe`、Whisper 语音模型与微软签名版 `coreutils.exe`；
* 支持安装完成后一键启动，以及通过 Windows「设置 → 应用」标准卸载。

本地也可以直接使用 Inno Setup 6 编译安装包（需先准备 `dist\windows\` 目录）：
```powershell
iscc /DAppVersion=0.4.6 /DSourceDir=dist\windows /DOutputDir=dist scripts\installer.iss
```

### 2. 命令行 / 便携运行（便携压缩包）
若下载便携压缩包 `codex-native-windows-x64.zip`，解压后可直接双击 `codex-native.exe` 便携启动，或通过 CLI 参数完成安装与维护：
```powershell
# 注册用户目录安装、桌面/开始菜单快捷方式与用户环境变量 PATH
.\codex-native.exe --install

# 便携模式直接运行（与直接双击相同）
.\codex-native.exe --portable

# 查看当前安装、Coreutils 与内置 brush Agent Shell 状态
.\codex-native.exe --install-status

# 清理快捷方式、环境变量与安装文件
.\codex-native.exe --uninstall
```

### 3. 图形界面内一键修复与集成
打开 Codex Native 桌面端后，点击左下角 **设置 (Settings) -> Windows 安装与系统集成**，即可随时一键修复快捷方式与用户 `PATH`（纯 Win32 COM/注册表直连，零系统 PowerShell 依赖），并查看 Coreutils 与 Agent Shell 运行时状态。

### 4. 内置纯 Rust Bash (`brush-core`) + Direct `argv` + Microsoft Coreutils（零 PowerShell 依赖）
* **内置纯 Rust Bash 与 Direct `argv`**：Agent 命令默认通过嵌入式 `brush-core` Bash 解释器与 Direct `argv` 进程直连执行，结合 Windows Job Object + 受限/低完整性令牌（Low-Integrity Token）实现免提权 OS 沙箱隔离，完全不依赖系统 Windows PowerShell 5.1 或 PowerShell 7。
* **默认安装 Coreutils**：Windows 安装包（`setup.exe` 与便携 `.zip`）默认附带微软签名版 [`microsoft/coreutils`](https://github.com/microsoft/coreutils)（MIT License）。Inno Setup 安装器与 `--install` 自安装器会自动将其免提权部署至 `%LOCALAPPDATA%\Programs\<AppName>\coreutils\bin`（通过 NTFS 硬链接提供 `ls`、`cat`、`sort`、`uniq`、`wc`、`head`、`tail` 等 POSIX 工具）并加入运行时 `PATH`，与内置 `grep`/`which`/`sh`/`bash` 无缝协同。

---

## 🧩 可选插件分发与 Hook 信任策略 (Optional Plugins & Hook Trust Policy)

* **核心安装包领域纯净 (Core Domain Purity)**：主分发安装包（`*-windows-x64-setup.exe`、`*-windows-x64.zip`、`*-macos-arm64.dmg`）仅内置通用浏览器会话桥接扩展（`plugins/browser-bridge`），不捆绑特定行业 SOP 或可选软护栏插件，符合 `architecture-policy.toml` 领域纯净门禁。
* **独立伴生插件包 (`*-optional-plugins.zip`)**：可选 Codex 标准插件包（`mimosa-security-guard` 本地安全软护栏包、`component-datasheet-sop` 电子元器件手册核对与测试指导书技能包）随每次 Release 打包为独立伴生资产 `*-optional-plugins.zip`（同步写入 `SHA256SUMS`、`latest.json` 与 CTFile 下载表）。解压后可在 **设置 → MCP 与插件 → Codex 插件与生态兼容 → 导入本地目录** 一键离线托管至 `~/.codex-native/plugins/`。
* **零越权 SHA-256 指纹强制信任 (`HookSourceKind::Plugin`)**：
  * `HookSourceKind::Managed` 严格保留给操作系统级企业托管路径（`/etc/codex/hooks.json` 与 `%ProgramData%\OpenAI\Codex\hooks.json`）；
  * 所有工作区钩子（`.codex/hooks.json`）与插件钩子（含 `mimosa-security-guard` 及桌面端 Mimosa 快捷开关）统一归类为需哈希信任的 `Workspace` / `Plugin` 来源，必须经用户显式开启或审批并将命令及底层脚本内容的精确 **SHA-256 指纹**锁定至 `trusted_hook_hashes` 后方可执行；底层脚本一旦在磁盘上发生变更，信任状态自动失效并拦截待审，且严格服从企业策略 `allow_managed_hooks_only`。
  * Windows 下未显式指定 `commandWindows` 的 POSIX / 插件 Hook 默认通过嵌入式 `brush-core` Bash + 内置 Coreutils 执行，无需系统安装 PowerShell 或 Git Bash。

---

## 📜 License
GNU Affero General Public License v3.0 only (AGPL-3.0-only). See [LICENSE](LICENSE)
for the license notice and the complete terms at
https://www.gnu.org/licenses/agpl-3.0.html.

## Reproducible builds and releases

`Cargo.lock` is part of this application source. CI runs `cargo fmt --all -- --check`,
`cargo clippy --locked --workspace --all-targets -- -D warnings`, and
`cargo test --locked --workspace`. Use `--locked` when building release artifacts.

Pushing a `v*` tag runs the checks and builds, then publishes the Windows Inno Setup installer (`*-windows-x64-setup.exe`),
Windows portable bundle (`*-windows-x64.zip`), macOS arm64 DMG (`*-macos-arm64.dmg`), optional plugins companion archive (`*-optional-plugins.zip`), and `SHA256SUMS` as GitHub Release assets.

### 国内下载（CTFile）

每个正式版本都会在 GitHub Release 中同时发布 CTFile 国内下载表：

- [最新 Release（含 CTFile 下载地址）](https://github.com/vibeunion/codex-native/releases/latest)
- Release 资产中的 `ctfile-links.md` 保存每个二进制文件的 canonical CTFile 地址、大小和 SHA-256。
- CTFile 公共目录由仓库变量 `CTFILE_PUBLIC_ROOT_URL` 配置，形如
  `https://url88.ctfile.com/dir/d123456`；未设置时，流水线会根据
  `CTFILE_FOLDER_ID` 生成目录地址。

仓库管理员需要在 GitHub Actions Secrets 中配置 `CTFILE_SESSION` 和
`CTFILE_FOLDER_ID`。当这两项未配置或 CTFile 上传/回读失败时，流水线会输出警告并继续完成 GitHub Release 资产发布（不附带 `ctfile-links.md`）。当前仓库没有凭空写入
具体 CTFile 文件夹 ID；配置真实公开目录后，Release notes 和 `ctfile-links.md`
会自动显示可直接复制的文件地址。

下载量用于支持 macOS 代码签名、Apple notarization 和 App Store 开发者费用，
但 CTFile 下载次数不等于独立用户数。统计口径、预算和月度复盘见
[`docs/release-download-plan.md`](docs/release-download-plan.md)。

Tag builds require the repository secrets `MACOS_CERTIFICATE_P12_BASE64`,
`MACOS_CERTIFICATE_PASSWORD`, `MACOS_SIGNING_IDENTITY`, `APPLE_ID`,
`APPLE_TEAM_ID`, and `APPLE_APP_PASSWORD`. CI imports the Developer ID
certificate, signs the app and embedded binaries, submits the app to Apple's
notary service, staples the ticket, and verifies the stapled bundle before
publishing the archive. Local packaging stays unsigned unless
`MACOS_SIGNING_IDENTITY` is provided.

## Reports require source data

`office-cli report gen --file report.json --out report.md` renders supplied data without
inventing measurements, dates, target assessments or recommendations. The Agent's
`office` tool accepts the same JSON as its `report` property with `action: "report_gen"`.
Required input shape (illustrative data, replace with your actual data):

```json
{
  "title": "Delivery report",
  "author": "Engineering",
  "date": "2026-10-24",
  "summary": "Two completed deliveries recorded in the supplied dataset.",
  "kpis": [["Completed deliveries", "2"]],
  "table": {"headers": ["Project", "Deliveries"], "rows": [["Example", "2"]]}
}
```

Missing report fields, unknown query operators/columns, and invalid numeric array
members return errors. Statistical CLI input such as `1,invalid,3` is rejected in full.

## Provider request limits

The client allows 30 seconds for response headers, 60 seconds without stream data,
and 300 seconds for the whole request. Heartbeats do not extend the total deadline.
Timed-out or incomplete responses retain their received text and return an error.

SSE events support multiline data and UTF-8 split across network packets. Individual
events are limited to 4 MiB and the complete response to 16 MiB. Tool calls require
unique IDs and JSON object arguments, with at most 128 calls and 1 MiB of arguments
per call. HTTP error diagnostics are bounded and redact the configured API credential.

Provider names in configuration use this same Chat Completions transport; a native
Anthropic Messages or Ollama Chat adapter is not implemented. See
[`docs/project-review-status.md`](docs/project-review-status.md) for current acceptance evidence.
