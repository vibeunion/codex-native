#!/bin/sh
# Mimosa Pre-Write Guard (PreToolUse: write_file | edit_file | apply_patch)
# Blocks writes to critical git/SSH/credential paths and rejects high-confidence plaintext secrets.
set -eu

PAYLOAD="$(cat)"

# 1. Sensitive target paths (.git/hooks, .git/config, .ssh/, private key extensions, auth configs)
if printf '%s' "$PAYLOAD" | grep -Eq '"path"[[:space:]]*:[[:space:]]*"[^"]*(\.git/hooks/|\.git/config|(^|/)\.ssh/|(^|/)id_(rsa|ed25519|ecdsa)|\.pem"|\.p12"|\.pfx"|(^|/)\.(npmrc|pypirc|netrc)")' \
  || printf '%s' "$PAYLOAD" | grep -Eq '\*\*\* (Add|Update|Delete) File: ([^[:space:]]*/)?(\.git/hooks/|\.git/config|\.ssh/|id_(rsa|ed25519|ecdsa)|\.(npmrc|pypirc|netrc))'; then
  printf '%s\n' '{"decision":"block","reason":"[Mimosa 写前护栏] 拦截对敏感凭据或 Git Hook 路径 (.git/hooks, .git/config, .ssh, 私钥/令牌配置) 的自动写入，请改由人工确认后操作。"}'
  exit 0
fi

# 2. High-confidence hardcoded secrets inside written content/patches
if printf '%s' "$PAYLOAD" | grep -Eq -- '-----BEGIN (RSA |EC |OPENSSH |DSA |PRIVATE )?PRIVATE KEY-----|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{50,}|sk-ant-[A-Za-z0-9_-]{24,}|xox[baprs]-[A-Za-z0-9-]{24,}'; then
  printf '%s\n' '{"decision":"block","reason":"[Mimosa 写前护栏] 检测到疑似硬编码私钥或高置信度 API 凭据 (PEM/AWS AKIA/GitHub PAT/Anthropic/Slack Token)，请改用环境变量或系统钥匙串注入。"}'
  exit 0
fi

printf '%s\n' '{"decision":"allow"}'
