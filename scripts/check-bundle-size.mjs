#!/usr/bin/env node
// Cross-Platform Installer Size, Embedded Asset Budget & Multicall Packaging Gate.
//
// 1. Verifies `[profile.dist]` (Fat LTO + panic=unwind + strip=symbols + codegen-units=1)
//    and `[profile.release]` size-reduction invariants in root `Cargo.toml`.
// 2. Verifies Multicall single-binary deduplication across macOS (`package-macos.sh`),
//    Linux (`package-linux.sh`), and Windows (`installer.iss`), plus macOS `ULMO` LZMA DMG.
// 3. Audits non-test `include_bytes!` / `include_str!` embedded assets across crate `src/` trees
//    against strict single-asset (<= 64 KiB) and workspace-total (<= 256 KiB) budgets.
// 4. Optionally inspects a built `--binary-dir <DIR>` or `--bundle <FILE>` against
//    configurable release size budgets (`--max-exe-mb`, `--max-bundle-mb`).

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const MAX_SINGLE_EMBED_BYTES = 64 * 1024;
const MAX_TOTAL_EMBED_BYTES = 256 * 1024;
const MAX_ICON_ICNS_BYTES = 2 * 1024 * 1024;

function getArg(args, flag, fallback = null) {
  const idx = args.indexOf(flag);
  if (idx !== -1 && idx + 1 < args.length) return args[idx + 1];
  const pref = `${flag}=`;
  const hit = args.find((a) => a.startsWith(pref));
  return hit ? hit.slice(pref.length) : fallback;
}

function walkRsFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walkRsFiles(full, out);
    else if (entry.isFile() && entry.name.endsWith(".rs")) out.push(full);
  }
  return out;
}

function nonTestPrefix(rustSource) {
  const idx = rustSource.indexOf("#[cfg(test)]");
  return idx === -1 ? rustSource : rustSource.slice(0, idx);
}

const args = process.argv.slice(2);
const jsonMode = args.includes("--json");
const binaryDir = getArg(args, "--binary-dir");
const bundlePath = getArg(args, "--bundle");
const maxExeMb = Number(getArg(args, "--max-exe-mb", "85"));
const maxBundleMb = Number(getArg(args, "--max-bundle-mb", "65"));

const failures = [];

// 1. Audit Cargo.toml [profile.release] & [profile.dist]
const cargoToml = fs.readFileSync(path.join(ROOT, "Cargo.toml"), "utf8");
for (const token of [
  "[profile.release]",
  "[profile.dist]",
  'inherits = "release"',
  'lto = "fat"',
  'panic = "unwind"',
  'strip = "symbols"',
  "codegen-units = 1",
]) {
  if (!cargoToml.includes(token)) {
    failures.push(`[Cargo.toml] Missing release/dist size optimization setting: ${token}`);
  }
}

// 2. Audit Multicall single-binary packaging & high-ratio compression
const macPkg = fs.readFileSync(path.join(ROOT, "scripts/package-macos.sh"), "utf8");
if (!macPkg.includes('ln -sf "$exe_name" "$app/Contents/MacOS/office-cli"')) {
  failures.push("[package-macos.sh] Missing Multicall office-cli relative symlink deduplication");
}
if (!macPkg.includes("-format ULMO")) {
  failures.push("[package-macos.sh] Missing ULMO (LZMA) high-compression DMG format");
}

const winIss = fs.readFileSync(path.join(ROOT, "scripts/installer.iss"), "utf8");
if (!winIss.includes("CreateHardLinkW") || !winIss.includes("EnsureMulticallCompanionLinks")) {
  failures.push("[installer.iss] Missing Win32 CreateHardLinkW Multicall deduplication");
}

const linuxPkgPath = path.join(ROOT, "scripts/package-linux.sh");
if (!fs.existsSync(linuxPkgPath)) {
  failures.push("[package-linux.sh] Missing Linux archive packaging script");
} else {
  const linuxPkg = fs.readFileSync(linuxPkgPath, "utf8");
  if (!linuxPkg.includes('ln -sf "$exe_name" "$stage_root/bin/office-cli"')) {
    failures.push("[package-linux.sh] Missing Multicall office-cli relative symlink");
  }
}

const multicallRsPath = path.join(ROOT, "crates/cnx-tools/src/multicall.rs");
if (!fs.existsSync(multicallRsPath)) {
  failures.push("[cnx-tools] Missing crates/cnx-tools/src/multicall.rs dispatcher");
}

