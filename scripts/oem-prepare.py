#!/usr/bin/env python3
"""Zero-code OEM brand & icon preparation tool for Codex Native CI / local builds.

Reads `oem/brand.toml` and `APP_*` environment overrides, resolves all derived
identifiers (slug, bundle_id, URL scheme, deterministic Windows Inno Setup AppId),
optionally converts a single square PNG (`oem/logo.png`, `APP_LOGO_PATH`,
`APP_LOGO_BASE64`, or `APP_LOGO_URL`) into:
  - `scripts/macos/AppIcon.icns` (Apple ICNS with PNG chunks icp4..ic10)
  - `scripts/windows/AppIcon.ico` (Multi-resolution Windows ICO 16..256)
  - `crates/cnx-desktop/assets/oem-logo.png` (In-app empty-state brand watermark)
and emits resolved `APP_*` variables to `--github-env` or stdout.
"""

from __future__ import annotations

import argparse
import base64
import io
import os
import re
import struct
import sys
import tomllib
import urllib.request
import uuid
import zlib
from pathlib import Path

UPSTREAM_BUNDLE_ID = "com.native.desktop"
UPSTREAM_GITHUB_REPO = "vibeunion/codex-native"
UPSTREAM_HOMEPAGE_URL = "https://github.com/vibeunion/codex-native"
UPSTREAM_WINDOWS_APP_ID = "{9F7C3B2A-6E1D-4A84-B3D9-7C5E8A2F1D04}"

ICNS_CHUNKS: list[tuple[bytes, int]] = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
]
ICO_SIZES: list[int] = [16, 24, 32, 48, 64, 128, 256]


def slugify(value: str) -> str:
    ascii_clean = re.sub(r"[^a-zA-Z0-9]+", "-", value.strip().lower()).strip("-")
    return ascii_clean or "codex-native"


def sanitize_scheme(value: str) -> str:
    cleaned = re.sub(r"[^a-z0-9+.-]", "", value.strip().lower())
    if not cleaned or not cleaned[0].isalpha():
        return "agentconfig"
    return cleaned


def derive_windows_app_id(bundle_id: str, explicit_guid: str) -> str:
    raw = explicit_guid.strip()
    if raw and bundle_id == UPSTREAM_BUNDLE_ID:
        return raw if raw.startswith("{") else f"{{{raw}}}"
    if raw and raw != UPSTREAM_WINDOWS_APP_ID:
        return raw if raw.startswith("{") else f"{{{raw}}}"
    if bundle_id == UPSTREAM_BUNDLE_ID:
        return UPSTREAM_WINDOWS_APP_ID
    derived = str(uuid.uuid5(uuid.NAMESPACE_DNS, f"oem.installer.{bundle_id}")).upper()
    return f"{{{derived}}}"


def env_or(name: str, fallback: str = "") -> str:
    val = os.environ.get(name, "").strip()
    return val if val else fallback.strip()


