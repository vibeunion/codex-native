#!/usr/bin/env bun
import path from "node:path";
import {
  CONDITIONS,
  createDirectoryExclusive,
  loadCapture,
  parseArgs,
  pixelMetrics,
  readJson,
  writeComparisonImages,
  writeReport,
} from "./lib.mjs";

export async function compare(contractPath, referencePath, candidatePath, outputPath) {
  await createDirectoryExclusive(outputPath);
  const report = {
    status: "BLOCKED",
    scope: "one screenshot; no interaction or whole-product parity",
  };
  try {
    const contract = await readJson(contractPath);
    if (contract.schema_version !== 1) throw new Error("invalid contract schema");
    const referenceResult = await loadCapture(referencePath, "reference", contract);
    const candidateResult = await loadCapture(candidatePath, "candidate", contract);
    if (referenceResult.imagePath === candidateResult.imagePath) {
      throw new Error("reference and candidate must be independent captures");
    }
    const mismatch = CONDITIONS.filter((key) =>
      JSON.stringify(referenceResult.capture[key]) !== JSON.stringify(candidateResult.capture[key]));
    if (mismatch.length > 0) {
      throw new Error(`capture conditions differ: ${mismatch.join(", ")}`);
    }
    if (referenceResult.screenshot.width !== candidateResult.screenshot.width ||
        referenceResult.screenshot.height !== candidateResult.screenshot.height) {
      throw new Error("reference and candidate image dimensions differ");
    }
    const { metrics, maximum } = pixelMetrics(referenceResult.screenshot, candidateResult.screenshot);
    report.status = metrics.changed_pixels === 0 ? "PASS_EXACT_FRAME" : "FAIL_PIXELS";
    report.metrics = metrics;
    report.reference = referenceResult.capture;
    report.candidate = candidateResult.capture;
    await writeComparisonImages(outputPath, referenceResult.screenshot, candidateResult.screenshot, maximum);
  } catch (error) {
    if (error instanceof Error) report.reason = error.message;
    else report.reason = String(error);
  }
  await writeReport(outputPath, report);
  return report;
}

if (import.meta.main) {
  try {
    const args = parseArgs(process.argv.slice(2));
    for (const key of ["contract", "reference", "candidate", "output"]) {
      if (!args[key]) throw new Error(`Missing --${key.replaceAll("_", "-")}`);
    }
    const report = await compare(
      path.resolve(args.contract),
      path.resolve(args.reference),
      path.resolve(args.candidate),
      path.resolve(args.output),
    );
    console.log(JSON.stringify(report, null, 2));
    process.exit({ PASS_EXACT_FRAME: 0, FAIL_PIXELS: 1, BLOCKED: 2 }[report.status]);
  } catch (error) {
    if (error?.code === "EEXIST") {
      console.error("Output directory already exists; use a new directory");
    } else {
      console.error(error instanceof Error ? error.message : String(error));
    }
    process.exit(2);
  }
}