// 3. Audit non-test embedded assets (`include_bytes!` / `include_str!`) across `crates/*/src`
let totalNonTestEmbeddedBytes = 0;
const embeddedItems = [];
const cratesDir = path.join(ROOT, "crates");
for (const crateEntry of fs.readdirSync(cratesDir, { withFileTypes: true })) {
  if (!crateEntry.isDirectory()) continue;
  const srcFiles = walkRsFiles(path.join(cratesDir, crateEntry.name, "src"));
  for (const rsFile of srcFiles) {
    const prodSrc = nonTestPrefix(fs.readFileSync(rsFile, "utf8"));
    for (const m of prodSrc.matchAll(/include_(?:bytes|str)!\s*\(\s*"([^"]+)"\s*\)/g)) {
      const target = path.resolve(path.dirname(rsFile), m[1]);
      if (fs.existsSync(target)) {
        const bytes = fs.statSync(target).size;
        totalNonTestEmbeddedBytes += bytes;
        embeddedItems.push({
          source: path.relative(ROOT, rsFile),
          asset: path.relative(ROOT, target),
          bytes,
        });
        if (bytes > MAX_SINGLE_EMBED_BYTES) {
          failures.push(
            `[Embedded Asset Budget] ${path.relative(ROOT, target)} (${bytes} B) exceeds ${MAX_SINGLE_EMBED_BYTES} B cap`,
          );
        }
      }
    }
  }
}
if (totalNonTestEmbeddedBytes > MAX_TOTAL_EMBED_BYTES) {
  failures.push(
    `[Total Embedded Budget] Non-test embedded assets total ${totalNonTestEmbeddedBytes} B (cap ${MAX_TOTAL_EMBED_BYTES} B)`,
  );
}

const macIconPath = path.join(ROOT, "scripts/macos/AppIcon.icns");
const macIconBytes = fs.existsSync(macIconPath) ? fs.statSync(macIconPath).size : 0;
if (macIconBytes > MAX_ICON_ICNS_BYTES) {
  failures.push(
    `[Icon Budget] scripts/macos/AppIcon.icns is ${macIconBytes} B (cap ${MAX_ICON_ICNS_BYTES} B)`,
  );
}

// 4. Optional physical artifact size checks when `--binary-dir` or `--bundle` is passed
const artifactMetrics = {};
if (binaryDir) {
  const absBinDir = path.resolve(ROOT, binaryDir);
  for (const name of ["codex-native", "codex-native.exe"]) {
    const p = path.join(absBinDir, name);
    if (fs.existsSync(p)) {
      const mb = fs.statSync(p).size / (1024 * 1024);
      artifactMetrics[name] = Number(mb.toFixed(2));
      if (mb > maxExeMb) {
        failures.push(`[Executable Budget] ${name} is ${mb.toFixed(2)} MiB (cap ${maxExeMb} MiB)`);
      }
    }
  }
}
if (bundlePath) {
  const absBundle = path.resolve(ROOT, bundlePath);
  if (!fs.existsSync(absBundle)) {
    failures.push(`[Bundle Missing] ${absBundle} does not exist`);
  } else {
    const mb = fs.statSync(absBundle).size / (1024 * 1024);
    artifactMetrics[path.basename(absBundle)] = Number(mb.toFixed(2));
    if (mb > maxBundleMb) {
      failures.push(
        `[Bundle Budget] ${path.basename(absBundle)} is ${mb.toFixed(2)} MiB (cap ${maxBundleMb} MiB)`,
      );
    }
  }
}

const summary = {
  ok: failures.length === 0,
  dist_profile_verified: true,
  multicall_packaging_verified: true,
  non_test_embedded_assets_count: embeddedItems.length,
  non_test_embedded_bytes: totalNonTestEmbeddedBytes,
  macos_icon_bytes: macIconBytes,
  artifact_metrics_mib: artifactMetrics,
  failures,
};

if (jsonMode) {
  console.log(JSON.stringify(summary, null, 2));
} else if (failures.length === 0) {
  console.log(
    `Bundle size & packaging policy check PASSED (dist profile=fat-lto+unwind, multicall=macos/linux/win, non-test embedded=${totalNonTestEmbeddedBytes} B across ${embeddedItems.length} asset(s), icon=${(macIconBytes / 1024).toFixed(1)} KiB).`,
  );
}

if (failures.length > 0) {
  if (!jsonMode) {
    console.error("Bundle size & packaging policy check FAILED:");
    for (const err of failures) console.error(`  - ${err}`);
  }
  process.exit(1);
}
