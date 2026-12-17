---
name: Mimosa 本地安全审计与提交门禁
description: 执行写前敏感路径检查、高置信度密钥扫描、Crate 边界门禁验证与 Git 提交前安全体检。
---

# Mimosa Security Guard & Pre-Commit Audit SOP

本技能配合 `mimosa-security-guard` 可选安全插件包工作，在不影响 `cnx-sandbox` / `cnx-sandboxd` 操作系统与容器硬隔离的前提下，为本地研发工作流提供软护栏：

## 1. 三道自动化软护栏
1. **写前护栏 (`PreToolUse`: `write_file|edit_file|apply_patch`)**：
   - 自动阻断对 `.git/hooks/*`、`.git/config`、`~/.ssh/*`、`*.pem`、`*.p12`、`.npmrc`、`.pypirc` 等高危路径的自动覆写。
   - 自动阻断包含 PEM 私钥块、AWS `AKIA*`、GitHub PAT (`ghp_*` / `github_pat_*`)、Anthropic `sk-ant-*`、Slack `xox*-*` 等明文凭据的写入。
2. **提示词脱敏告警 (`UserPromptSubmit`)**：
   - 当输入意外携带高置信度密钥时，自动向模型注入“禁止回显或落盘明文密钥，改用环境变量”的安全约束。
3. **Git 提交与强推门禁 (`PreToolUse`: `bash`)**：
   - 拦截 `git commit --no-verify` / `-n` 等绕过 Hook 的行为。
   - 拦截针对 `main` / `master` 分支的 `git push --force` / `-f`。
   - 在 `git commit` 执行前自动扫描 `git diff --cached` 新增行中的明文密钥。

## 2. 手动安全与架构体检清单
当用户要求做“合入前安全审计”或“Mimosa 体检”时，依次执行并输出结构化报告：
1. **暂存区与工作区敏感信息排查**：检查 `git status --short` 与 `git diff` 是否混入 `.env*`、临时令牌或调试密钥。
2. **架构分层与 Zero-WebView 门禁**：若仓库包含 `scripts/check-architecture.mjs` 或 `architecture-policy.toml`，运行 `node scripts/check-architecture.mjs` 确认无 L0 反向依赖、UI 越层调用或 WebView 依赖混入。
3. **MCP 配置严格性核验**：确认 `.mcp.json` 与 `.codex/config.toml` 中不存在拼写错误字段或明文硬编码 `Authorization` 头（推荐使用 `bearer_token_env_var`）。
