<#
.SYNOPSIS
    Native desktop AI coding assistant Windows One-Click Installer
.DESCRIPTION
    Installs the configured application into %LOCALAPPDATA%\Programs, creates Desktop and Start Menu shortcuts,
    configures user PATH, and registers the uninstaller into Windows Add/Remove Programs.
    No Administrator (UAC) permissions required!
.EXAMPLE
    irm https://raw.githubusercontent.com/vibeunion/codex-native/main/scripts/install.ps1 | iex
.EXAMPLE
    irm https://gh-proxy.com/https://raw.githubusercontent.com/vibeunion/codex-native/main/scripts/install.ps1 | iex
    # Or pass -GhProxy explicitly:
    .\install.ps1 -GhProxy https://gh-proxy.com/
#>

[CmdletBinding()]
param(
    [string]$Version = "latest",
    [string]$GhProxy = "",
    [switch]$NoMirrorFallback = $false,
    [switch]$NoDesktopShortcut = $false,
    [switch]$NoStartMenuShortcut = $false,
    [switch]$NoPath = $false,
    [switch]$NoLaunch = $false,
    [switch]$NoCoreutils = $false,
    [switch]$NoCodexHarness = $false,
    [switch]$RegisterAgentConfig = $false,
    [string]$LocalExePath = ""
)

$ErrorActionPreference = "Stop"
$DefaultGhProxies = @("https://gh-proxy.com/", "https://ghfast.top/", "https://ghproxy.net/")
$EnableMirrorFallback = -not $NoMirrorFallback

function Get-GitHubCandidateUrls {
    param(
        [Parameter(Mandatory = $true)][string]$RawUrl,
        [string]$CustomGhProxy = "",
        [bool]$UseBuiltinFallback = $true
    )
    $trimmed = $RawUrl.Trim()
    $isGitHub = $trimmed -match '^https?://(?:github\.com|raw\.githubusercontent\.com)/'
    if (-not $isGitHub) {
        return @($trimmed)
    }
    $list = New-Object System.Collections.Generic.List[string]
    $addUnique = {
        param([string]$u)
        if (-not [string]::IsNullOrWhiteSpace($u) -and -not $list.Contains($u)) {
            $list.Add($u)
        }
    }
    if (-not [string]::IsNullOrWhiteSpace($CustomGhProxy)) {
        $p = $CustomGhProxy.Trim().TrimEnd('/')
        & $addUnique "$p/$trimmed"
    }
    & $addUnique $trimmed
    if ($UseBuiltinFallback) {
        foreach ($mirror in $DefaultGhProxies) {
            $m = $mirror.Trim().TrimEnd('/')
            & $addUnique "$m/$trimmed"
        }
    }
    return $list.ToArray()
}

function Test-FileLooksLikeHtml {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $false }
    $bytes = New-Object byte[] 64
    $fs = [System.IO.File]::OpenRead($Path)
    try {
        $read = $fs.Read($bytes, 0, $bytes.Length)
    } finally {
        $fs.Dispose()
    }
    if ($read -le 0) { return $false }
    $head = [System.Text.Encoding]::UTF8.GetString($bytes, 0, $read).TrimStart().ToLowerInvariant()
    return $head.StartsWith("<!doctype html") -or $head.StartsWith("<html")
}

function Invoke-DownloadWithFallback {
    param(
        [Parameter(Mandatory = $true)][string]$RawUrl,
        [Parameter(Mandatory = $true)][string]$OutFile,
        [string]$CustomGhProxy = "",
        [bool]$UseBuiltinFallback = $true,
        [string]$ExpectedSha256 = "",
        [switch]$RejectHtml = $false
    )
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $candidates = Get-GitHubCandidateUrls -RawUrl $RawUrl -CustomGhProxy $CustomGhProxy -UseBuiltinFallback $UseBuiltinFallback
    $errors = New-Object System.Collections.Generic.List[string]
    foreach ($url in $candidates) {
        try {
            if (Test-Path -LiteralPath $OutFile) { Remove-Item -LiteralPath $OutFile -Force }
            Invoke-WebRequest -Uri $url -OutFile $OutFile -UseBasicParsing -TimeoutSec 120
            if (-not (Test-Path -LiteralPath $OutFile -PathType Leaf) -or (Get-Item -LiteralPath $OutFile).Length -le 0) {
                throw "下载文件为空"
            }
            if ($RejectHtml -and (Test-FileLooksLikeHtml -Path $OutFile)) {
                throw "镜像返回了 HTML 错误页"
            }
            if (-not [string]::IsNullOrWhiteSpace($ExpectedSha256)) {
                $actual = (Get-FileHash -LiteralPath $OutFile -Algorithm SHA256).Hash.ToLowerInvariant()
                if ($actual -ne $ExpectedSha256.ToLowerInvariant()) {
                    throw "SHA256 校验失败 ($actual != $ExpectedSha256)"
                }
            }
            return $url
        } catch {
            if (Test-Path -LiteralPath $OutFile) { Remove-Item -LiteralPath $OutFile -Force }
            $errors.Add("${url}: $_")
        }
    }
    throw "所有下载节点均失败 ($($candidates.Count)): $($errors -join ' | ')"
}

