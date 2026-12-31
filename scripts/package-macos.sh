#!/bin/bash
set -euo pipefail

binary_dir="${1:?usage: package-macos.sh BINARY_DIR OUTPUT_DIR VERSION [WHISPER_MODEL_PATH]}"
binary_dir="$(cd "$binary_dir" && pwd)"
output_dir="${2:?output directory required}"
version="${3:?version required}"
whisper_model_path="${4:-}"
script_dir="$(cd "$(dirname "$0")" && pwd)"
app_name="${APP_BRAND_NAME:-Codex Native}"
app_slug="${APP_SLUG:-codex-native}"
exe_name="${APP_EXE_NAME:-$app_slug}"
bundle_id="${APP_BUNDLE_ID:-com.native.desktop}"
url_scheme="${APP_URL_SCHEME:-agentconfig}"
app_dir_name="${app_name//\//-}.app"
app="$output_dir/$app_dir_name"
signing_identity="${MACOS_SIGNING_IDENTITY:-}"
adhoc_sign="${MACOS_ADHOC_SIGN:-0}"
require_signing="${MACOS_REQUIRE_SIGNING:-0}"
require_notarization="${MACOS_REQUIRE_NOTARIZATION:-0}"
package_variant="${CODEX_NATIVE_PACKAGE_VARIANT:-default}"
package_cnx_only=0
if [[ "$package_variant" == "cnx-only" || "${CODEX_NATIVE_CNX_ONLY:-0}" == "1" ]]; then
    package_cnx_only=1
