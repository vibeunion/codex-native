# ZCode 3.16.2 与 Codex Native 功能对比及完善清单

- **参考基线**：`zai-org/ZCode` 3.16.2（commit `3c5b227649371507ddc4eb46ac5133afe6db1cab`，本地参考仓 `/Volumes/space/Datas/tmp-zcode-parity-3c5b227`）
- **目标工程**：`codex-native`（纯 Rust + GPUI 原生桌面实现，工作区 `crates/pi-agent-core` 与 `crates/pi-desktop`）
- **状态图例**：
  - ✅ **已实现**：原有已具备完整可验证实现
  - 🆕 **本次完善**：本次对照 ZCode 源码补齐或接通真实逻辑
  - 🟡 **部分对齐**：核心能力已具备，仍有局部差异或待端到端联调项
  - ⛔ **有意不引入**：因架构边界（纯 Rust/GPUI、无 Electron/WebView/云端账户系统）而明确不引入

---

## 一、关于 `erkamyaman/rust-anything` 的工程结论

经过对照 `rust-anything` 的工作机制与 ZCode 3.16.2 源码体量评估，决定 **不将 `rust-anything` 接入 `codex-native` 主仓库**：

1. **架构不匹配**：ZCode 约 5,566 个非测试 TS/TSX 文件中超过 4,500 个位于 `packages/ui`（React/Tailwind/Radix/Lexical）和 `packages/desktop`（Electron）。`rust-anything` 本身不迁移 Electron/React 界面，也不包含自动翻译器，其主路径是通过 `napi-rs` 在原 Node/TS 仓库内逐函数替换热点逻辑；而 `codex-native` 已经是独立运行的纯 Rust + GPUI 桌面应用。
2. **核心接口受限**：ZCode 的 `packages/services` 与 `apps/zcode-cli/packages/core` 大量依赖回调、依赖注入、流式 SSE、PTY/子进程与异步状态机，恰好落在 `rust-anything` `bridge` 明确拒绝（`void`、函数回调、方法接口、`Iterator`）或无法提速的 I/O 等待边界内。
3. **局部可借鉴用法**：若未来需要让 `codex-native` 与 ZCode 的某些纯数据逻辑模块（如 `packages/shared/src/zcode-protocol-v4/` 协议编解码/归约器、`packages/model-option-map/` DSL、`subagent-profile-parser.ts`）做 1:1 行为校验，可在 ZCode 临时副本上离线运行 `rust-anything record --from-tests` 生成 golden cases，再沉淀为 `crates/pi-agent-core/tests/` 的纯 Rust 回归测试。

---

## 二、八大领域功能对比

### 1. Agent Core 与上下文管理

| 功能项 | ZCode 3.16.2 参考实现 | Codex Native 现状 | 状态 |
| --- | --- | --- | --- |
| 流式推理与多轮工具循环 | `apps/zcode-cli/packages/core/src/agent/`、`packages/provider/` | `crates/pi-agent-core/src/agent.rs`、`provider/stream.rs`（SSE 分片、超时与凭据脱敏） | ✅ |
| 自动 Microcompact（清理旧工具输出） | `apps/zcode-cli/packages/core/src/compact/microcompact.ts` | `crates/pi-agent-core/src/compact.rs`（`microcompact_messages`，保留最近 5 条成功输出、跳过错误、最小节省保护，并在 `PiAgent::run_turn_inner` 每轮前触发） | 🆕 |
| 手动 `/compact` 压缩与摘要折叠 | `apps/zcode-cli/packages/core/src/compact/manual.ts` | `crates/pi-agent-core/src/compact.rs`（`compact_conversation`，折叠旧轮次、汇总用户意图/改过的文件/命令与自定义关注指令、保证不膨胀） | 🆕 |
| 工作区指令自动注入（`.agents Protocol`） | `AGENTS.md` / `.zcode/AGENTS.md` 发现与注入 | `crates/pi-agent-core/src/workspace_context.rs`（`discover_instructions`，读取根目录 `AGENTS.md` / `CLAUDE.md` / `.zcode/AGENTS.md`，防符号链接逃逸与字节上限） | 🆕 |
| 工具执行策略与风险拦截 | `apps/zcode-cli/packages/core/src/permission/` | `crates/pi-agent-core/src/runtime.rs`（`check_tool_policy` 在 `agent.rs` 执行工具前按 `CodexStrict` / `PiBalanced` / `PiUnrestricted` 校验高危命令） | 🆕 |
| 多引擎 / Harness 兼容 | `packages/shared/src/zcode-protocol-v4/`、`apps/zcode-cli` | `crates/pi-agent-core/src/harness.rs`（JSON-RPC stdio harness、`thread/*`、`turn/*`、`session/fork`） | 🟡 |

### 2. 内置工具与工作区安全边界