function Resolve-LatestReleaseTag {
    param(
        [Parameter(Mandatory = $true)][string]$Repo,
        [string]$CustomGhProxy = "",
        [bool]$UseBuiltinFallback = $true
    )
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

    # 1. Static latest.json manifest (works through gh-proxy without api.github.com)
    $manifestUrls = @(
        "https://github.com/$Repo/releases/latest/download/latest.json",
        "https://raw.githubusercontent.com/$Repo/main/latest.json"
    )
    foreach ($rawManifest in $manifestUrls) {
        foreach ($url in (Get-GitHubCandidateUrls -RawUrl $rawManifest -CustomGhProxy $CustomGhProxy -UseBuiltinFallback $UseBuiltinFallback)) {
            try {
                $manifest = Invoke-RestMethod -Uri $url -TimeoutSec 10
                if ($manifest -and $manifest.tag_name) {
                    return [string]$manifest.tag_name
                }
            } catch {
                continue
            }
        }
    }

    # 2. Direct GitHub Releases API (short timeout)
    try {
        $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -TimeoutSec 10
        if ($release -and $release.tag_name) {
            return [string]$release.tag_name
        }
    } catch { }

    # 3. HTTP redirect / HTML fallback via releases/latest
    $latestPage = "https://github.com/$Repo/releases/latest"
    foreach ($url in (Get-GitHubCandidateUrls -RawUrl $latestPage -CustomGhProxy $CustomGhProxy -UseBuiltinFallback $UseBuiltinFallback)) {
        try {
            $req = [System.Net.HttpWebRequest]::Create($url)
            $req.AllowAutoRedirect = $false
            $req.Timeout = 10000
            $req.UserAgent = "codex-native-installer"
            $resp = $req.GetResponse()
            try {
                $loc = $resp.Headers["Location"]
                if ($loc -and $loc -match '/releases/tag/(v?[0-9]+\.[0-9]+\.[0-9]+[^/?#]*)') {
                    return $Matches[1]
                }
                $sr = New-Object System.IO.StreamReader($resp.GetResponseStream())
                try {
                    $html = $sr.ReadToEnd()
                    if ($html -match '/releases/tag/(v?[0-9]+\.[0-9]+\.[0-9]+[^/?#"''<>\s]*)') {
                        return $Matches[1]
                    }
                } finally {
                    $sr.Dispose()
                }
            } finally {
                $resp.Dispose()
            }
        } catch [System.Net.WebException] {
            $errResp = $_.Exception.Response
            if ($errResp) {
                try {
                    $loc = $errResp.Headers["Location"]
                    if ($loc -and $loc -match '/releases/tag/(v?[0-9]+\.[0-9]+\.[0-9]+[^/?#]*)') {
                        return $Matches[1]
                    }
                } finally {
                    $errResp.Dispose()
                }
            }
        } catch {
            continue
        }
    }
    throw "无法解析最新版本 Tag（请检查网络或指定 -Version vX.Y.Z / -GhProxy https://gh-proxy.com/）"
}
$AppName = if ([string]::IsNullOrWhiteSpace($env:APP_BRAND_NAME)) { "Codex Native" } else { $env:APP_BRAND_NAME.Trim() }
$AppTagline = if ($AppName -match '(?i)native') { "AI Coding Assistant" } else { "Native AI Coding Assistant" }
$AppSubtitle = "$AppName $AppTagline"

Write-Host ""
Write-Host "========================================================" -ForegroundColor Cyan
Write-Host "      $AppSubtitle - Windows 安装     " -ForegroundColor Cyan
Write-Host "========================================================" -ForegroundColor Cyan
Write-Host ""

