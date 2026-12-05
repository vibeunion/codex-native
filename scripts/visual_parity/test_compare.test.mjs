import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtemp, readFile, rm, unlink, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { PNG } from "pngjs";
import { compare } from "./compare.mjs";
import { sha256 } from "./lib.mjs";

const identity = { bundle_id: "com.example.reference", version: "1", build: "test", asar_sha256: "b".repeat(64) };
let root;
let contractPath;
let baseCapture;

function image(width = 4, height = 3, color = [255, 255, 255, 255]) {
  const png = new PNG({ width, height });
  for (let offset = 0; offset < png.data.length; offset += 4) {
    png.data[offset] = color[0];
    png.data[offset + 1] = color[1];
    png.data[offset + 2] = color[2];
    png.data[offset + 3] = color[3];
  }
  return png;
}

async function writeCapture(role, metadata = {}, png = image()) {
  const imageName = `${role}.png`;
  const imagePath = path.join(root, imageName);
  await writeFile(imagePath, PNG.sync.write(png));
  const capture = {
    ...structuredClone(baseCapture),
    ...metadata,
    role,
    image: imageName,
    image_sha256: await sha256(imagePath),
    review_status: "VERIFIED",
  };
  capture.reviewed_image_sha256 = capture.image_sha256;
  await writeFile(path.join(root, `${role}.json`), JSON.stringify(capture));
}

beforeEach(async () => {
  root = await mkdtemp(path.join(os.tmpdir(), "visual-parity-"));
  contractPath = path.join(root, "contract.json");
  await writeFile(contractPath, JSON.stringify({
    schema_version: 1,
    reference: identity,
    default_scale: 1,
    required_states: ["chat-empty"],
    required_viewports: [[4, 3]],
    required_themes: ["light", "dark"],
    required_locales: ["en-US"],
  }));
  baseCapture = {
    schema_version: 1,
    reference: identity,
    viewport: [4, 3],
    scale: 1,
    theme: "light",
    locale: "en-US",
    state: "chat-empty",
    fixture_sha256: "a".repeat(64),
    platform: "macOS-test",
    crop: "content",
    captured_at: "2026-10-24T00:00:00Z",
    artifact_sha256: identity.asar_sha256,
  };
  await writeCapture("reference");
  await writeCapture("candidate");
});

afterEach(async () => {
  await rm(root, { recursive: true, force: true });
});

describe("strict visual comparison", () => {
  test("accepts exact independent frames", async () => {
    const report = await compare(contractPath, path.join(root, "reference.json"), path.join(root, "candidate.json"), path.join(root, "report"));
    expect(report.status).toBe("PASS_EXACT_FRAME");
    expect(report.metrics.changed_pixels).toBe(0);
    expect(await Bun.file(path.join(root, "report/index.html")).exists()).toBe(true);
  });

  test("fails on one changed pixel", async () => {
    const changed = image();
    changed.data[(1 * 4 + 2) * 4] = 254;
    await writeCapture("candidate", {}, changed);
    const report = await compare(contractPath, path.join(root, "reference.json"), path.join(root, "candidate.json"), path.join(root, "report"));
    expect(report.status).toBe("FAIL_PIXELS");
    expect(report.metrics.changed_pixels).toBe(1);
    expect(report.metrics.difference_bounds).toEqual([2, 1, 3, 2]);
  });

  test("blocks a different pinned reference", async () => {
    await writeCapture("reference", { reference: { ...identity, build: "different-build" } });
    const report = await compare(contractPath, path.join(root, "reference.json"), path.join(root, "candidate.json"), path.join(root, "report"));
    expect(report.status).toBe("BLOCKED");
  });

  test("blocks different conditions", async () => {
    await writeCapture("candidate", { theme: "dark" });
    const report = await compare(contractPath, path.join(root, "reference.json"), path.join(root, "candidate.json"), path.join(root, "report"));
    expect(report.reason).toContain("theme");
  });

  test("does not resize frames", async () => {
    await writeCapture("candidate", {}, image(8, 6));
    const report = await compare(contractPath, path.join(root, "reference.json"), path.join(root, "candidate.json"), path.join(root, "report"));
    expect(report.reason).toContain("PNG size");
  });

  test("blocks modified image bytes", async () => {
    await writeFile(path.join(root, "candidate.png"), PNG.sync.write(image(4, 3, [0, 0, 0, 255])));
    const report = await compare(contractPath, path.join(root, "reference.json"), path.join(root, "candidate.json"), path.join(root, "report"));
    expect(report.reason).toContain("image hash mismatch");
  });

  test("blocks a missing baseline", async () => {
    await unlink(path.join(root, "reference.json"));
    const report = await compare(contractPath, path.join(root, "reference.json"), path.join(root, "candidate.json"), path.join(root, "report"));
    expect(report.status).toBe("BLOCKED");
    expect(await Bun.file(path.join(root, "report/difference.png")).exists()).toBe(false);
  });

  test("rejects using one image for both captures", async () => {
    const candidatePath = path.join(root, "candidate.json");
    const candidate = JSON.parse(await readFile(candidatePath, "utf8"));
    candidate.image = "reference.png";
    await writeFile(candidatePath, JSON.stringify(candidate));
    const report = await compare(contractPath, path.join(root, "reference.json"), candidatePath, path.join(root, "report"));
    expect(report.reason).toContain("independent");
  });

  test("blocks transparency", async () => {
    await writeCapture("candidate", {}, image(4, 3, [255, 255, 255, 0]));
    const report = await compare(contractPath, path.join(root, "reference.json"), path.join(root, "candidate.json"), path.join(root, "report"));
    expect(report.reason).toContain("opaque");
  });

  test("blocks unreviewed captures", async () => {
    const candidatePath = path.join(root, "candidate.json");
    const candidate = JSON.parse(await readFile(candidatePath, "utf8"));
    candidate.review_status = "UNREVIEWED";
    await writeFile(candidatePath, JSON.stringify(candidate));
    const report = await compare(contractPath, path.join(root, "reference.json"), candidatePath, path.join(root, "report"));
    expect(report.reason).toContain("visually verified");
  });

  test("does not overwrite an existing report", async () => {
    await compare(contractPath, path.join(root, "reference.json"), path.join(root, "candidate.json"), path.join(root, "report"));
    expect(compare(
      contractPath,
      path.join(root, "reference.json"),
      path.join(root, "candidate.json"),
      path.join(root, "report"),
    )).rejects.toThrow();
  });
});
