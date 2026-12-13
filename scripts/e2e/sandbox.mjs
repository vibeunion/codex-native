// Isolated temporary workspace and local daemon lifecycle helpers for codex-native E2E runs.

import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  buildMultiSheetSampleXlsx,
  buildSample16kWav,
  buildSamplePng,
} from "./fixtures.mjs";

export function createIsolatedSandbox(repoRoot) {
  const sandboxRoot = fs.mkdtempSync(path.join(os.tmpdir(), "cnx-e2e-tour-"));
  const homeDir = path.join(sandboxRoot, "home");
  const stateDir = path.join(homeDir, ".local", "share", "codex-native");
  const wsDir = path.join(sandboxRoot, "workspace");
  const fixturesDir = path.join(sandboxRoot, "fixtures");
  const relayDir = path.join(sandboxRoot, "relay");
  const reportDir =
    process.env.CNX_E2E_REPORT_DIR || path.join(sandboxRoot, "report");

  for (const dir of [stateDir, wsDir, fixturesDir, relayDir, reportDir]) {
    fs.mkdirSync(dir, { recursive: true });
  }

  fs.mkdirSync(path.join(wsDir, "src"), { recursive: true });
  fs.mkdirSync(path.join(wsDir, "reports"), { recursive: true });

  fs.writeFileSync(
    path.join(wsDir, "AGENTS.md"),
    "# E2E Test Workspace\n\nFollow strict zero-trust safety and verify every step.\n",
    "utf8",
  );
  fs.writeFileSync(
    path.join(wsDir, "src", "lib.rs"),
    "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n",
    "utf8",
  );
  fs.writeFileSync(
    path.join(wsDir, "reports", "metrics.xlsx"),
    buildMultiSheetSampleXlsx(),
  );

  const gitEnv = {
    ...process.env,
    GIT_AUTHOR_NAME: "CNX E2E Bot",
    GIT_AUTHOR_EMAIL: "e2e@codex-native.local",
    GIT_COMMITTER_NAME: "CNX E2E Bot",
    GIT_COMMITTER_EMAIL: "e2e@codex-native.local",
  };
  execFileSync("git", ["init", "-b", "main"], { cwd: wsDir, env: gitEnv });
  execFileSync("git", ["add", "."], { cwd: wsDir, env: gitEnv });
  execFileSync("git", ["commit", "-m", "chore: initial isolated e2e fixture"], {
    cwd: wsDir,
    env: gitEnv,
  });

  // Unstaged diff lines for Desktop & Mobile Git Diff inspection
  fs.writeFileSync(
    path.join(wsDir, "src", "lib.rs"),
    "pub fn add(a: i32, b: i32) -> i32 {\n    a.saturating_add(b)\n}\n\npub fn relay_ready() -> bool {\n    true\n}\n",
    "utf8",
  );

  const wavPath = path.join(fixturesDir, "voice_sample.wav");
  const pngPath = path.join(fixturesDir, "arch_diagram.png");
  const dummyModelPath = path.join(fixturesDir, "ggml-base-mock.bin");
  const mockWhisperPath = path.join(
    repoRoot,
    "scripts",
    "e2e",
    "mock-whisper.sh",
  );

  fs.writeFileSync(wavPath, buildSample16kWav(360));
  fs.writeFileSync(pngPath, buildSamplePng(96, 96));
  fs.writeFileSync(dummyModelPath, Buffer.alloc(256, 0x42));

  return {
    sandboxRoot,
    homeDir,
    stateDir,
    wsDir,
    fixturesDir,
    relayDir,
    reportDir,
    wavPath,
    pngPath,
    dummyModelPath,
    mockWhisperPath,
    uiSockPath: path.join(sandboxRoot, "ui-test.sock"),
  };
}

export function launchRelayDaemon({ relayBin, relayDir, bindAddr, adminSecret }) {
  return spawn(relayBin, [], {
    cwd: relayDir,
    env: {
      ...process.env,
      RELAY_BIND_ADDR: bindAddr,
      RELAY_DB_PATH: path.join(relayDir, "cnx-relayd.db"),
      RELAY_ADMIN_TOKEN: adminSecret,
      RELAY_WAL_FLUSH_SECS: "2",
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
}

export function launchIsolatedDesktop({
  desktopBin,
  wsDir,
  homeDir,
  stateDir,
  uiSockPath,
  uiSecret,
}) {
  return spawn(desktopBin, [], {
    cwd: wsDir,
    env: {
      ...process.env,
      HOME: homeDir,
      CODEX_NATIVE_STATE_DIR: stateDir,
      CNX_DISABLE_SINGLE_INSTANCE_IPC: "1",
      CNX_UI_TEST_HEADLESS: process.env.CNX_UI_TEST_HEADLESS || "1",
      CNX_UI_TEST_SOCK: uiSockPath,
      CNX_UI_TEST_TOKEN: uiSecret,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
}

export function stopProcess(proc) {
  if (proc && proc.exitCode === null) {
    proc.kill("SIGTERM");
  }
}