# 1. Determine Target Installation Path
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\$AppName"
function ConvertTo-OemSlug([string]$Value) {
    $slug = ($Value.ToLowerInvariant() -creplace '[^a-z0-9]+', '-').Trim('-')
    if (-not $slug) { return "codex-native" }
    return $slug
}
$AppSlug = ConvertTo-OemSlug $env:APP_SLUG
$AppExeName = if ([string]::IsNullOrWhiteSpace($env:APP_EXE_NAME)) { $AppSlug } else { ConvertTo-OemSlug $env:APP_EXE_NAME }
$AppExeFileName = "$AppExeName.exe"
$TargetExe = Join-Path $InstallDir $AppExeFileName
$CodexHarnessArchiveName = "codex-harness.zst"
$SkipCodexHarness = $NoCodexHarness -or ($env:CODEX_NATIVE_PACKAGE_VARIANT -eq "cnx-only") -or ($env:CODEX_NATIVE_CNX_ONLY -eq "1")
$WhisperModelName = "ggml-base-q5_1.bin"
$WhisperModelSha256 = "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898"
$TargetModelDir = Join-Path $InstallDir "models"
$TargetModel = Join-Path $TargetModelDir $WhisperModelName
$CoreutilsVersion = "2026.9.3"
$CoreutilsExeSha256 = "ce0b117da06f8df2c221b2ab1a8a06f0c8ef5002ffab84912b8e2dcbe3263f8a"
$CoreutilsZipUrl = "https://github.com/microsoft/coreutils/releases/download/v2026.9.3/coreutils-2026.9.3-x64.zip"
$CoreutilsZipSha256 = "e01a35c1856991e313564f02b540c6079274f0ecb3be22de764edd5341eabfaa"
$TargetCoreutilsDir = Join-Path $InstallDir "coreutils"
$TargetCoreutilsExe = Join-Path $TargetCoreutilsDir "coreutils.exe"
$TargetCoreutilsBinDir = Join-Path $TargetCoreutilsDir "bin"

Write-Host ">> 目标安装目录: $InstallDir" -ForegroundColor Gray