| 功能项 | ZCode 3.16.2 参考实现 | Codex Native 现状 | 状态 |
| --- | --- | --- | --- |
| 文件读写与精确编辑 | `tool/handlers/read.ts`、`write.ts`、`edit.ts` | `crates/pi-agent-core/src/tools/fs.rs` + `WorkspacePath` 边界与防符号链接越权 | ✅ |
| 工作区文本/文件搜索与 `.zcodeignore` | `tool/handlers/grep.ts`、`glob.ts`、`.zcodeignore` | `crates/pi-agent-core/src/tools/search.rs`（`GrepTool`、`FindTool` 已接入 `IgnoreRules` 过滤 `.zcodeignore`） | 🆕 |
| Shell 命令执行与进程组清理 | `tool/handlers/bash.ts` | `crates/pi-agent-core/src/tools/bash.rs`（独立进程组与取消清理） | ✅ |
| 结构化任务清单工具 `todo` | `tool/handlers/todo.ts` | `crates/pi-agent-core/src/tools/todo.rs`（`TodoTool`，支持 `read` / `write` 与状态/优先级校验） | 🆕 |
| Office 表格/Docx/Slides 与科学计算 | 外部插件/Runtime | `crates/pi-agent-core/src/tools/office.rs`、`calc.rs`（纯 Rust 内置） | ✅ |
| 内置 WebFetch / WebSearch / Node REPL / CUA | `tool/handlers/webfetch.ts`、`websearch.ts`、`node-repl.ts` | 暂无内置浏览器/Node REPL/CUA 工具（可通过 `bash` 或外部工具执行） | 🟡 |

### 3. 斜杠命令与输入区交互（Composer）

| 功能项 | ZCode 3.16.2 参考实现 | Codex Native 现状 | 状态 |
| --- | --- | --- | --- |
| 斜杠命令体系 | `packages/shared/src/zcode-slash-command-help.ts` | `crates/pi-desktop/src/workbench/slash_commands.rs`（`/help`、`/compact`、`/goal`、`/new`、`/fork`、`/mode`、`/model`、`/review`、`/settings`、`/init`、`/rewind` 及别名） | 🆕 |
| 模糊匹配与输入区命令补全浮层 | `packages/ui/src/lib/slashCommands.ts` | `slash_commands.rs`（前缀→子串→子序列评分排序）+ `workbench.rs` 输入 `/` 实时弹出候选卡片 | 🆕 |
| Composer 策略切换器（`composer-approval`） | `ConversationComposer` 模式选择器 | `workbench.rs` 已接通 `CodexStrict` / `PiBalanced` / `PiUnrestricted` 下拉切换并持久化 | 🆕 |
| `+` 更多操作菜单、模型切换、本地语音输入、队列 | `ConversationComposer`、`ConversationQueuePanel.tsx` | `workbench.rs`（补充压缩/分叉入口）、`voice_input.rs`（Whisper 离线转写）、`panels/queue.rs` | ✅ |
| `@` 文件/成员提及补全（Lexical） | `packages/ui/src/mentions/` | GPUI 原生 `Textarea` 尚无 `@` 提及弹窗 | 🟡 |

### 4. 会话、项目与侧栏任务管理

| 功能项 | ZCode 3.16.2 参考实现 | Codex Native 现状 | 状态 |
| --- | --- | --- | --- |
| 侧栏前进 / 后退导航历史 | `sidebar-nav-back` / `sidebar-nav-forward` | `crates/pi-desktop/src/interactions.rs`（`nav_back_stack` / `nav_forward_stack` 与 `navigate_back` / `navigate_forward`）与 `workbench.rs` 接通 | 🆕 |
| 任务筛选下拉（全部/有变更/含目标/出错） | `TaskList` 筛选器 | `workbench.rs`（`TaskFilter` + `filter-tasks` 下拉菜单与实时列表过滤） | 🆕 |
| 会话分叉（Fork）与删除（Delete） | 会话列表上下文菜单 + `/fork` | `interactions.rs`（`fork_conversation` / `delete_conversation`）+ 侧栏行 `Ellipsis` 操作菜单 | 🆕 |
| 工作区/项目切换与多项目隔离存储 | `project-workspace-navigation` | `crates/pi-desktop/src/projects.rs`、`workbench.rs` 侧栏项目按钮接通目录选择器 | 🆕 |
| 实时工作流卡片与运行侧栏（Run Pane） | `ConversationWorkflowDigests.tsx` | `crates/pi-desktop/src/workflow_view.rs`、`workflow_timeline.rs`、`workflow_pane.rs` | ✅ |

### 5. 文件变更摘要、Diff 审查与 Turn Rewind

| 功能项 | ZCode 3.16.2 参考实现 | Codex Native 现状 | 状态 |
| --- | --- | --- | --- |
| 轮次级改前文件基线快照 | `apps/zcode-cli` checkpoint / rewind | `crates/pi-agent-core/src/rewind.rs`（`capture_file_baseline`，2 MiB 上限与 UTF-8/符号链接安全检查） | 🆕 |
| 真实行级 `+additions / -deletions` 统计 | `ConversationFileSummaryPanel.tsx` | `rewind.rs`（`compute_line_diff_counts` LCS 计算）+ `execution.rs` 工具完成时写入 `TaskState.file_changes` | 🆕 |
| 一键撤销轮次修改（Turn Rewind） | `ConversationFileRewindDialog.tsx` | `rewind.rs`（`rewind_turn`，带外部修改冲突检测）+ `execution.rs::rewind_turn_files` + `file_summary/buttons.rs` 启用按钮 | 🆕 |
| Git Diff 审查面板（Unstaged/Staged/Untracked） | Review side pane | `crates/pi-desktop/src/review.rs`、`panels.rs` | ✅ |

