// Automated end-to-end UI tour orchestrator for codex-native Desktop + cnx-relayd + Mobile PWA.
// Usage (offline mock): NODE_PATH=/opt/homebrew/lib/node_modules node scripts/e2e-full-tour.mjs
// Usage (live LLM):     CNX_LIVE_API_KEY=... CNX_LIVE_API_BASE=... NODE_PATH=/opt/homebrew/lib/node_modules node scripts/e2e-full-tour.mjs

import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

function loadPlaywright() {
  const req = createRequire(import.meta.url);
  const candidates = [
    "playwright",
    process.env.NODE_PATH ? path.join(process.env.NODE_PATH, "playwright") : null,
    "/opt/homebrew/lib/node_modules/playwright",
    "/usr/local/lib/node_modules/playwright",
  ].filter(Boolean);
  for (const spec of candidates) {
    try {
      return req(spec);
    } catch {}
  }
  throw new Error(
    "Cannot find 'playwright'; install locally (`npm i -D playwright`) or globally.",
  );
}

const { chromium } = loadPlaywright();

import { runDesktopFeatureChecks } from "./e2e/desktop-checks.mjs";
import { runMobilePwaChecks } from "./e2e/mobile-checks.mjs";
import {
  createIsolatedSandbox,
  launchIsolatedDesktop,
  launchRelayDaemon,
  stopProcess,
} from "./e2e/sandbox.mjs";
import { DesktopUiDriverClient } from "./e2e/ui-driver-client.mjs";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "..");

function resolveChromiumBinary() {
  if (
    process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH &&
    fs.existsSync(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH)
  ) {
    return process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH;
  }
  const roots = [
    path.join(os.homedir(), "Library", "Caches", "ms-playwright"),
    path.join(os.homedir(), ".cache", "ms-playwright"),
  ];
  for (const root of roots) {
    if (!fs.existsSync(root)) continue;
    const dirs = fs
      .readdirSync(root)
      .filter((d) => d.startsWith("chromium"))
      .sort()
      .reverse();
    for (const dir of dirs) {
      for (const rel of [
        ["chrome-headless-shell-mac-arm64", "chrome-headless-shell"],
        ["chrome-headless-shell-linux64", "chrome-headless-shell"],
      ]) {
        const candidate = path.join(root, dir, ...rel);
        if (fs.existsSync(candidate)) return candidate;
      }
    }
  }
  return undefined;
}

function buildLiveProviderConfig() {
  const secret = (process.env.CNX_LIVE_API_KEY || "").trim();
  const rawBase = (process.env.CNX_LIVE_API_BASE || "").trim().replace(/\/+$/, "");
  if (!secret || !rawBase) {
    return { enabled: false };
  }
  const canonicalBase = rawBase.replace(/\/chat\/completions$/i, "");
  const altApiBase =
    (process.env.CNX_LIVE_ALT_API_BASE || "").trim() ||
    `${canonicalBase}/chat/completions`;
  return {
    enabled: true,
    secret,
    channelName: (process.env.CNX_LIVE_CHANNEL_NAME || "SenseNova").trim(),
    apiBase: canonicalBase,
    altApiBase,
    model: (process.env.CNX_LIVE_MODEL || "sensenova-6.8-flash-lite").trim(),
  };
}