# 2. Prepare Source Binary
if (-not [string]::IsNullOrWhiteSpace($LocalExePath) -and -not (Test-Path -LiteralPath $LocalExePath -PathType Leaf)) {
    throw "Local executable does not exist: $LocalExePath"
}
$TempZip = $null
$TempChecksums = $null
$TempExtractDir = $null
$SourceModel = $null
$ReleaseBaseUrl = $null
$TempCoreutilsExe = $null
$TempCoreutilsChecksum = $null
$TempCoreutilsZip = $null
$TempCoreutilsExtract = $null
$SourceCoreutilsExe = $null
$SourceCoreutilsDir = $null
$CoreutilsInstalledBySelf = $false
$SystemCoreutilsInstalled = $false
try {
if (-not [string]::IsNullOrWhiteSpace($LocalExePath)) {
    $SourceExe = (Resolve-Path $LocalExePath).Path
    Write-Host ">> 使用本地预编译文件: $SourceExe" -ForegroundColor Green
} elseif (![string]::IsNullOrEmpty($PSScriptRoot) -and (Test-Path (Join-Path $PSScriptRoot "..\target\release\codex-native.exe"))) {
    $SourceExe = (Resolve-Path (Join-Path $PSScriptRoot "..\target\release\codex-native.exe")).Path
    Write-Host ">> 使用工作区构建文件: $SourceExe" -ForegroundColor Green
} elseif (![string]::IsNullOrEmpty($PSScriptRoot) -and (Test-Path (Join-Path $PSScriptRoot $AppExeFileName))) {
    $SourceExe = (Resolve-Path (Join-Path $PSScriptRoot $AppExeFileName)).Path
    Write-Host ">> 使用同级目录二进制文件: $SourceExe" -ForegroundColor Green
} else {
    # Download from GitHub Releases (with static manifest + gh-proxy fallback)
    Write-Host ">> 正在从远程发布源获取最新 Windows x64 便携压缩包..." -ForegroundColor Yellow
    $Tag = $Version
    if ($Version -eq "latest") {
        $Tag = Resolve-LatestReleaseTag -Repo "vibeunion/codex-native" -CustomGhProxy $GhProxy -UseBuiltinFallback $EnableMirrorFallback
    } elseif (-not $Tag.StartsWith('v')) { $Tag = "v$Tag" }
    if ($Tag -notmatch '^v[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$') { throw "Invalid release tag: $Tag" }
    $ReleaseBaseUrl = "https://github.com/vibeunion/codex-native/releases/download/$Tag"
    $BundleFileName = "$AppSlug-windows-x64.zip"
    $DownloadUrl = "$ReleaseBaseUrl/$BundleFileName"
    $ChecksumsUrl = "$ReleaseBaseUrl/SHA256SUMS"
    $TempZip = Join-Path $env:TEMP "$AppSlug-bundle-$([guid]::NewGuid().ToString('N')).zip"
    $TempChecksums = Join-Path $env:TEMP "$AppSlug-checksums-$([guid]::NewGuid().ToString('N')).txt"
    $TempExtractDir = Join-Path $env:TEMP "$AppSlug-extract-$([guid]::NewGuid().ToString('N'))"
    
    try {
        Invoke-DownloadWithFallback -RawUrl $ChecksumsUrl -OutFile $TempChecksums -CustomGhProxy $GhProxy -UseBuiltinFallback $EnableMirrorFallback -RejectHtml | Out-Null
        $ExpectedHash = $null
        foreach ($line in (Get-Content -LiteralPath $TempChecksums)) {
            if ($line.Trim() -match '^([0-9a-fA-F]{64})\s+\*?(.+)$') {
                $candidateName = $Matches[2].Trim()
                if ($candidateName -eq $BundleFileName -or $candidateName.EndsWith("/$BundleFileName")) {
                    $ExpectedHash = $Matches[1].ToLowerInvariant()
                    break
                }
            }
        }
        if (-not $ExpectedHash) {
            throw "SHA256SUMS 中未找到 $BundleFileName 的校验项"
        }
        Invoke-DownloadWithFallback -RawUrl $DownloadUrl -OutFile $TempZip -CustomGhProxy $GhProxy -UseBuiltinFallback $EnableMirrorFallback -ExpectedSha256 $ExpectedHash -RejectHtml | Out-Null
        Expand-Archive -LiteralPath $TempZip -DestinationPath $TempExtractDir -Force
        $ExtractedExe = Join-Path $TempExtractDir $AppExeFileName
        if (-not (Test-Path -LiteralPath $ExtractedExe -PathType Leaf)) {
            throw "压缩包中未找到 $AppExeFileName"
        }
        $SourceExe = $ExtractedExe
    } catch {
        Write-Warning "从 GitHub 下载失败: $_"
        Write-Host "若 GitHub 访问受限，可指定代理前缀或使用内置镜像: .\install.ps1 -GhProxy https://gh-proxy.com/" -ForegroundColor Yellow
        Write-Host "若完全离线，可先执行 `cargo build --release -p cnx-desktop` 并使用 `-LocalExePath` 运行本脚本。" -ForegroundColor Yellow
        throw
    }
}

# A Windows bundle carries the model beside the executable. Local installs can
# reuse it without another network request.
if (-not $SourceModel) {
    $localModelCandidates = @(
        (Join-Path (Split-Path -Parent $SourceExe) "models\$WhisperModelName"),
        (Join-Path (Split-Path -Parent $SourceExe) $WhisperModelName)
    )
    if (-not [string]::IsNullOrEmpty($PSScriptRoot)) {
        $localModelCandidates += (Join-Path $PSScriptRoot "models\$WhisperModelName")
    }
    $SourceModel = $localModelCandidates |
        Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } |
        Select-Object -First 1
}