### 6. 技能、子代理配置与 `.agents Protocol`

| 功能项 | ZCode 3.16.2 参考实现 | Codex Native 现状 | 状态 |
| --- | --- | --- | --- |
| 内置高阶技能与详情/插入 | 内置技能集 | `crates/pi-agent-core/src/skills/mod.rs`（11 项 Office/科学/财务/单位/日期/Generative UI 技能） | ✅ |
| 工作区/用户级 `SKILL.md` 自动发现 | `.agents/skills/*/SKILL.md`、`.zcode/skills/*/SKILL.md` | `workspace_context.rs::discover_skills` + `SkillRegistry::with_workspace_skills` | 🆕 |
| ZCode 子代理 Markdown Frontmatter 解析与发现 | `packages/shared/src/subagent-profile-parser.ts` | `workspace_context.rs::parse_subagent_profile` / `discover_subagent_profiles`（强制剥离项目级 `permissionMode` 提权） | 🆕 |
| 并行只读子代理委派（支持 `profile`） | `apps/zcode-cli/packages/core/src/subagent/` | `crates/pi-agent-core/src/delegation.rs`（支持按 `profile` 注入 prompt、裁剪只读工具与迭代上限） | 🆕 |

### 7. 设置、认证与配置同步

| 功能项 | ZCode 3.16.2 参考实现 | Codex Native 现状 | 状态 |
| --- | --- | --- | --- |
| 常规与外观设置（语言、主题、字号、减少动效） | `General` / `Appearance` | `crates/pi-desktop/src/settings.rs`（新增工作区 `AGENTS.md` / `.zcodeignore` 状态展示） | 🆕 |
| 模型服务与 OAuth 登录（API Key / ChatGPT / DeepSeek / ZCode / Pi） | `ModelProviderSection.tsx`、`oauth` | `crates/pi-agent-core/src/auth.rs`、`settings.rs` | ✅ |
| 配置导入/导出/加密备份与深链（`.acfg` / `agentconfig://`） | — | `crates/pi-agent-core/src/agent_config.rs`、`settings/agentconfig.rs`、`agentconfig_sync.rs` | ✅ |
| 子代理设置页展示已发现配置 | `SubagentsSection.tsx` | `settings.rs::subagents_settings` 展示本地已发现的子代理配置列表与解析诊断 | 🆕 |
| 快捷键设置与实时搜索过滤 | `ShortcutSettingsSection.tsx`、`useShortcutKeySearch.ts` | `settings.rs::shortcut_settings` 新增 `shortcut_search_input` 实时过滤名称与按键 | 🆕 |
| 本地用量统计 & 定时自动化任务 | `UsageStatsSection.tsx`、`AutomationsSection.tsx` | `settings.rs::activity_settings`、`workbench.rs` 自动化面板 | ✅ |

### 8. 桌面壳层与明确不引入的边界

| 功能项 | ZCode 3.16.2 参考实现 | Codex Native 决定 | 状态 |
| --- | --- | --- | --- |
| 渲染内核 | Electron + React 19 + WebView | 纯 Rust + GPUI 原生渲染（120 FPS，无浏览器内核开销） | ✅ |
| 侧栏底部入口 | 登录账号 / 手机远控开关 | 接通为本地模型服务登录（`Providers`）与配置同步分享（`AgentConfig`）入口 | 🆕 |
| 官方插件市场 CDN / 内嵌浏览器 / CUA / 手机远控中继 / SSH 远端主机 | `PluginStorePage.tsx`、`EmbeddedBrowserPane.tsx`、`web-remote-relay`、`packages/server/src/remote/` | 属于云端基础设施或 Electron/WebView 专属能力，按纯本地原生架构边界有意不引入 | ⛔ |

---

## 三、验证记录

在当前工作区以离线锁定模式完成全量格式、静态检查与测试验证（未修改 `Cargo.toml` / `Cargo.lock`）：

- `cargo fmt --all -- --check`：通过（exit 0）
- `cargo clippy --offline --locked --workspace --all-targets -- -D warnings`：通过（exit 0，零警告）
- `git diff --check`：通过（无空白字符或冲突标记问题）
- `cargo test --offline --locked --workspace --all-targets`：全部通过（共 **457 个用例**，0 failed / 0 ignored / 0 filtered）：
  - `pi-agent-core` 单元测试：**58 passed**
  - `pi-agent-core` 集成测试：`delegation_contract`（6）、`live_probe_contract`（6）、`review_regressions`（5）、`streaming_contract`（11）、`tool_checkpoints`（7）、`tool_data_integrity`（14）、`tools_test`（4）、`workspace_boundaries`（5）
  - `pi-desktop` 单元测试：**341 passed**
