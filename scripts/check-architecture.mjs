#!/usr/bin/env node
/**
 * Automated Crate Boundary, UI Layering & Zero-WebView Architecture Gate.
 * Reads `architecture-policy.toml` and audits all workspace `Cargo.toml` files,
 * `Cargo.lock`, and L0 Rust sources with zero external npm dependencies.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const POLICY_PATH = path.join(ROOT, "architecture-policy.toml");

function parsePolicyToml(raw) {
  const sections = {};
  let currentSection = "";
  let activeKey = null;
  let listBuf = [];

  for (const rawLine of raw.split(/\r?\n/)) {
    const line = rawLine.replace(/#.*$/, "").trim();
    if (!line) continue;

    if (activeKey) {
      if (line.includes("]")) {
        const before = line.slice(0, line.indexOf("]"));
        for (const m of before.matchAll(/"([^"]+)"/g)) listBuf.push(m[1]);
        sections[currentSection][activeKey] = listBuf;
        activeKey = null;
        listBuf = [];
      } else {
        for (const m of line.matchAll(/"([^"]+)"/g)) listBuf.push(m[1]);
      }
      continue;
    }

    const secMatch = line.match(/^\[([A-Za-z0-9_.-]+)\]$/);
    if (secMatch) {
      currentSection = secMatch[1];
      sections[currentSection] ??= {};
      continue;
    }

    const kvMatch = line.match(/^([A-Za-z0-9_-]+)\s*=\s*\[(.*)$/);
    if (kvMatch && currentSection) {
      const key = kvMatch[1];
      const rest = kvMatch[2];
      const items = [];
      for (const m of rest.matchAll(/"([^"]+)"/g)) items.push(m[1]);
      if (rest.includes("]")) {
        sections[currentSection][key] = items;
      } else {
        activeKey = key;
        listBuf = items;
      }
    }
  }
  return sections;
}

function parseCargoDependencies(tomlText) {
  const deps = new Set();
  let inDepsSection = false;
  for (const rawLine of tomlText.split(/\r?\n/)) {
    const line = rawLine.replace(/#.*$/, "").trim();
    if (!line) continue;
    if (line.startsWith("[")) {
      inDepsSection =
        /^\[(?:(?:dev-|build-)?dependencies|target\.[^\]]+\.(?:dev-|build-)?dependencies)\]$/.test(
          line,
        );
      continue;
    }
    if (!inDepsSection) continue;
    const m = line.match(/^([A-Za-z0-9_-]+)\s*=/);
    if (m) deps.add(m[1]);
  }
  return deps;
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

const policy = parsePolicyToml(fs.readFileSync(POLICY_PATH, "utf8"));
const l0 = new Set(policy.layers?.l0_foundation ?? []);
const l1 = new Set(policy.layers?.l1_runtime ?? []);
const l2 = new Set(policy.layers?.l2_apps ?? []);
const allClassified = new Set([...l0, ...l1, ...l2]);

const uiCrates = new Set(policy.ui_boundary?.ui_crates ?? []);
const uiAllowedInternal = new Set(policy.ui_boundary?.allowed_internal_deps ?? []);
const uiForbiddenDirect = new Set(policy.ui_boundary?.forbidden_direct_deps ?? []);
const forbiddenWebView = new Set(policy.zero_webview?.forbidden_crates ?? []);
const l0ForbiddenTokens = policy.domain_purity?.l0_forbidden_tokens ?? [];

const failures = [];
const cratesDir = path.join(ROOT, "crates");
const crateDirs = fs
  .readdirSync(cratesDir, { withFileTypes: true })
  .filter((d) => d.isDirectory())
  .map((d) => d.name)
  .sort();

for (const crateName of crateDirs) {
  if (!allClassified.has(crateName)) {
    failures.push(`Unclassified workspace crate '${crateName}' missing from architecture-policy.toml`);
  }
  const cargoPath = path.join(cratesDir, crateName, "Cargo.toml");
  if (!fs.existsSync(cargoPath)) continue;
  const deps = parseCargoDependencies(fs.readFileSync(cargoPath, "utf8"));

  for (const dep of deps) {
    if (forbiddenWebView.has(dep)) {
      failures.push(`[Zero-WebView] ${crateName}/Cargo.toml depends on banned WebView crate '${dep}'`);
    }
    if (l0.has(crateName) && (l1.has(dep) || l2.has(dep))) {
      failures.push(
        `[L0 Upward Dependency] L0 crate '${crateName}' must not depend on L1/L2 crate '${dep}'`,
      );
    }
    if (l1.has(crateName) && l2.has(dep)) {
      failures.push(
        `[L1 Upward Dependency] L1 crate '${crateName}' must not depend on L2 crate '${dep}'`,
      );
    }
    if (uiCrates.has(crateName)) {
      if (uiForbiddenDirect.has(dep)) {
        failures.push(
          `[UI Layer Bypass] UI crate '${crateName}' must not directly depend on low-level driver '${dep}'`,
        );
      }
      if (dep.startsWith("cnx-") && !uiAllowedInternal.has(dep)) {
        failures.push(
          `[UI Internal Whitelist] UI crate '${crateName}' depends on non-whitelisted internal crate '${dep}'`,
        );
      }
    }
  }

  // Domain-purity scan across L0 `src/` files
  if (l0.has(crateName) && l0ForbiddenTokens.length > 0) {
    const srcFiles = walkRsFiles(path.join(cratesDir, crateName, "src"));
    for (const file of srcFiles) {
      const content = fs.readFileSync(file, "utf8");
      for (const tok of l0ForbiddenTokens) {
        if (content.includes(tok)) {
          failures.push(
            `[L0 Domain Purity] ${path.relative(ROOT, file)} references domain token '${tok}'`,
          );
        }
      }
    }
  }
}

// Audit Cargo.lock for any transitive WebView runtime crates
const lockPath = path.join(ROOT, "Cargo.lock");
if (fs.existsSync(lockPath)) {
  const lockRaw = fs.readFileSync(lockPath, "utf8");
  for (const m of lockRaw.matchAll(/^\[\[package\]\]\s*\nname\s*=\s*"([^"]+)"/gm)) {
    const pkg = m[1];
    if (forbiddenWebView.has(pkg)) {
      failures.push(`[Zero-WebView Lockfile] Cargo.lock contains banned WebView package '${pkg}'`);
    }
  }
}

if (failures.length > 0) {
  console.error("Architecture policy check FAILED:");
  for (const err of failures) {
    console.error(`  - ${err}`);
  }
  process.exit(1);
}

console.log(
  `Architecture policy check PASSED (${crateDirs.length} crates: L0=${l0.size}, L1=${l1.size}, L2=${l2.size}; Zero-WebView & UI boundaries verified).`,
);