def resolve_brand_config(repo_root: Path, config_path: Path) -> dict[str, str]:
    data: dict = {}
    if config_path.is_file():
        data = tomllib.loads(config_path.read_text(encoding="utf-8"))

    brand = data.get("brand", {})
    dist = data.get("distribution", {})
    assets = data.get("assets", {})
    ent = data.get("enterprise", {})

    toml_brand_name = brand.get("name", "Codex Native")
    brand_name = env_or("APP_BRAND_NAME", toml_brand_name)
    default_slug = (
        brand.get("slug", "codex-native")
        if brand_name == toml_brand_name
        else slugify(brand_name)
    )
    slug = slugify(env_or("APP_SLUG", default_slug))
    agent_name = env_or("APP_AGENT_NAME", "")
    if not agent_name:
        if brand_name == toml_brand_name:
            agent_name = brand.get("agent_name", f"{brand_name} Agent")
        else:
            agent_name = f"{brand_name} Agent"

    description = env_or(
        "APP_DESCRIPTION", brand.get("description", "Native AI coding desktop")
    )
    default_bundle = (
        brand.get("bundle_id", UPSTREAM_BUNDLE_ID)
        if slug == "codex-native"
        else f"com.{slug.replace('-', '')}.desktop"
    )
    bundle_id = env_or("APP_BUNDLE_ID", default_bundle)
    publisher = env_or(
        "APP_PUBLISHER",
        brand.get("publisher", "Codex Native Team")
        if brand_name == "Codex Native"
        else f"{brand_name} Team",
    )
    default_scheme = (
        brand.get("url_scheme", "agentconfig")
        if slug == "codex-native"
        else sanitize_scheme(slug.replace("-", ""))
    )
    url_scheme = sanitize_scheme(env_or("APP_URL_SCHEME", default_scheme))
    toml_exe_name = brand.get("exe_name", "").strip()
    default_exe_name = (
        toml_exe_name if (brand_name == toml_brand_name and toml_exe_name) else slug
    )
    exe_name = slugify(env_or("APP_EXE_NAME", default_exe_name))

    toml_gh_repo = dist.get("github_repo", UPSTREAM_GITHUB_REPO).strip()
    gh_repo_env = env_or("APP_GITHUB_REPO", "")
    if not gh_repo_env:
        if toml_gh_repo and toml_gh_repo != UPSTREAM_GITHUB_REPO:
            gh_repo_env = toml_gh_repo
        else:
            gh_repo_env = env_or("GITHUB_REPOSITORY", toml_gh_repo or UPSTREAM_GITHUB_REPO)

    marketplace_repo = env_or(
        "APP_MARKETPLACE_REPO",
        dist.get("marketplace_repo", "vibeunion/codex-native-marketplace"),
    )
    toml_homepage = dist.get("homepage_url", "").strip()
    default_homepage = (
        toml_homepage
        if (toml_homepage and (toml_homepage != UPSTREAM_HOMEPAGE_URL or gh_repo_env == UPSTREAM_GITHUB_REPO))
        else f"https://github.com/{gh_repo_env}"
    )
    homepage_url = env_or("APP_HOMEPAGE_URL", default_homepage)
    windows_app_id = derive_windows_app_id(
        bundle_id, env_or("APP_WINDOWS_APP_ID", dist.get("windows_app_id", ""))
    )

    logo_png = env_or("APP_LOGO_PATH", assets.get("logo_png", ""))
    if not logo_png and (repo_root / "oem" / "logo.png").is_file():
        logo_png = "oem/logo.png"

    gateway_url = env_or("APP_CONTROL_PLANE_URL", ent.get("default_gateway_url", ""))
    policy_keys = env_or("APP_POLICY_PUBLIC_KEYS", ent.get("policy_public_keys", ""))

    return {
        "APP_BRAND_NAME": brand_name,
        "APP_AGENT_NAME": agent_name,
        "APP_DESCRIPTION": description,
        "APP_SLUG": slug,
        "APP_BUNDLE_ID": bundle_id,
        "APP_PUBLISHER": publisher,
        "APP_URL_SCHEME": url_scheme,
        "APP_EXE_NAME": exe_name,
        "APP_GITHUB_REPO": gh_repo_env,
        "APP_MARKETPLACE_REPO": marketplace_repo,
        "APP_HOMEPAGE_URL": homepage_url,
        "APP_WINDOWS_APP_ID": windows_app_id,
        "APP_LOGO_PATH": logo_png,
        "APP_CONTROL_PLANE_URL": gateway_url,
        "APP_POLICY_PUBLIC_KEYS": policy_keys,
    }


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def _decode_png_rgba_stdlib(raw: bytes) -> tuple[int, int, bytes]:
    if raw[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("Logo input is not a valid PNG file")
    pos = 8
    width = height = bit_depth = color_type = interlace = 0
    palette: bytes = b""
    trns: bytes = b""
    idat = bytearray()
    while pos < len(raw):
        length = struct.unpack(">I", raw[pos : pos + 4])[0]
        ctype = raw[pos + 4 : pos + 8]
        chunk = raw[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, _, _, interlace = struct.unpack(
                ">IIBBBBB", chunk
            )
            if bit_depth != 8 or interlace != 0 or color_type not in (2, 3, 6):
                raise ValueError(
                    f"Unsupported PNG format (bit_depth={bit_depth}, color_type={color_type}, interlace={interlace}); provide 8-bit RGB/RGBA PNG"
                )
        elif ctype == b"PLTE":
            palette = chunk
        elif ctype == b"tRNS":
            trns = chunk
        elif ctype == b"IDAT":
            idat.extend(chunk)
        elif ctype == b"IEND":
            break

    bpp = {2: 3, 3: 1, 6: 4}[color_type]
    stride = width * bpp
    decompressed = zlib.decompress(bytes(idat))
    recon = bytearray(height * stride)
    in_pos = 0
    for y in range(height):
        ftype = decompressed[in_pos]
        in_pos += 1
        row_start = y * stride
        prev_start = (y - 1) * stride
        for x in range(stride):
            val = decompressed[in_pos + x]
            left = recon[row_start + x - bpp] if x >= bpp else 0
            up = recon[prev_start + x] if y > 0 else 0
            up_left = recon[prev_start + x - bpp] if (y > 0 and x >= bpp) else 0
            if ftype == 0:
                out = val
            elif ftype == 1:
                out = (val + left) & 0xFF
            elif ftype == 2:
                out = (val + up) & 0xFF
            elif ftype == 3:
                out = (val + ((left + up) >> 1)) & 0xFF
            elif ftype == 4:
                out = (val + _paeth(left, up, up_left)) & 0xFF
            else:
                raise ValueError(f"Unknown PNG filter type {ftype}")
            recon[row_start + x] = out
        in_pos += stride

    if color_type == 6:
        return width, height, bytes(recon)
    rgba = bytearray(width * height * 4)
    if color_type == 2:
        for i in range(width * height):
            rgba[i * 4 : i * 4 + 3] = recon[i * 3 : i * 3 + 3]
            rgba[i * 4 + 3] = 255
    elif color_type == 3:
        for i in range(width * height):
            idx = recon[i]
            rgba[i * 4 : i * 4 + 3] = palette[idx * 3 : idx * 3 + 3]
            rgba[i * 4 + 3] = trns[idx] if idx < len(trns) else 255
    return width, height, bytes(rgba)


def _png_chunk(ctype: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(ctype + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + ctype + data + struct.pack(">I", crc)


def _encode_png_rgba_stdlib(width: int, height: int, rgba: bytes) -> bytes:
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    stride = width * 4
    raw_rows = bytearray()
    for y in range(height):
        raw_rows.append(0)
        raw_rows.extend(rgba[y * stride : (y + 1) * stride])
    compressed = zlib.compress(bytes(raw_rows), 9)
    return (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", compressed)
        + _png_chunk(b"IEND", b"")
    )


def _resize_rgba_stdlib(src_w: int, src_h: int, rgba: bytes, dst_size: int) -> bytes:
    if src_w == dst_size and src_h == dst_size:
        return rgba
    out = bytearray(dst_size * dst_size * 4)
    scale_x = src_w / dst_size
    scale_y = src_h / dst_size
    for dy in range(dst_size):
        y0 = int(dy * scale_y)
        y1 = max(y0 + 1, min(src_h, int((dy + 1) * scale_y + 0.999)))
        for dx in range(dst_size):
            x0 = int(dx * scale_x)
            x1 = max(x0 + 1, min(src_w, int((dx + 1) * scale_x + 0.999)))
            r = g = b = a = count = 0
            for sy in range(y0, y1):
                row_off = sy * src_w * 4
                for sx in range(x0, x1):
                    off = row_off + sx * 4
                    alpha = rgba[off + 3]
                    r += rgba[off] * alpha
                    g += rgba[off + 1] * alpha
                    b += rgba[off + 2] * alpha
                    a += alpha
                    count += 1
            out_off = (dy * dst_size + dx) * 4
            if a > 0:
                out[out_off] = min(255, round(r / a))
                out[out_off + 1] = min(255, round(g / a))
                out[out_off + 2] = min(255, round(b / a))
                out[out_off + 3] = min(255, round(a / count))
    return bytes(out)


def render_resized_pngs(logo_bytes: bytes, sizes: list[int]) -> dict[int, bytes]:
    try:
        from PIL import Image  # type: ignore

        with Image.open(io.BytesIO(logo_bytes)) as img:
            rgba_img = img.convert("RGBA")
            w, h = rgba_img.size
            if w != h:
                side = max(w, h)
                canvas = Image.new("RGBA", (side, side), (0, 0, 0, 0))
                canvas.paste(rgba_img, ((side - w) // 2, (side - h) // 2))
                rgba_img = canvas
            result: dict[int, bytes] = {}
            for size in sizes:
                resized = rgba_img.resize((size, size), Image.Resampling.LANCZOS)
                buf = io.BytesIO()
                resized.save(buf, format="PNG", optimize=True)
                result[size] = buf.getvalue()
            return result
    except ImportError:
        src_w, src_h, rgba = _decode_png_rgba_stdlib(logo_bytes)
        if src_w != src_h:
            side = max(src_w, src_h)
            padded = bytearray(side * side * 4)
            ox, oy = (side - src_w) // 2, (side - src_h) // 2
            for y in range(src_h):
                src_off = y * src_w * 4
                dst_off = ((y + oy) * side + ox) * 4
                padded[dst_off : dst_off + src_w * 4] = rgba[src_off : src_off + src_w * 4]
            src_w = src_h = side
            rgba = bytes(padded)
        return {
            size: _encode_png_rgba_stdlib(
                size, size, _resize_rgba_stdlib(src_w, src_h, rgba, size)
            )
            for size in sizes
        }


def build_icns(png_by_size: dict[int, bytes]) -> bytes:
    chunks = bytearray()
    for ostype, size in ICNS_CHUNKS:
        png = png_by_size[size]
        chunks.extend(ostype)
        chunks.extend(struct.pack(">I", 8 + len(png)))
        chunks.extend(png)
    return b"icns" + struct.pack(">I", 8 + len(chunks)) + bytes(chunks)


def build_ico(png_by_size: dict[int, bytes]) -> bytes:
    entries = bytearray()
    payloads = bytearray()
    header_size = 6 + 16 * len(ICO_SIZES)
    offset = header_size
    for size in ICO_SIZES:
        png = png_by_size[size]
        dim_byte = 0 if size >= 256 else size
        entries.extend(
            struct.pack(
                "<BBBBHHII",
                dim_byte,
                dim_byte,
                0,
                0,
                1,
                32,
                len(png),
                offset,
            )
        )
        payloads.extend(png)
        offset += len(png)
    return struct.pack("<HHH", 0, 1, len(ICO_SIZES)) + bytes(entries) + bytes(payloads)


def load_logo_bytes(repo_root: Path, resolved_logo_path: str) -> bytes | None:
    b64 = os.environ.get("APP_LOGO_BASE64", "").strip()
    if b64:
        if "," in b64 and b64.lower().startswith("data:"):
            b64 = b64.split(",", 1)[1]
        return base64.b64decode(b64)

    url = os.environ.get("APP_LOGO_URL", "").strip()
    if url:
        req = urllib.request.Request(
            url,
            headers={
                "User-Agent": "Codex-Native-OEM-Builder/1.0",
            },
        )
        with urllib.request.urlopen(req, timeout=30) as resp:
            return resp.read()

    if resolved_logo_path:
        candidate = Path(resolved_logo_path)
        if not candidate.is_absolute():
            candidate = repo_root / candidate
        if not candidate.is_file():
            raise FileNotFoundError(f"Configured OEM logo PNG not found: {candidate}")
        return candidate.read_bytes()

    return None


def generate_oem_icons(repo_root: Path, logo_bytes: bytes) -> None:
    needed_sizes = sorted({size for _, size in ICNS_CHUNKS} | set(ICO_SIZES) | {512})
    png_by_size = render_resized_pngs(logo_bytes, needed_sizes)

    icns_path = repo_root / "scripts" / "macos" / "AppIcon.icns"
    ico_path = repo_root / "scripts" / "windows" / "AppIcon.ico"
    watermark_path = repo_root / "crates" / "cnx-desktop" / "assets" / "oem-logo.png"

    icns_path.parent.mkdir(parents=True, exist_ok=True)
    ico_path.parent.mkdir(parents=True, exist_ok=True)
    watermark_path.parent.mkdir(parents=True, exist_ok=True)

    icns_path.write_bytes(build_icns(png_by_size))
    ico_path.write_bytes(build_ico(png_by_size))
    watermark_path.write_bytes(png_by_size[512])


def write_env_lines(target: Path, resolved: dict[str, str]) -> None:
    lines: list[str] = []
    for key, val in resolved.items():
        if "\n" in val:
            delim = f"EOF_{uuid.uuid4().hex}"
            lines.append(f"{key}<<{delim}\n{val}\n{delim}")
        else:
            lines.append(f"{key}={val}")
    with target.open("a", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")


def main() -> int:
    parser = argparse.ArgumentParser(description="Prepare Codex Native OEM white-label build.")
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="Workspace repository root",
    )
    parser.add_argument(
        "--config",
        type=Path,
        default=None,
        help="Path to oem/brand.toml (defaults to <repo-root>/oem/brand.toml)",
    )
    parser.add_argument(
        "--github-env",
        type=Path,
        default=None,
        help="Append resolved APP_* variables to a GITHUB_ENV file",
    )
    parser.add_argument(
        "--skip-icons",
        action="store_true",
        help="Resolve metadata only without regenerating .icns/.ico",
    )
    args = parser.parse_args()

    repo_root = args.repo_root.resolve()
    config_path = (args.config or (repo_root / "oem" / "brand.toml")).resolve()
    resolved = resolve_brand_config(repo_root, config_path)

    if not args.skip_icons:
        logo_bytes = load_logo_bytes(repo_root, resolved["APP_LOGO_PATH"])
        if logo_bytes is not None:
            generate_oem_icons(repo_root, logo_bytes)
            resolved["APP_HAS_CUSTOM_LOGO"] = "1"
        else:
            resolved["APP_HAS_CUSTOM_LOGO"] = (
                "1"
                if (repo_root / "crates" / "cnx-desktop" / "assets" / "oem-logo.png").is_file()
                else "0"
            )

    if args.github_env:
        write_env_lines(args.github_env, resolved)

    for key, val in resolved.items():
        print(f"{key}={val}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
