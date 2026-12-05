import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { mkdir, open, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { PNG } from "pngjs";

export const CONDITIONS = [
  "viewport",
  "scale",
  "theme",
  "locale",
  "state",
  "fixture_sha256",
  "platform",
  "crop",
];

export async function sha256(filePath) {
  const digest = createHash("sha256");
  for await (const chunk of createReadStream(filePath)) digest.update(chunk);
  return digest.digest("hex");
}

export async function readJson(filePath) {
  return JSON.parse(await readFile(filePath, "utf8"));
}

export async function writeJsonExclusive(filePath, value) {
  const handle = await open(filePath, "wx");
  try {
    await handle.writeFile(`${JSON.stringify(value, null, 2)}\n`);
  } finally {
    await handle.close();
  }
}

export function parseArgs(argv, { positional = 0 } = {}) {
  const values = {};
  const positionals = [];
  for (let index = 0; index < argv.length; index += 1) {
    const value = argv[index];
    if (value.startsWith("--")) {
      const key = value.slice(2).replaceAll("-", "_");
      const next = argv[index + 1];
      if (!next || next.startsWith("--")) throw new Error(`Missing value for --${key.replaceAll("_", "-")}`);
      values[key] = next;
      index += 1;
    } else {
      positionals.push(value);
    }
  }
  if (positionals.length < positional) throw new Error("Missing positional argument");
  return { ...values, positionals };
}

export async function createDirectoryExclusive(directory) {
  await mkdir(directory);
}

function assertDigest(value, field, role) {
  if (typeof value !== "string" || !/^[0-9a-f]{64}$/.test(value)) {
    throw new Error(`${role}: invalid ${field}`);
  }
}

export function decodePng(buffer) {
  return PNG.sync.read(buffer);
}

export function encodePng(image) {
  return PNG.sync.write(image);
}

export async function readPng(filePath) {
  return decodePng(await readFile(filePath));
}

export function isOpaque(image) {
  for (let index = 3; index < image.data.length; index += 4) {
    if (image.data[index] !== 255) return false;
  }
  return true;
}

export function toOpaque(image, matte = [255, 255, 255]) {
  const output = new PNG({ width: image.width, height: image.height });
  for (let offset = 0; offset < image.data.length; offset += 4) {
    const alpha = image.data[offset + 3] / 255;
    output.data[offset] = Math.round(image.data[offset] * alpha + matte[0] * (1 - alpha));
    output.data[offset + 1] = Math.round(image.data[offset + 1] * alpha + matte[1] * (1 - alpha));
    output.data[offset + 2] = Math.round(image.data[offset + 2] * alpha + matte[2] * (1 - alpha));
    output.data[offset + 3] = 255;
  }
  return output;
}

export function rgbImage(image) {
  const output = new PNG({ width: image.width, height: image.height });
  for (let offset = 0; offset < image.data.length; offset += 4) {
    output.data[offset] = image.data[offset];
    output.data[offset + 1] = image.data[offset + 1];
    output.data[offset + 2] = image.data[offset + 2];
    output.data[offset + 3] = 255;
  }
  return output;
}

export async function loadCapture(filePath, role, contract) {
  const capture = await readJson(filePath);
  if (capture.schema_version !== 1 || capture.role !== role) {
    throw new Error(`${role}: invalid schema or role`);
  }
  if (JSON.stringify(capture.reference) !== JSON.stringify(contract.reference)) {
    throw new Error(`${role}: reference identity differs from the pinned contract`);
  }
  if (capture.review_status !== "VERIFIED" || capture.reviewed_image_sha256 !== capture.image_sha256) {
    throw new Error(`${role}: screenshot state has not been visually verified`);
  }
  for (const field of [...CONDITIONS, "captured_at", "artifact_sha256", "image", "image_sha256"]) {
    if (!(field in capture) || capture[field] === null || capture[field] === "" ||
        (Array.isArray(capture[field]) && capture[field].length === 0)) {
      throw new Error(`${role}: missing ${field}`);
    }
  }
  for (const field of ["fixture_sha256", "artifact_sha256", "image_sha256"]) {
    assertDigest(capture[field], field, role);
  }
  if (role === "reference" && capture.artifact_sha256 !== contract.reference.asar_sha256) {
    throw new Error("reference: captured artifact is not the pinned app");
  }
  const imagePath = path.resolve(path.dirname(filePath), capture.image);
  if (await sha256(imagePath) !== capture.image_sha256) {
    throw new Error(`${role}: image hash mismatch`);
  }
  const screenshot = await readPng(imagePath);
  if (!isOpaque(screenshot)) throw new Error(`${role}: screenshot must be opaque`);
  const { viewport, scale } = capture;
  if (!Array.isArray(viewport) || viewport.length !== 2 ||
      viewport.some((number) => !Number.isInteger(number) || number <= 0) ||
      typeof scale !== "number" || !Number.isFinite(scale) || scale <= 0 ||
      !Number.isInteger(viewport[0] * scale) || !Number.isInteger(viewport[1] * scale)) {
    throw new Error(`${role}: invalid viewport or scale`);
  }
  if (screenshot.width !== viewport[0] * scale || screenshot.height !== viewport[1] * scale) {
    throw new Error(`${role}: PNG size does not match viewport × scale`);
  }
  return { capture, screenshot: rgbImage(screenshot), imagePath };
}

export function pixelMetrics(reference, candidate) {
  let changedPixels = 0;
  let channelError = 0;
  let maxChannelError = 0;
  let minX = reference.width;
  let minY = reference.height;
  let maxX = -1;
  let maxY = -1;
  const maximum = new PNG({ width: reference.width, height: reference.height });
  for (let y = 0; y < reference.height; y += 1) {
    for (let x = 0; x < reference.width; x += 1) {
      const offset = (y * reference.width + x) * 4;
      const red = Math.abs(reference.data[offset] - candidate.data[offset]);
      const green = Math.abs(reference.data[offset + 1] - candidate.data[offset + 1]);
      const blue = Math.abs(reference.data[offset + 2] - candidate.data[offset + 2]);
      const maximumChannel = Math.max(red, green, blue);
      maximum.data[offset] = maximumChannel;
      maximum.data[offset + 1] = maximumChannel;
      maximum.data[offset + 2] = maximumChannel;
      maximum.data[offset + 3] = 255;
      channelError += red + green + blue;
      maxChannelError = Math.max(maxChannelError, red, green, blue);
      if (maximumChannel !== 0) {
        changedPixels += 1;
        minX = Math.min(minX, x);
        minY = Math.min(minY, y);
        maxX = Math.max(maxX, x);
        maxY = Math.max(maxY, y);
      }
    }
  }
  return {
    metrics: {
      changed_pixels: changedPixels,
      changed_ratio: changedPixels / (reference.width * reference.height),
      mean_channel_error: channelError / (reference.width * reference.height * 3),
      max_channel_error: maxChannelError,
      difference_bounds: maxX < 0 ? null : [minX, minY, maxX + 1, maxY + 1],
    },
    maximum,
  };
}

export function blend(reference, candidate) {
  const output = new PNG({ width: reference.width, height: reference.height });
  for (let offset = 0; offset < output.data.length; offset += 4) {
    output.data[offset] = Math.round((reference.data[offset] + candidate.data[offset]) / 2);
    output.data[offset + 1] = Math.round((reference.data[offset + 1] + candidate.data[offset + 1]) / 2);
    output.data[offset + 2] = Math.round((reference.data[offset + 2] + candidate.data[offset + 2]) / 2);
    output.data[offset + 3] = 255;
  }
  return output;
}

export function differenceImage(reference, maximum) {
  const output = new PNG({ width: reference.width, height: reference.height });
  for (let offset = 0; offset < output.data.length; offset += 4) {
    if (maximum.data[offset] !== 0) {
      output.data[offset] = 255;
      output.data[offset + 1] = 0;
      output.data[offset + 2] = 110;
    } else {
      const gray = Math.round(
        reference.data[offset] * 0.299 +
        reference.data[offset + 1] * 0.587 +
        reference.data[offset + 2] * 0.114,
      );
      output.data[offset] = gray;
      output.data[offset + 1] = gray;
      output.data[offset + 2] = gray;
    }
    output.data[offset + 3] = 255;
  }
  return output;
}

export function htmlEscape(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

export async function writeComparisonImages(output, reference, candidate, maximum) {
  await writeFile(path.join(output, "reference.png"), encodePng(reference));
  await writeFile(path.join(output, "candidate.png"), encodePng(candidate));
  await writeFile(path.join(output, "overlay.png"), encodePng(blend(reference, candidate)));
  await writeFile(path.join(output, "difference.png"), encodePng(differenceImage(reference, maximum)));
}

export async function writeReport(output, report) {
  await writeFile(path.join(output, "report.json"), `${JSON.stringify(report, null, 2)}\n`);
  let images = "";
  if ("metrics" in report) {
    images = '<div class="pair"><img src="reference.png"><img id="candidate" src="candidate.png"></div>' +
      '<label>Candidate opacity <input type="range" min="0" max="100" value="50" ' +
      'oninput="document.getElementById(\'candidate\').style.opacity=this.value/100"></label>' +
      "<p>Pink marks every changed pixel. No resize, masking, or automatic registration.</p>" +
      '<img src="difference.png">';
  }
  const html = '<!doctype html><meta charset="utf-8"><title>Native visual comparison</title>' +
    '<style>body{font:14px system-ui;margin:24px;background:#eee}pre{white-space:pre-wrap}' +
    '.pair{position:relative;width:max-content}.pair #candidate{position:absolute;left:0;top:0;opacity:.5}' +
    'img{display:block}label{display:block;margin:20px 0}</style>' +
    `<h1>${htmlEscape(report.status)}</h1><pre>${htmlEscape(JSON.stringify(report, null, 2))}</pre>${images}`;
  await writeFile(path.join(output, "index.html"), html);
}

export function cssBlock(css, selector) {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return css.match(new RegExp(`${escaped}\\s*\\{(?<body>.*?)\\}`, "s"))?.groups.body ?? "";
}

export function cssVariables(body) {
  const variables = {};
  for (const match of body.matchAll(/^[ \t]*(--[\w-]+):\s*([^;]+);/gm)) {
    variables[match[1]] = match[2].trim();
  }
  return variables;
}

export function resolveToken(value, variables) {
  if (value === undefined || value === null) return null;
  const seen = new Set();
  let current = value;
  while (current.startsWith("var(")) {
    const match = current.match(/^var\((--[\w-]+)\)$/);
    if (!match || seen.has(match[1])) break;
    seen.add(match[1]);
    current = variables[match[1]] ?? current;
  }
  return current;
}