async function main() {
  const startedAt = Date.now();
  const checks = [];
  const screenshots = [];
  const liveCfg = buildLiveProviderConfig();

  const recordCheck = async (id, title, fn) => {
    const t0 = Date.now();
    const detail = await fn();
    const elapsedMs = Date.now() - t0;
    checks.push({ id, title, status: "PASS", elapsedMs, detail: detail || {} });
    console.log(`✅ [PASS] ${id} · ${title} (${elapsedMs}ms)`);
    return detail;
  };

  const sb = createIsolatedSandbox(REPO_ROOT);
  const desktopBin =
    process.env.CNX_DESKTOP_BIN ||
    path.join(REPO_ROOT, "target", "debug", "codex-native");
  const relayBin =
    process.env.CNX_RELAYD_BIN ||
    path.join(REPO_ROOT, "target", "debug", "cnx-relayd");
  assert.ok(fs.existsSync(desktopBin), `Missing desktop binary: ${desktopBin}`);
  assert.ok(fs.existsSync(relayBin), `Missing relay binary: ${relayBin}`);

  const basePort = 18900 + Math.floor(Math.random() * 600);
  const relayPort = basePort;
  const gatewayPort = basePort + 1;
  const loopbackHost = "127.0.0.1";
  const relayAddr = `${loopbackHost}:${relayPort}`;
  const relayHttpUrl = ["http:", "", relayAddr].join("/");
  const adminSecret = `adm_${crypto.randomBytes(12).toString("hex")}`;
  const uiSecret = `ui_${crypto.randomBytes(12).toString("hex")}`;

  let relayProc = null;
  let desktopProc = null;
  let browser = null;

  const captureDesktopShot = async (driver, slug, label) => {
    const filePath = path.join(sb.reportDir, `${slug}.png`);
    try {
      const meta = await driver.call("ui/screenshot", {
        path: filePath,
        max_edge: 1600,
        settle_ms: 220,
      });
      screenshots.push({
        slug,
        surface: "desktop",
        label,
        path: filePath,
        width: meta.width,
        height: meta.height,
        bytes: meta.byte_len,
      });
    } catch (err) {
      screenshots.push({
        slug,
        surface: "desktop",
        label,
        path: null,
        note: `Desktop screen capture unavailable: ${err.message}`,
      });
    }
  };

  const captureMobileShot = async (page, slug, label) => {
    const filePath = path.join(sb.reportDir, `${slug}.png`);
    await page.screenshot({ path: filePath, fullPage: false });
    const stat = fs.statSync(filePath);
    screenshots.push({
      slug,
      surface: "mobile-pwa",
      label,
      path: filePath,
      width: 393,
      height: 852,
      bytes: stat.size,
    });
  };

  try {
    relayProc = launchRelayDaemon({
      relayBin,
      relayDir: sb.relayDir,
      bindAddr: relayAddr,
      adminSecret,
    });
    desktopProc = launchIsolatedDesktop({
      desktopBin,
      wsDir: sb.wsDir,
      homeDir: sb.homeDir,
      stateDir: sb.stateDir,
      uiSockPath: sb.uiSockPath,
      uiSecret,
    });

    const driver = new DesktopUiDriverClient({
      socketPath: sb.uiSockPath,
      authToken: uiSecret,
    });

    const { proLicense, trialLicense, relayPairingUrl } =
      await runDesktopFeatureChecks({
        driver,
        sb,
        relayHttpUrl,
        gatewayPort,
        adminSecret,
        liveCfg,
        recordCheck,
        captureDesktopShot,
      });

    const executablePath = resolveChromiumBinary();
    const chromiumArgs =
      process.platform === "darwin"
        ? ["--single-process", "--no-zygote", "--disable-gpu", "--no-sandbox"]
        : ["--disable-gpu", "--no-sandbox"];
    browser = await chromium.launch({
      headless: true,
      args: chromiumArgs,
      ...(executablePath ? { executablePath } : {}),
    });

    await runMobilePwaChecks({
      browser,
      driver,
      sb,
      relayHttpUrl,
      adminSecret,
      proLicense,
      trialLicense,
      relayPairingUrl,
      liveCfg,
      recordCheck,
      captureMobileShot,
      captureDesktopShot,
    });

    await driver.call("ui/navigate", {
      nav: "chat",
      show_settings: false,
      right_panel_visible: true,
      right_panel_tab: "diff",
    });
    const finalSnap = await driver.call("ui/snapshot");

    const totalElapsedMs = Date.now() - startedAt;
    const summary = {
      status: "ALL_PASSED",
      providerMode: liveCfg.enabled ? "live-llm" : "builtin-mock",
      providerEndpoint: liveCfg.enabled ? liveCfg.apiBase : "loopback-mock",
      providerModel: liveCfg.enabled ? liveCfg.model : "cnx-e2e-gpt-5.4",
      totalChecks: checks.length,
      passedChecks: checks.length,
      totalElapsedMs,
      mockProviderRequests: finalSnap.mock_provider_requests,
      reportDir: sb.reportDir,
      checks,
      screenshots,
    };

    fs.writeFileSync(
      path.join(sb.reportDir, "report.json"),
      JSON.stringify(summary, null, 2),
      "utf8",
    );

    await driver.call("ui/quit").catch(() => {});
    console.log(
      `\n🎉 E2E FULL TOUR COMPLETED (${summary.providerMode}): ${checks.length}/${checks.length} PASSED in ${(totalElapsedMs / 1000).toFixed(2)}s`,
    );
    console.log(`📂 Report & Screenshots: ${sb.reportDir}`);
  } finally {
    if (browser) {
      await browser.close().catch(() => {});
    }
    stopProcess(desktopProc);
    stopProcess(relayProc);
  }
}

main().catch((err) => {
  console.error("❌ E2E FULL TOUR FAILED:", err);
  process.exit(1);
});
