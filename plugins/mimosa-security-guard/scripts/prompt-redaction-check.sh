#!/bin/sh
# Mimosa Outbound Prompt Redaction Check (UserPromptSubmit)
# Emits a non-blocking warning & system reminder if raw PEM keys or live PAT tokens appear in prompt text.
set -eu

PAYLOAD="$(cat)"

if printf '%s' "$PAYLOAD" | grep -Eq -- '-----BEGIN (RSA |EC |OPENSSH |DSA |PRIVATE )?PRIVATE KEY-----|AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{50,}|sk-ant-[A-Za-z0-9_-]{24,}'; then
  printf '%s\n' '{"decision":"allow","systemMessage":"[Mimosa 脱敏提醒] 检测到输入中包含疑似私钥或高敏感 Token，建议开启 DLP 出站脱敏并避免将明文凭据写入代码库。","additionalContext":"Security reminder from Mimosa Guard: Do NOT echo, persist, or hardcode any raw secret/token from the user prompt into files or command arguments; reference environment variables instead."}'
  exit 0
fi

exit 0