# Detect or fetch Microsoft Coreutils for Windows (https://github.com/microsoft/coreutils)
if (-not $NoCoreutils) {
    $SystemCoreutilsInstalled = [bool](Get-Command "coreutils-manager" -ErrorAction SilentlyContinue) -or (Test-Path -LiteralPath (Join-Path $env:ProgramFiles "coreutils\coreutils.exe") -PathType Leaf)
    $localCoreutilsCandidates = @(
        (Join-Path (Split-Path -Parent $SourceExe) "coreutils\coreutils.exe"),
        (Join-Path (Split-Path -Parent $SourceExe) "coreutils.exe")
    )
    if (-not [string]::IsNullOrEmpty($PSScriptRoot)) {
        $localCoreutilsCandidates += (Join-Path $PSScriptRoot "coreutils\coreutils.exe")
    }
    $SourceCoreutilsExe = $localCoreutilsCandidates |
        Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } |
        Select-Object -First 1
    if ($SourceCoreutilsExe) {
        $SourceCoreutilsDir = Split-Path -Parent $SourceCoreutilsExe
        Write-Host ">> 使用随包附带的 Microsoft Coreutils ($CoreutilsVersion): $SourceCoreutilsExe" -ForegroundColor Green
    } elseif ($SystemCoreutilsInstalled) {
        Write-Host ">> 检测到系统级 Microsoft Coreutils，跳过重复下载。" -ForegroundColor Gray
    } else {
        Write-Host ">> 正在获取 Microsoft Coreutils ($CoreutilsVersion)..." -ForegroundColor Yellow
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $TempCoreutilsExe = Join-Path $env:TEMP "codex-native-coreutils-$([guid]::NewGuid().ToString('N')).exe"
        $fetchedCoreutils = $false
        $DepsReleaseBaseUrl = "https://github.com/vibeunion/codex-native/releases/download/deps-v1"
        if ($DepsReleaseBaseUrl) {
            try {
                $CoreutilsUrl = "$DepsReleaseBaseUrl/coreutils-windows-x64.exe"
                $CoreutilsChecksumUrl = "$DepsReleaseBaseUrl/coreutils-windows-x64.exe.sha256"
                $TempCoreutilsChecksum = "$TempCoreutilsExe.sha256"
                Invoke-DownloadWithFallback -RawUrl $CoreutilsChecksumUrl -OutFile $TempCoreutilsChecksum -CustomGhProxy $GhProxy -UseBuiltinFallback $EnableMirrorFallback -RejectHtml | Out-Null
                $ExpectedCoreHash = (Get-Content -Path $TempCoreutilsChecksum -Raw).Trim().Split(' ')[0].ToLowerInvariant()
                if ($ExpectedCoreHash -notmatch '^[0-9a-f]{64}$' -or $ExpectedCoreHash -ne $CoreutilsExeSha256) {
                    throw "Coreutils exe SHA256 校验清单不匹配"
                }
                Invoke-DownloadWithFallback -RawUrl $CoreutilsUrl -OutFile $TempCoreutilsExe -CustomGhProxy $GhProxy -UseBuiltinFallback $EnableMirrorFallback -ExpectedSha256 $CoreutilsExeSha256 -RejectHtml | Out-Null
                $fetchedCoreutils = $true
            } catch {
                Write-Warning "从发布镜像获取 Coreutils 失败，尝试回退到微软官方源: $_"
            }
        }
        if (-not $fetchedCoreutils) {
            try {
                $TempCoreutilsZip = Join-Path $env:TEMP "coreutils-$CoreutilsVersion-x64-$([guid]::NewGuid().ToString('N')).zip"
                $TempCoreutilsExtract = Join-Path $env:TEMP "coreutils-extract-$([guid]::NewGuid().ToString('N'))"
                Invoke-DownloadWithFallback -RawUrl $CoreutilsZipUrl -OutFile $TempCoreutilsZip -CustomGhProxy $GhProxy -UseBuiltinFallback $EnableMirrorFallback -ExpectedSha256 $CoreutilsZipSha256 -RejectHtml | Out-Null
                Expand-Archive -LiteralPath $TempCoreutilsZip -DestinationPath $TempCoreutilsExtract -Force
                $ExtractedCoreExe = Get-ChildItem -LiteralPath $TempCoreutilsExtract -Filter "coreutils.exe" -Recurse -File | Select-Object -First 1
                if (-not $ExtractedCoreExe) {
                    throw "未在压缩包中找到 coreutils.exe"
                }
                Copy-Item -LiteralPath $ExtractedCoreExe.FullName -Destination $TempCoreutilsExe -Force
                $ActualCoreHash = (Get-FileHash -Path $TempCoreutilsExe -Algorithm SHA256).Hash.ToLowerInvariant()
                if ($ActualCoreHash -ne $CoreutilsExeSha256) {
                    throw "Coreutils exe SHA256 校验失败: $ActualCoreHash"
                }
                $fetchedCoreutils = $true
            } catch {
                Write-Warning "下载 Microsoft Coreutils 失败（可稍后手动运行 winget install Microsoft.Coreutils）: $_"
            }
        }
        if ($fetchedCoreutils -and (Test-Path -LiteralPath $TempCoreutilsExe -PathType Leaf)) {
            $SourceCoreutilsExe = $TempCoreutilsExe
        }
    }
}

