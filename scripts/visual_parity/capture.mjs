#!/usr/bin/env bun
import path from "node:path";
import { copyFile, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { $ } from "zx";
import {
  createDirectoryExclusive,
  decodePng,
  encodePng,
  parseArgs,
  readJson,
  readPng,
  sha256,
  toOpaque,
  writeJsonExclusive,
} from "./lib.mjs";
import { probe } from "./probe-reference.mjs";

const ROOT = path.dirname(fileURLToPath(import.meta.url));

async function windowInfo(windowId) {
  const { stdout } = await $`swift ${path.join(ROOT, "window_info.swift")} ${windowId}`;
  return JSON.parse(stdout);
}

export async function capture(args) {
  const contract = await readJson(args.contract);
  const fixture = await readJson(args.fixture);
  for (const field of ["theme", "locale", "state"]) {
    const allowed = field === "state" ? contract.required_states : contract[`required_${field}s`];
    if (!allowed.includes(fixture[field])) throw new Error(`Fixture ${field} is not in the capture matrix`);
  }
  const before = await windowInfo(args.window_id);
  if (!before.visible) throw new Error("Target window is not on screen");
  let artifact;
  if (args.role === "reference") {
    const app = path.resolve(before.bundle_path);
    const identity = await probe(app, args.contract);
    if (identity.status !== "IDENTITY_MATCH") throw new Error("Window belongs to a different reference build");
    artifact = path.join(app, "Contents/Resources/app.asar");
  } else {
    if (!args.binary || path.resolve(before.executable) !== path.resolve(args.binary)) {
      throw new Error("Candidate window does not belong to the specified binary");
    }
    artifact = path.resolve(args.binary);
  }
  const digest = await sha256(artifact);
  await createDirectoryExclusive(args.output);
  const imagePath = path.join(args.output, "capture.png");
  await $`screencapture -x -o -l ${args.window_id} ${imagePath}`;
  const after = await windowInfo(args.window_id);
  if (JSON.stringify(before) !== JSON.stringify(after) || await sha256(artifact) !== digest) {
    throw new Error("Window geometry or artifact changed during capture; retry");
  }
  let image = await readPng(imagePath);
  const viewport = [before.bounds.Width, before.bounds.Height];
  const scale = image.width / viewport[0];
  if (image.height / viewport[1] !== scale) throw new Error("Screenshot and window aspect ratios differ");
  if (!image.data.every((value, index) => index % 4 !== 3 || value === 255)) {
    await copyFile(imagePath, path.join(args.output, "raw-window.png"));
    image = toOpaque(image);
    await Bun.write(imagePath, encodePng(image));
  }
  const metadata = {
    schema_version: 1,
    role: args.role,
    reference: contract.reference,
    viewport,
    scale,
    theme: fixture.theme,
    locale: fixture.locale,
    state: fixture.state,
    fixture_sha256: await sha256(args.fixture),
    platform: before.platform,
    crop: "window-no-shadow-white-matte",
    captured_at: new Date().toISOString(),
    artifact_sha256: digest,
    image: "capture.png",
    image_sha256: await sha256(imagePath),
    window: before,
    declarations: "theme, locale and state require visual review against fixture",
    review_status: "UNREVIEWED",
  };
  await writeJsonExclusive(path.join(args.output, "capture.json"), metadata);
  await Bun.write(path.join(args.output, "fixture.json"), await readFile(args.fixture));
  return metadata;
}

if (import.meta.main) {
  try {
    const parsed = parseArgs(process.argv.slice(2));
    for (const key of ["contract", "fixture", "window_id", "role", "output"]) {
      if (!parsed[key]) throw new Error(`Missing --${key.replaceAll("_", "-")}`);
    }
    if (!["reference", "candidate"].includes(parsed.role)) throw new Error("role must be reference or candidate");
    const result = await capture({
      ...parsed,
      window_id: Number(parsed.window_id),
      contract: path.resolve(parsed.contract),
      fixture: path.resolve(parsed.fixture),
      output: path.resolve(parsed.output),
      binary: parsed.binary ? path.resolve(parsed.binary) : undefined,
    });
    console.log(JSON.stringify(result, null, 2));
  } catch (error) {
    console.error(`BLOCKED: ${error instanceof Error ? error.message : String(error)}`);
    process.exit(2);
  }
}
