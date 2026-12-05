#!/usr/bin/env bun
import path from "node:path";
import { readFile } from "node:fs/promises";
import { $ } from "zx";
import {
  parseArgs,
  readJson,
  sha256,
  writeJsonExclusive,
} from "./lib.mjs";

export async function probe(appPath, contractPath) {
  const { stdout } = await $`plutil -convert json -o - -- ${path.join(appPath, "Contents/Info.plist")}`;
  const plist = JSON.parse(stdout);
  const installed = {
    bundle_id: plist.CFBundleIdentifier,
    version: plist.CFBundleShortVersionString,
    build: String(plist.CFBundleVersion),
    asar_sha256: await sha256(path.join(appPath, "Contents/Resources/app.asar")),
  };
  const pinned = (await readJson(contractPath)).reference;
  return {
    checked_at: new Date().toISOString(),
    status: JSON.stringify(installed) === JSON.stringify(pinned)
      ? "IDENTITY_MATCH"
      : "BLOCKED_REFERENCE_MISMATCH",
    installed,
    pinned,
    scope: "bundle identity only; no pixel or interaction acceptance",
  };
}

if (import.meta.main) {
  try {
    const args = parseArgs(process.argv.slice(2));
    for (const key of ["app", "contract", "output"]) {
      if (!args[key]) throw new Error(`Missing --${key.replaceAll("_", "-")}`);
    }
    const report = await probe(path.resolve(args.app), path.resolve(args.contract));
    await writeJsonExclusive(path.resolve(args.output), report);
    console.log(JSON.stringify(report, null, 2));
    process.exit(report.status === "IDENTITY_MATCH" ? 0 : 2);
  } catch (error) {
    const report = { status: "BLOCKED", reason: error instanceof Error ? error.message : String(error) };
    if (process.argv.includes("--output")) {
      const args = parseArgs(process.argv.slice(2));
      await writeJsonExclusive(path.resolve(args.output), report);
    }
    console.log(JSON.stringify(report, null, 2));
    process.exit(2);
  }
}