# 3. Create Install Directory & Copy Executable
if (-not (Test-Path $InstallDir)) {
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
}

Write-Host ">> 正在部署 $AppName 到系统用户程序库..." -ForegroundColor Cyan
if ([IO.Path]::GetFullPath($SourceExe) -ine [IO.Path]::GetFullPath($TargetExe)) {
    Copy-Item -LiteralPath $SourceExe -Destination $TargetExe -Force
}
$SourceDir = Split-Path -Parent $SourceExe
foreach ($companionExe in @("office-cli.exe", "calc-cli.exe")) {
    $srcCompanion = Join-Path $SourceDir $companionExe
    $dstCompanion = Join-Path $InstallDir $companionExe
    if ((Test-Path -LiteralPath $srcCompanion -PathType Leaf) -and ([IO.Path]::GetFullPath($srcCompanion) -ine [IO.Path]::GetFullPath($dstCompanion))) {
        Copy-Item -LiteralPath $srcCompanion -Destination $dstCompanion -Force
    }
}
if (-not $SkipCodexHarness) {
    $srcHarness = Join-Path $SourceDir $CodexHarnessArchiveName
    $dstHarness = Join-Path $InstallDir $CodexHarnessArchiveName
    if ((Test-Path -LiteralPath $srcHarness -PathType Leaf) -and ([IO.Path]::GetFullPath($srcHarness) -ine [IO.Path]::GetFullPath($dstHarness))) {
        Copy-Item -LiteralPath $srcHarness -Destination $dstHarness -Force
        Write-Host ">> 已部署内置 codex-harness 压缩包 (首次启动自动解压)" -ForegroundColor Green
    }
} else {
    Write-Host ">> CNX-only 模式：跳过安装 codex-harness" -ForegroundColor Gray
}
if ($SourceModel) {
    New-Item -ItemType Directory -Path $TargetModelDir -Force | Out-Null
    Copy-Item -LiteralPath $SourceModel -Destination $TargetModel -Force
    Write-Host ">> Whisper base 模型已安装: $TargetModel" -ForegroundColor Green
} else {
    Write-Warning "未找到 Whisper base 模型；可稍后设置 WHISPER_MODEL_PATH。"
}

if (-not $NoCoreutils -and $SourceCoreutilsExe) {
    New-Item -ItemType Directory -Path $TargetCoreutilsDir -Force | Out-Null
    if ([IO.Path]::GetFullPath($SourceCoreutilsExe) -ine [IO.Path]::GetFullPath($TargetCoreutilsExe)) {
        Copy-Item -LiteralPath $SourceCoreutilsExe -Destination $TargetCoreutilsExe -Force
    }
    if ($SourceCoreutilsDir) {
        foreach ($doc in @("LICENSE", "NOTICE.md")) {
            $srcDoc = Join-Path $SourceCoreutilsDir $doc
            $dstDoc = Join-Path $TargetCoreutilsDir $doc
            if ((Test-Path -LiteralPath $srcDoc -PathType Leaf) -and ([IO.Path]::GetFullPath($srcDoc) -ine [IO.Path]::GetFullPath($dstDoc))) {
                Copy-Item -LiteralPath $srcDoc -Destination $dstDoc -Force
            }
        }
    }
    & $TargetCoreutilsExe coreutils-manager refresh
    if ($LASTEXITCODE -ne 0) {
        throw "Coreutils 硬链接初始化失败 (exit code: $LASTEXITCODE)"
    }
    $CoreutilsInstalledBySelf = $true
    Write-Host ">> Microsoft Coreutils 已默认部署: $TargetCoreutilsBinDir" -ForegroundColor Green
}

# 4. Create Desktop Shortcut
if (-not $NoDesktopShortcut) {
    $DesktopPath = [Environment]::GetFolderPath("Desktop")
    $ShortcutFile = Join-Path $DesktopPath "$AppName.lnk"
    
    Write-Host ">> 创建桌面快捷方式: $ShortcutFile" -ForegroundColor Cyan
    $WshShell = New-Object -ComObject WScript.Shell
    $Shortcut = $WshShell.CreateShortcut($ShortcutFile)
    $Shortcut.TargetPath = $TargetExe
    $Shortcut.WorkingDirectory = $InstallDir
    $Shortcut.Description = $AppSubtitle
    $Shortcut.Save()
}

