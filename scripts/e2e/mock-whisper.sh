#!/bin/sh
set -eu

OUT_PREFIX=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --output-file|-of)
      shift
      OUT_PREFIX="${1:-}"
      ;;
  esac
  shift || true
done

TEXT="请检查当前工作区健康状态并汇报盲中继加密连接情况"
if [ -n "$OUT_PREFIX" ]; then
  printf "%s\n" "$TEXT" > "${OUT_PREFIX}.txt"
fi
printf "%s\n" "$TEXT"
