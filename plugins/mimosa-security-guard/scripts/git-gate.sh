#!/bin/sh
# Mimosa Git Safety Gate (PreToolUse: bash)
# Blocks git hook bypass (--no-verify), force-pushes to main/master, and staged secrets on git commit.
set -eu

PAYLOAD="$(cat)"

# Only inspect commands invoking git
if ! printf '%s' "$PAYLOAD" | grep -Eq '(^|[^A-Za-z0-9_-])git[[:space:]]+'; then
  printf '%s\n' '{"decision":"allow"}'
  exit 0
fi

# 1. Forbid bypassing Git hooks (--no-verify / commit -n)
if printf '%s' "$PAYLOAD" | grep -Eq 'git[[:space:]]+(commit|push|merge)[^"]*--no-verify|git[[:space:]]+commit([[:space:]]+-[A-Za-z]*n[A-Za-z]*|[[:space:]]+-n([[:space:]]|"))'; then
  printf '%s\n' '{"decision":"block","reason":"[Mimosa Git 门禁] 禁止通过 --no-verify / -n 绕过本地 Git Hooks 校验。"}'
  exit 0
fi

# 2. Forbid force-pushing to protected main/master branches
if printf '%s' "$PAYLOAD" | grep -Eq 'git[[:space:]]+push[^"]*(--force|-f)([^A-Za-z-]|$)' \
  && printf '%s' "$PAYLOAD" | grep -Eq 'git[[:space:]]+push[^"]*([[:space:]]|:)(main|master)([[:space:]"]|$)'; then
  printf '%s\n' '{"decision":"block","reason":"[Mimosa Git 门禁] 拦截对受保护分支 (main/master) 的 --force 强推操作。"}'
  exit 0
fi

# 3. Pre-commit staged secret scan when `git commit` is invoked
if printf '%s' "$PAYLOAD" | grep -Eq 'git[[:space:]]+commit([[:space:]"]|$)'; then
  if command -v git >/dev/null 2>&1 && git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    STAGED_ADDED="$(git diff --cached -U0 2>/dev/null | grep -E '^\+[^+]' || true)"
    if [ -n "$STAGED_ADDED" ] && printf '%s' "$STAGED_ADDED" | grep -Eq -- '-----BEGIN (RSA |EC |OPENSSH |DSA |PRIVATE )?PRIVATE KEY-----|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{50,}|sk-ant-[A-Za-z0-9_-]{24,}|xox[baprs]-[A-Za-z0-9-]{24,}'; then
      printf '%s\n' '{"decision":"block","reason":"[Mimosa Git 门禁] 暂存区 (git diff --cached) 检出疑似明文私钥或 API Token，已阻断提交；请脱敏后重试。"}'
      exit 0
    fi
  fi
fi

printf '%s\n' '{"decision":"allow"}'