# 5. Create Start Menu Shortcut
if (-not $NoStartMenuShortcut) {
    $StartMenuPath = [Environment]::GetFolderPath("Programs")
    $StartMenuFile = Join-Path $StartMenuPath "$AppName.lnk"
    
    Write-Host ">> 创建开始菜单快捷方式: $StartMenuFile" -ForegroundColor Cyan
    $WshShell = New-Object -ComObject WScript.Shell
    $Shortcut = $WshShell.CreateShortcut($StartMenuFile)
    $Shortcut.TargetPath = $TargetExe
    $Shortcut.WorkingDirectory = $InstallDir
    $Shortcut.Description = $AppSubtitle
    $Shortcut.Save()
}

# 6. Add to User Environment PATH
if (-not $NoPath) {
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $Paths = @($UserPath -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    $DirsToAdd = @($InstallDir)
    if ($CoreutilsInstalledBySelf -and (Test-Path -LiteralPath $TargetCoreutilsBinDir -PathType Container) -and (-not $SystemCoreutilsInstalled)) {
        $DirsToAdd += $TargetCoreutilsBinDir
    }
    $PathChanged = $false
    foreach ($DirToAdd in $DirsToAdd) {
        $AlreadyPresent = $false
        foreach ($ExistingPath in $Paths) {
            if ($ExistingPath.Trim().TrimEnd('\') -ieq $DirToAdd.TrimEnd('\')) {
                $AlreadyPresent = $true
                break
            }
        }
        if (-not $AlreadyPresent) {
            $Paths += $DirToAdd
            $PathChanged = $true
        }
    }

    if ($PathChanged) {
        Write-Host ">> 配置用户环境变量 PATH..." -ForegroundColor Cyan
        $NewPath = $Paths -join ';'
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        
        # Broadcast environment change
        if (-not ([System.Management.Automation.PSTypeName]'Win32.Env').Type) {
            Add-Type -Namespace Win32 -Name Env -MemberDefinition @"
                [System.Runtime.InteropServices.DllImport("user32.dll", SetLastError = true, CharSet = System.Runtime.InteropServices.CharSet.Auto)]
                public static extern System.IntPtr SendMessageTimeout(
                    System.IntPtr hWnd, uint Msg, System.UIntPtr wParam, string lParam,
                    uint fuFlags, uint uTimeout, out System.UIntPtr lpdwResult);
"@
        }
        $result = [System.UIntPtr]::Zero
        [Win32.Env]::SendMessageTimeout([System.IntPtr]0xffff, 0x001A, [System.UIntPtr]::Zero, "Environment", 2, 5000, [ref]$result) | Out-Null
    } else {
        Write-Host ">> 用户 PATH 中已存在 $AppName，跳过添加。" -ForegroundColor Gray
    }
}

# 7. Register in Windows Add/Remove Programs
Write-Host ">> 向 Windows 控制面板注册卸载信息..." -ForegroundColor Cyan
$UninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$AppName"
if (-not (Test-Path $UninstallKey)) {
    New-Item -Path $UninstallKey -Force | Out-Null
}

Set-ItemProperty -Path $UninstallKey -Name "DisplayName" -Value "$AppName ($AppTagline)"
Set-ItemProperty -Path $UninstallKey -Name "DisplayVersion" -Value "0.4.21"
Set-ItemProperty -Path $UninstallKey -Name "Publisher" -Value "$AppName Team"
Set-ItemProperty -Path $UninstallKey -Name "DisplayIcon" -Value "$TargetExe,0"
Set-ItemProperty -Path $UninstallKey -Name "InstallLocation" -Value $InstallDir
Set-ItemProperty -Path $UninstallKey -Name "UninstallString" -Value "`"$TargetExe`" --uninstall"
Set-ItemProperty -Path $UninstallKey -Name "NoModify" -Value 1 -Type DWord
Set-ItemProperty -Path $UninstallKey -Name "NoRepair" -Value 1 -Type DWord

if ($RegisterAgentConfig) {
    # Explicit opt-in may replace a different client's association.
    $regProc = Start-Process -FilePath $TargetExe -ArgumentList "--register-agentconfig" -Wait -PassThru -NoNewWindow
    if ($regProc.ExitCode -ne 0) { throw "AgentConfig protocol registration failed ($($regProc.ExitCode))" }
}

Write-Host ""
Write-Host "========================================================" -ForegroundColor Green
Write-Host "  ✓ $AppName Windows 自安装已全部就绪！                     " -ForegroundColor Green
Write-Host "========================================================" -ForegroundColor Green
if (-not $NoDesktopShortcut) { Write-Host "· 桌面快捷方式: 已生成" -ForegroundColor White }
if (-not $NoStartMenuShortcut) { Write-Host "· 开始菜单快捷方式已生成" -ForegroundColor White }
if (-not $NoPath) { Write-Host "· 用户 PATH 已配置" -ForegroundColor White }
if ($CoreutilsInstalledBySelf) { Write-Host "· Microsoft Coreutils ($CoreutilsVersion): 已安装到 $TargetCoreutilsBinDir" -ForegroundColor White }
Write-Host ""

# Check PowerShell version and prompt Windows PowerShell 5 / outdated PowerShell 7 users to upgrade
$PwshCmd = Get-Command "pwsh.exe" -ErrorAction SilentlyContinue
$PwshExe = if ($PwshCmd) { $PwshCmd.Source } else { Join-Path $env:ProgramFiles "PowerShell\7\pwsh.exe" }
$PwshVersion = $null
if ($PwshExe -and (Test-Path -LiteralPath $PwshExe -PathType Leaf)) {
    try {
        $RawPwshVer = (& $PwshExe -NoProfile -NonInteractive -Command '$PSVersionTable.PSVersion.ToString()' 2>$null | Select-Object -First 1)
        if ($RawPwshVer) {
            $CleanPwshVer = $RawPwshVer.Trim().Split('-')[0]
            $PwshVersion = [version]$CleanPwshVer
        }
    } catch {
        $PwshVersion = $null
    }
}

$MinPwshVersion = [version]"7.4.0"
$RecommendedPwshVersion = [version]"7.6.0"
if (-not $PwshVersion) {
    Write-Host "⚠ 提示：当前系统仅检测到 Windows PowerShell $($PSVersionTable.PSVersion)（未检测到 PowerShell 7）。" -ForegroundColor Yellow
    Write-Host "  Microsoft Coreutils 需要 PowerShell 7.4+（建议升级到最新版 PowerShell 7.6+ 以获得完整支持）。" -ForegroundColor Yellow
    Write-Host "  一键安装最新 PowerShell 7：" -ForegroundColor Yellow
    Write-Host "    winget install --id Microsoft.PowerShell --source winget" -ForegroundColor Cyan
    Write-Host "  或前往下载页: https://github.com/PowerShell/PowerShell/releases/latest" -ForegroundColor Gray
    Write-Host ""
} elseif ($PwshVersion -lt $RecommendedPwshVersion) {
    if ($PwshVersion -lt $MinPwshVersion) {
        Write-Host "⚠ 提示：当前 PowerShell 版本为 $PwshVersion，低于 Coreutils 最低要求的 7.4。" -ForegroundColor Yellow
    } else {
        Write-Host "⚠ 提示：当前 PowerShell 版本为 $PwshVersion，建议升级到最新版 PowerShell 7.6+ 以支持 ~ 路径展开。" -ForegroundColor Yellow
    }
    Write-Host "  一键升级到最新版 PowerShell：" -ForegroundColor Yellow
    Write-Host "    winget upgrade --id Microsoft.PowerShell --source winget" -ForegroundColor Cyan
    Write-Host "  或前往下载页: https://github.com/PowerShell/PowerShell/releases/latest" -ForegroundColor Gray
    Write-Host ""
} elseif ($PSVersionTable.PSVersion.Major -lt 7) {
    Write-Host ">> 已检测到 PowerShell $PwshVersion；日常使用建议运行 pwsh（PowerShell 7）以获得最佳 Coreutils 兼容性。" -ForegroundColor Gray
    Write-Host ""
}

# 8. Auto-Launch Application
if (-not $NoLaunch) {
    Write-Host ">> 正在启动 $AppName..." -ForegroundColor Cyan
    Start-Process -FilePath $TargetExe
}

} finally {
    foreach ($TempPath in @($TempZip, $TempChecksums, $TempCoreutilsExe, $TempCoreutilsChecksum, $TempCoreutilsZip)) {
        if ($TempPath -and (Test-Path -LiteralPath $TempPath)) { Remove-Item -LiteralPath $TempPath -Force }
    }
    foreach ($TempDir in @($TempExtractDir, $TempCoreutilsExtract)) {
        if ($TempDir -and (Test-Path -LiteralPath $TempDir)) {
            Remove-Item -LiteralPath $TempDir -Recurse -Force
        }
    }
}
