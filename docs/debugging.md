# 性能调试与诊断信息

## 性能调试浮层 (Performance HUD)

在 **设置 → 常规与外观 → 外观与主题** 中开启「性能调试浮层」，或使用命令面板搜索
`Performance HUD` / `性能调试浮层`。

HUD 固定在窗口左下角，实时显示：

- `FRAME`：GPUI `Window::draw` 的典型帧耗时（毫秒）
- `P95`：长尾帧耗时
- `DROP %`：掉帧比例
- `GPU / CPU / MEM`：当前进程资源占用

也可通过环境变量临时开启，无需进入设置：

```bash
CODEX_NATIVE_PERF_HUD=1 codex-native
# 或总调试开关：同时开启 HUD 与 debug 级别日志
CODEX_NATIVE_DEBUG=1 codex-native
```

环境变量优先级高于设置项；支持 `1/true/yes/on` 与 `0/false/no/off`。

## 获取调试信息

三种方式获取脱敏报告（应用版本、构建特性、渲染后端、窗口/显示器刷新率、
环境诊断、最近 80 行日志，敏感路径与 token 会自动脱敏）：

1. 命令面板 → `复制调试信息` / `Copy Debug Info`
2. 设置 → 外观与主题 → `复制调试信息`
3. 命令行：

```bash
codex-native --debug-info
# 别名：codex-native --diagnostics
```

## 日志文件

启动日志同时输出到 stderr 和轮转日志文件：

```text
# 默认托管数据目录（可通过 APP_STATE_DIR / CODEX_NATIVE_STATE_DIR 覆盖）
~/.local/share/codex-native/logs/codex-native.log
```

Windows 下对应 `%USERPROFILE%\.local\share\codex-native\logs\codex-native.log`。
日志超过 5 MB 时启动自动轮转为 `codex-native.log.old`。Windows GUI 子系统没有
可见 stderr，排查显卡选择（`Using GPU: ...`）或驱动错误时应优先读取该文件。