fi
notarization_requested=0
cleanup_dirs=()
dmg_mount_dir=""
detach_dmg_volume() {
    local target="$1"
    for _attempt in 1 2 3 4 5; do
        if hdiutil detach "$target" -quiet; then
            return 0
        fi
        sleep 1
    done
    hdiutil detach -force "$target" -quiet
}
cleanup() {
    if [[ -n "$dmg_mount_dir" ]]; then
        detach_dmg_volume "$dmg_mount_dir" || true
    fi
    if [[ ${#cleanup_dirs[@]} -gt 0 ]]; then
        rm -rf "${cleanup_dirs[@]}"
    fi
}
trap cleanup EXIT

if [[ "$require_signing" == "1" && -z "$signing_identity" ]]; then
    printf '%s\n' "MACOS_SIGNING_IDENTITY is required for a release package" >&2
    exit 1
fi
if [[ "$require_notarization" == "1" || (
    -n "${APPLE_ID:-}" &&
    -n "${APPLE_TEAM_ID:-}" &&
    -n "${APPLE_APP_PASSWORD:-}"
) ]]; then
    notarization_requested=1
    [[ -n "$signing_identity" ]] || {
        printf '%s\n' "A signed app is required before notarization" >&2
        exit 1
    }
    [[ -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" ]] || {
        printf '%s\n' "APPLE_ID, APPLE_TEAM_ID and APPLE_APP_PASSWORD are required for notarization" >&2
        exit 1
    }
fi

[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$ ]] || exit 1
[[ ! -e "$app" ]] || { printf '%s\n' "Output app already exists: $app" >&2; exit 1; }
multicall_symlink="${CODEX_NATIVE_MULTICALL_SYMLINK:-1}"
if [[ "$multicall_symlink" == "1" ]]; then
    [[ -x "$binary_dir/codex-native" ]] || { printf '%s\n' "Missing executable: codex-native" >&2; exit 1; }
else
    for binary in codex-native office-cli calc-cli; do
        [[ -x "$binary_dir/$binary" ]] || { printf '%s\n' "Missing executable: $binary" >&2; exit 1; }
    done
fi
[[ "$exe_name" != "" ]] || { printf '%s\n' "APP_EXE_NAME must not be empty" >&2; exit 1; }
if [[ "$package_cnx_only" == "0" ]]; then
    [[ -x "$binary_dir/codex-harness" ]] || { printf '%s\n' "Missing executable: codex-harness (set CODEX_NATIVE_PACKAGE_VARIANT=cnx-only for CNX-only builds)" >&2; exit 1; }
    if [[ ! -x "$binary_dir/zstd-pack" ]] && ! command -v zstd >/dev/null 2>&1; then
        printf '%s\n' "Missing codex-harness compressor: zstd-pack (build workspace bins) or zstd CLI" >&2
        exit 1
    fi
fi
icon_path="${APP_MACOS_ICON_PATH:-$script_dir/macos/AppIcon.icns}"
[[ -f "$icon_path" ]] || { printf '%s\n' "Missing app icon: $icon_path" >&2; exit 1; }
entitlements_path="$script_dir/macos/entitlements.plist"
[[ -f "$entitlements_path" ]] || { printf '%s\n' "Missing entitlements: $entitlements_path" >&2; exit 1; }
plutil -lint "$entitlements_path" >/dev/null
if [[ -n "$whisper_model_path" ]]; then
    [[ -f "$whisper_model_path" ]] || {
        printf '%s\n' "Missing Whisper model: $whisper_model_path" >&2
        exit 1
    }
fi

if [[ -n "$signing_identity" ]]; then
    codesign --force --options runtime --timestamp \
        --entitlements "$entitlements_path" \
        --sign "$signing_identity" "$binary_dir/codex-native"
    if [[ "$multicall_symlink" != "1" ]]; then
        for binary in office-cli calc-cli; do
            codesign --force --options runtime --timestamp \
                --sign "$signing_identity" "$binary_dir/$binary"
        done
    fi
fi

mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary_dir/codex-native" "$app/Contents/MacOS/$exe_name"
if [[ "$multicall_symlink" == "1" ]]; then
    ln -sf "$exe_name" "$app/Contents/MacOS/office-cli"
    ln -sf "$exe_name" "$app/Contents/MacOS/calc-cli"
else
    cp "$binary_dir/office-cli" "$binary_dir/calc-cli" "$app/Contents/MacOS/"
fi
cp "$script_dir/macos/Info.plist" "$app/Contents/Info.plist"
cp "$icon_path" "$app/Contents/Resources/AppIcon.icns"
if [[ "$package_cnx_only" == "0" ]]; then
    mkdir -p "$app/Contents/Resources/bin"
    harness_archive="$app/Contents/Resources/bin/codex-harness.zst"
    if [[ -x "$binary_dir/zstd-pack" ]]; then
        "$binary_dir/zstd-pack" "$binary_dir/codex-harness" "$harness_archive" 19
    else
        zstd -19 -f -q "$binary_dir/codex-harness" -o "$harness_archive"
    fi
    [[ -s "$harness_archive" ]] || { printf '%s\n' "Failed to compress bundled codex-harness" >&2; exit 1; }
fi
if [[ -n "$whisper_model_path" ]]; then
    mkdir -p "$app/Contents/Resources/models"
    cp "$whisper_model_path" "$app/Contents/Resources/models/ggml-small-q5_1.bin"
fi
/usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $bundle_id" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $version" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleName $app_name" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleDisplayName $app_name" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleExecutable $exe_name" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :NSScreenCaptureUsageDescription $app_name captures desktop and window screenshots when you ask the assistant to inspect or automate on-screen interfaces." "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :NSAppleEventsUsageDescription $app_name sends Apple Events to focus or automate macOS applications when requested." "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :NSMicrophoneUsageDescription $app_name accesses the microphone for local Whisper voice dictation." "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleURLTypes:0:CFBundleURLName $app_name Config Bundle" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleURLTypes:0:CFBundleURLSchemes:0 $url_scheme" "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

if [[ -n "$signing_identity" ]]; then
    codesign --force --options runtime --timestamp \
        --entitlements "$entitlements_path" \
        --sign "$signing_identity" "$app"
elif [[ "$adhoc_sign" == "1" ]]; then
    codesign --force --deep --sign - \
        --identifier "$bundle_id" \
        --entitlements "$entitlements_path" "$app"
fi

if [[ "$notarization_requested" == "1" ]]; then
    notarization_dir="$(mktemp -d "${TMPDIR:-/tmp}/${app_slug}-notarization.XXXXXX")"
    cleanup_dirs+=("$notarization_dir")
    notarization_zip="$notarization_dir/${app_dir_name%.app}.zip"
    ditto -c -k --keepParent "$app" "$notarization_zip"
    xcrun notarytool submit "$notarization_zip" \
        --apple-id "$APPLE_ID" \
        --team-id "$APPLE_TEAM_ID" \
        --password "$APPLE_APP_PASSWORD" \
        --wait
    xcrun stapler staple "$app"
    codesign --verify --deep --strict --verbose=2 "$app"
fi

dmg_path="$output_dir/${app_slug}-macos-arm64.dmg"
dmg_work_dir="$(mktemp -d "${TMPDIR:-/tmp}/${app_slug}-dmg.XXXXXX")"
cleanup_dirs+=("$dmg_work_dir")
dmg_staging_dir="$dmg_work_dir/staging"
rw_dmg="$dmg_work_dir/rw.dmg"
mkdir -p "$dmg_staging_dir"
ditto "$app" "$dmg_staging_dir/$app_dir_name"
ln -s /Applications "$dmg_staging_dir/Applications"
cp "$icon_path" "$dmg_staging_dir/.VolumeIcon.icns"

hdiutil create \
    -volname "$app_name" \
    -srcfolder "$dmg_staging_dir" \
    -ov \
    -format UDRW \
    "$rw_dmg"

setfile_bin=""
if command -v SetFile >/dev/null 2>&1; then
    setfile_bin="$(command -v SetFile)"
elif setfile_bin="$(xcrun --find SetFile 2>/dev/null)"; then
    :
else
    setfile_bin=""
fi

if [[ -n "$setfile_bin" ]]; then
    dmg_mount_dir="$dmg_work_dir/mount"
    mkdir -p "$dmg_mount_dir"
    hdiutil attach -nobrowse -readwrite -mountpoint "$dmg_mount_dir" "$rw_dmg"
    "$setfile_bin" -a C "$dmg_mount_dir"
    sync
    detach_dmg_volume "$dmg_mount_dir"
    dmg_mount_dir=""
fi

dmg_format="${CODEX_NATIVE_DMG_FORMAT:-ULMO}"
if [[ "$dmg_format" == "ULMO" ]]; then
    if ! hdiutil convert "$rw_dmg" -format ULMO -ov -o "$dmg_path"; then
        hdiutil convert "$rw_dmg" \
            -format UDZO \
            -imagekey zlib-level=9 \
            -ov \
            -o "$dmg_path"
    fi
else
    hdiutil convert "$rw_dmg" \
        -format UDZO \
        -imagekey zlib-level=9 \
        -ov \
        -o "$dmg_path"
fi
hdiutil verify "$dmg_path"

if [[ -n "$signing_identity" ]]; then
    codesign --force --timestamp \
        --sign "$signing_identity" "$dmg_path"
fi

if [[ "$notarization_requested" == "1" ]]; then
    xcrun notarytool submit "$dmg_path" \
        --apple-id "$APPLE_ID" \
        --team-id "$APPLE_TEAM_ID" \
        --password "$APPLE_APP_PASSWORD" \
        --wait
    xcrun stapler staple "$dmg_path"
    xcrun stapler validate "$dmg_path"
fi
