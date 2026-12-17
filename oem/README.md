# OEM / White-Label Zero-Code Build Guide

`codex-native` supports full OEM white-labeling (app name, agent identity, single-PNG multi-platform icons, macOS Bundle ID, Windows Inno Setup `AppId`, URL scheme, auto-update repository, and enterprise gateway pre-binding) **without modifying any Rust source code or packaging scripts**.

## Option A — Pure CI Configuration (Zero Repository File Edits)

Fork the repository and configure **Settings -> Secrets and variables -> Actions** in GitHub:

### Repository Variables (`vars.*`)

| Variable | Default / Auto-Derived Behavior | Description |
| --- | --- | --- |
| `APP_BRAND_NAME` | `Codex Native` | Display name for window title, `.app` bundle, Windows Start Menu, Office metadata, and built-in Browser Bridge extension |
| `APP_AGENT_NAME` | `<APP_BRAND_NAME> Agent` | Assistant persona name in system prompt & UI |
| `APP_DESCRIPTION` | `Native AI coding desktop` | Short product tagline |
| `APP_SLUG` | Slugified `APP_BRAND_NAME` (e.g. `acme-studio`) | Release artifact prefix (`<slug>-macos-arm64.dmg`, `<slug>-windows-x64-setup.exe`, `<slug>-windows-x64.zip`) and `~/.<slug>/` runtime dot-directory |
| `APP_EXE_NAME` | `oem/brand.toml` `brand.exe_name`, else `APP_SLUG` | Packaged executable name (`<exe_name>.exe` on Windows, `<exe_name>` inside the macOS bundle and PATH/wrapper scripts); Cargo inner binary stays `codex-native` |
| `APP_BUNDLE_ID` | `com.<slug>.desktop` (`com.native.desktop` upstream) | macOS `CFBundleIdentifier` & `codesign` identifier |
| `APP_PUBLISHER` | `<APP_BRAND_NAME> Team` | Windows Inno Setup publisher metadata |
| `APP_URL_SCHEME` | `<slug>` without hyphens (`agentconfig` upstream) | Custom deep-link scheme (`<scheme>://`) registered on macOS & Windows |
| `APP_GITHUB_REPO` | `${{ github.repository }}` | Default GitHub Releases auto-update repository (`owner/repo`) |
| `APP_MARKETPLACE_REPO` | `vibeunion/codex-native-marketplace` | Default skills/MCP marketplace repository |
| `APP_HOMEPAGE_URL` | `https://github.com/<APP_GITHUB_REPO>` | Product homepage & installer support URL |
| `APP_WINDOWS_APP_ID` | Deterministic UUIDv5 from `APP_BUNDLE_ID` | Windows Inno Setup `AppId` GUID (prevents registry collision with upstream Codex Native) |
| `APP_LOGO_URL` | *(empty)* | HTTPS URL to a single square `1024x1024` PNG logo |
| `APP_CONTROL_PLANE_URL` | *(empty)* | Optional pre-bound enterprise control-plane gateway URL (fail-closed managed mode) |
| `APP_POLICY_PUBLIC_KEYS` | *(empty)* | Optional baked Ed25519 policy verification keys (`k1:<hex-or-base64>,...`) |

### Repository Secrets (`secrets.*`)

- `APP_LOGO_BASE64` *(optional)*: Base64-encoded `1024x1024` PNG logo (alternative to `APP_LOGO_URL` for private repositories without public asset hosting).

## Option B — Declarative File Configuration (`oem/brand.toml` + `oem/logo.png`)

For local or offline builds, edit `oem/brand.toml` and optionally drop a single `1024x1024` PNG at `oem/logo.png`, then run:

```bash
python3 scripts/oem-prepare.py
cargo build --locked --release
```

`scripts/oem-prepare.py` uses only the Python 3 standard library (automatically accelerating with Pillow Lanczos resampling when installed) to generate:
- `scripts/macos/AppIcon.icns` (`16x16` through `1024x1024` Retina PNG chunks)
- `scripts/windows/AppIcon.ico` (`16x16` through `256x256` multi-resolution frames, embedded directly into `codex-native.exe` by `crates/cnx-desktop/build.rs`)
- `crates/cnx-desktop/assets/oem-logo.png` (embedded as the in-app empty-state watermark)
