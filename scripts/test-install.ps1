[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$ExePath
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    throw "Executable does not exist: $ExePath"
}

$file = Get-Item -LiteralPath $ExePath
if ($file.Length -le 0) {
    throw "Executable is empty: $ExePath"
}

# 1. Validate installer status entrypoint
$proc = Start-Process -FilePath $file.FullName -ArgumentList "--install-status" -Wait -PassThru -NoNewWindow
if ($proc.ExitCode -ne 0) {
    throw "Installer status command failed with exit code $($proc.ExitCode)"
}

$smokeRoot = Join-Path $env:TEMP ("cnx-win-smoke-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $smokeRoot -Force | Out-Null

function Clear-CnxSandboxEnv {
    foreach ($name in @(
        "CNX_BRUSH_SHELL_CMD",
        "CNX_BRUSH_SHELL_CWD",
        "CNX_WIN_SANDBOX_CMD",
        "CNX_WIN_SANDBOX_CWD",
        "CNX_WIN_SANDBOX_MODE",
        "CNX_WIN_SANDBOX_ALLOW_NET",
        "CNX_WIN_SANDBOX_PROXY_PORT",
        "CNX_WIN_SANDBOX_WRITABLE_ROOTS",
        "CNX_WIN_SANDBOX_DIRECT_PROG",
        "CNX_WIN_SANDBOX_DIRECT_ARGS_JSON"
    )) {
        [Environment]::SetEnvironmentVariable($name, $null, "Process")
    }
}

try {
    # 2. Validate embedded pure-Rust `brush` Bash helper (`--cnx-internal-brush-shell`):
    #    set -euo pipefail, $(...), heredocs, UTF-8 Chinese strings, built-in `grep`, and exit codes.
    Clear-CnxSandboxEnv
    $brushOut = Join-Path $smokeRoot "brush.out"
    $brushErr = Join-Path $smokeRoot "brush.err"
    $env:CNX_BRUSH_SHELL_CWD = $smokeRoot
    $env:CNX_BRUSH_SHELL_CMD = @'
set -euo pipefail
msg=$(printf '%s' '你好_brush_smoke')
cat << 'EOF' | grep -in 'target'
ignore_line
TARGET_HIT_OK
EOF
echo "MSG=$msg"
'@
    $brushProc = Start-Process -FilePath $file.FullName -ArgumentList "--cnx-internal-brush-shell" `
        -RedirectStandardOutput $brushOut -RedirectStandardError $brushErr -Wait -PassThru -NoNewWindow
    if ($brushProc.ExitCode -ne 0) {
        $errBody = if (Test-Path $brushErr) { Get-Content -LiteralPath $brushErr -Raw } else { "" }
        throw "Embedded brush helper failed with exit code $($brushProc.ExitCode): $errBody"
    }
    $brushStdout = [System.IO.File]::ReadAllText($brushOut, [System.Text.Encoding]::UTF8)
    if ($brushStdout -notmatch "2:TARGET_HIT_OK" -or $brushStdout -notmatch "MSG=你好_brush_smoke") {
        throw "Unexpected embedded brush stdout: $brushStdout"
    }

    # Verify non-zero exit code propagation
    $env:CNX_BRUSH_SHELL_CMD = "exit 19"
    $failProc = Start-Process -FilePath $file.FullName -ArgumentList "--cnx-internal-brush-shell" `
        -Wait -PassThru -NoNewWindow
    if ($failProc.ExitCode -ne 19) {
        throw "Expected brush exit code 19, got $($failProc.ExitCode)"
    }

    # 3. Validate Windows Restricted-Process Sandbox (`--cnx-internal-win-sandbox`) with embedded `brush`
    Clear-CnxSandboxEnv
    $sbOut = Join-Path $smokeRoot "sandbox_ww.out"
    $sbErr = Join-Path $smokeRoot "sandbox_ww.err"
    $env:CNX_WIN_SANDBOX_CWD = $smokeRoot
    $env:CNX_WIN_SANDBOX_MODE = "workspace_write"
    $env:CNX_WIN_SANDBOX_ALLOW_NET = "0"
    $env:CNX_WIN_SANDBOX_CMD = 'printf "%s" "sandbox_ww_ok" > ww_probe.txt && cat ww_probe.txt'
    $sbProc = Start-Process -FilePath $file.FullName -ArgumentList "--cnx-internal-win-sandbox" `
        -RedirectStandardOutput $sbOut -RedirectStandardError $sbErr -Wait -PassThru -NoNewWindow
    if ($sbProc.ExitCode -ne 0) {
        $errBody = if (Test-Path $sbErr) { Get-Content -LiteralPath $sbErr -Raw } else { "" }
        throw "Windows sandbox workspace_write failed with exit code $($sbProc.ExitCode): $errBody"
    }
    $probeFile = Join-Path $smokeRoot "ww_probe.txt"
    if (-not (Test-Path -LiteralPath $probeFile -PathType Leaf)) {
        throw "Expected workspace_write sandbox to create ww_probe.txt"
    }

    # 4. Validate Windows Restricted-Process Sandbox Direct `argv` (`CNX_WIN_SANDBOX_DIRECT_PROG`)
    Clear-CnxSandboxEnv
    $directOut = Join-Path $smokeRoot "sandbox_direct.out"
    $directErr = Join-Path $smokeRoot "sandbox_direct.err"
    $env:CNX_WIN_SANDBOX_CWD = $smokeRoot
    $env:CNX_WIN_SANDBOX_MODE = "workspace_write"
    $env:CNX_WIN_SANDBOX_ALLOW_NET = "0"
    $env:CNX_WIN_SANDBOX_DIRECT_PROG = "cmd.exe"
    $env:CNX_WIN_SANDBOX_DIRECT_ARGS_JSON = '["/d","/c","echo","direct_argv_smoke_ok"]'
    $directProc = Start-Process -FilePath $file.FullName -ArgumentList "--cnx-internal-win-sandbox" `
        -RedirectStandardOutput $directOut -RedirectStandardError $directErr -Wait -PassThru -NoNewWindow
    if ($directProc.ExitCode -ne 0) {
        $errBody = if (Test-Path $directErr) { Get-Content -LiteralPath $directErr -Raw } else { "" }
        throw "Windows sandbox Direct argv failed with exit code $($directProc.ExitCode): $errBody"
    }
    $directStdout = [System.IO.File]::ReadAllText($directOut, [System.Text.Encoding]::UTF8)
    if ($directStdout -notmatch "direct_argv_smoke_ok") {
        throw "Unexpected Windows sandbox Direct argv stdout: $directStdout"
    }

    # 5. Validate Low-Integrity `read_only` mode inside Windows Restricted-Process Sandbox
    Clear-CnxSandboxEnv
    $roOut = Join-Path $smokeRoot "sandbox_ro.out"
    $roErr = Join-Path $smokeRoot "sandbox_ro.err"
    $env:CNX_WIN_SANDBOX_CWD = $smokeRoot
    $env:CNX_WIN_SANDBOX_MODE = "read_only"
    $env:CNX_WIN_SANDBOX_ALLOW_NET = "0"
    $env:CNX_WIN_SANDBOX_CMD = 'cat ww_probe.txt'
    $roProc = Start-Process -FilePath $file.FullName -ArgumentList "--cnx-internal-win-sandbox" `
        -RedirectStandardOutput $roOut -RedirectStandardError $roErr -Wait -PassThru -NoNewWindow
    if ($roProc.ExitCode -ne 0) {
        $errBody = if (Test-Path $roErr) { Get-Content -LiteralPath $roErr -Raw } else { "" }
        throw "Windows sandbox read_only read failed with exit code $($roProc.ExitCode): $errBody"
    }
    $roStdout = [System.IO.File]::ReadAllText($roOut, [System.Text.Encoding]::UTF8)
    if ($roStdout -notmatch "sandbox_ww_ok") {
        throw "Unexpected read_only sandbox stdout: $roStdout"
    }
} finally {
    Clear-CnxSandboxEnv
    if (Test-Path -LiteralPath $smokeRoot) {
        Remove-Item -LiteralPath $smokeRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host "Windows executable, embedded brush shell, Direct argv spawner, and Win32 sandbox validated: $($file.FullName)"
