#!/bin/bash
set -euo pipefail

binary_dir="${1:?usage: package-linux.sh BINARY_DIR OUTPUT_DIR VERSION [ARCH] [WHISPER_MODEL_PATH]}"
binary_dir="$(cd "$binary_dir" && pwd)"
output_dir="${2:?output directory required}"
version="${3:?version required}"
arch="${4:-$(uname -m)}"
whisper_model_path="${5:-}"

script_dir="$(cd "$(dirname "$0")" && pwd)"
app_name="${APP_BRAND_NAME:-Codex Native}"
app_slug="${APP_SLUG:-codex-native}"
exe_name="${APP_EXE_NAME:-$app_slug}"
bundle_id="${APP_BUNDLE_ID:-com.native.desktop}"
url_scheme="${APP_URL_SCHEME:-agentconfig}"
package_variant="${CODEX_NATIVE_PACKAGE_VARIANT:-default}"
multicall_symlink="${CODEX_NATIVE_MULTICALL_SYMLINK:-1}"

package_cnx_only=0
if [[ "$package_variant" == "cnx-only" || "${CODEX_NATIVE_CNX_ONLY:-0}" == "1" ]]; then
    package_cnx_only=1
fi

[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$ ]] || {
    printf '%s\n' "Invalid semver version: $version" >&2
    exit 1
}
[[ -x "$binary_dir/codex-native" ]] || {
    printf '%s\n' "Missing executable: $binary_dir/codex-native" >&2
    exit 1
}
if [[ "$multicall_symlink" != "1" ]]; then
    for bin in office-cli calc-cli; do
        [[ -x "$binary_dir/$bin" ]] || {
            printf '%s\n' "Missing executable: $binary_dir/$bin" >&2
            exit 1
        }
    done
fi
if [[ "$package_cnx_only" == "0" ]]; then
    [[ -x "$binary_dir/codex-harness" ]] || {
        printf '%s\n' "Missing executable: codex-harness (set CODEX_NATIVE_PACKAGE_VARIANT=cnx-only for CNX-only builds)" >&2
        exit 1
    }
fi

mkdir -p "$output_dir"
work_dir="$(mktemp -d "${TMPDIR:-/tmp}/${app_slug}-linux.XXXXXX")"
trap 'rm -rf "$work_dir"' EXIT

stage_root="$work_dir/${app_slug}-${version}-linux-${arch}"
mkdir -p "$stage_root/bin" "$stage_root/share/applications" "$stage_root/share/icons"

cp "$binary_dir/codex-native" "$stage_root/bin/$exe_name"
if command -v strip >/dev/null 2>&1; then
    strip --strip-unneeded "$stage_root/bin/$exe_name" 2>/dev/null || true
fi
chmod 0755 "$stage_root/bin/$exe_name"

if [[ "$multicall_symlink" == "1" ]]; then
    ln -sf "$exe_name" "$stage_root/bin/office-cli"
    ln -sf "$exe_name" "$stage_root/bin/calc-cli"
else
    cp "$binary_dir/office-cli" "$binary_dir/calc-cli" "$stage_root/bin/"
    if command -v strip >/dev/null 2>&1; then
        strip --strip-unneeded "$stage_root/bin/office-cli" "$stage_root/bin/calc-cli" 2>/dev/null || true
    fi
fi

if [[ "$package_cnx_only" == "0" ]]; then
    harness_tmp="$work_dir/codex-harness"
    cp "$binary_dir/codex-harness" "$harness_tmp"
    if command -v strip >/dev/null 2>&1; then
        strip --strip-unneeded "$harness_tmp" 2>/dev/null || true
    fi
    harness_archive="$stage_root/bin/codex-harness.zst"
    if [[ -x "$binary_dir/zstd-pack" ]]; then
        "$binary_dir/zstd-pack" "$harness_tmp" "$harness_archive" 19
    elif command -v zstd >/dev/null 2>&1; then
        zstd -19 -f -q "$harness_tmp" -o "$harness_archive"
    else
        printf '%s\n' "Missing zstd-pack or zstd compressor for codex-harness" >&2
        exit 1
    fi
fi

if [[ -n "$whisper_model_path" ]]; then
    [[ -f "$whisper_model_path" ]] || {
        printf '%s\n' "Missing Whisper model: $whisper_model_path" >&2
        exit 1
    }
    mkdir -p "$stage_root/models"
    cp "$whisper_model_path" "$stage_root/models/ggml-small-q5_1.bin"
fi

cat > "$stage_root/share/applications/${bundle_id}.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=${app_name}
Exec=${exe_name} %u
Icon=${app_slug}
Terminal=false
Categories=Development;IDE;
MimeType=x-scheme-handler/${url_scheme};
StartupWMClass=${app_slug}
EOF

tar_path="$work_dir/bundle.tar"
tar -C "$work_dir" -cf "$tar_path" "$(basename "$stage_root")"

archive_path="$output_dir/${app_slug}-linux-${arch}.tar.zst"
if [[ -x "$binary_dir/zstd-pack" ]]; then
    "$binary_dir/zstd-pack" "$tar_path" "$archive_path" 19
elif command -v zstd >/dev/null 2>&1; then
    zstd -19 -f -q "$tar_path" -o "$archive_path"
else
    gzip -9 -c "$tar_path" > "${archive_path%.zst}.gz"
    archive_path="${archive_path%.zst}.gz"
fi

if command -v sha256sum >/dev/null 2>&1; then
    (cd "$output_dir" && sha256sum "$(basename "$archive_path")" > "$(basename "$archive_path").sha256")
elif command -v shasum >/dev/null 2>&1; then
    (cd "$output_dir" && shasum -a 256 "$(basename "$archive_path")" > "$(basename "$archive_path").sha256")
fi

printf 'Packaged Linux archive: %s\n' "$archive_path"
