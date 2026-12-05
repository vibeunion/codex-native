#!/usr/bin/env bun
import path from "node:path";
import { readdir } from "node:fs/promises";
import { loadCapture, parseArgs, readJson, writeJsonExclusive } from "./lib.mjs";

export async function inventory(contractPath, capturesPath) {
  const contract = await readJson(contractPath);
  const rows = [];
  for (const state of contract.required_states) {
    for (const viewport of contract.required_viewports) {
      for (const theme of contract.required_themes) {
        for (const locale of contract.required_locales) {
          rows.push({ state, viewport, theme, locale, reference: [], candidate: [], status: "MISSING" });
        }
      }
    }
  }
  const rejected = [];
  const entries = (await readdir(capturesPath, { withFileTypes: true }))
    .filter((entry) => entry.isDirectory())
    .map((entry) => entry.name)
    .sort();
  for (const name of entries) {
    const filePath = path.join(capturesPath, name, "capture.json");
    try {
      const role = (await readJson(filePath)).role;
      if (!["reference", "candidate"].includes(role)) throw new Error("invalid role");
      const { capture } = await loadCapture(filePath, role, contract);
      if (capture.scale !== contract.default_scale) throw new Error("scale outside capture matrix");
      const row = rows.find((candidate) =>
        ["state", "viewport", "theme", "locale"].every((key) =>
          JSON.stringify(candidate[key]) === JSON.stringify(capture[key])));
      if (!row) throw new Error("measured conditions outside capture matrix");
      row[role].push(filePath);
    } catch (error) {
      rejected.push({ path: filePath, reason: error instanceof Error ? error.message : String(error) });
    }
  }
  for (const row of rows) {
    if (row.reference.length && row.candidate.length) row.status = "CAPTURED_BOTH_REQUIRES_COMPARISON";
    else if (row.reference.length) row.status = "REFERENCE_ONLY";
    else if (row.candidate.length) row.status = "CANDIDATE_ONLY";
  }
  return {
    status: "PARTIAL",
    reference: contract.reference,
    rows,
    rejected,
    scope: "capture coverage; comparison and action evidence are separate",
  };
}

if (import.meta.main) {
  try {
    const args = parseArgs(process.argv.slice(2));
    for (const key of ["contract", "captures", "output"]) {
      if (!args[key]) throw new Error(`Missing --${key.replaceAll("_", "-")}`);
    }
    const report = await inventory(path.resolve(args.contract), path.resolve(args.captures));
    await writeJsonExclusive(path.resolve(args.output), report);
    console.log(JSON.stringify({
      rows: report.rows.length,
      captured_reference_rows: report.rows.filter((row) => row.reference.length > 0).length,
      captured_candidate_rows: report.rows.filter((row) => row.candidate.length > 0).length,
      rejected: report.rejected.length,
    }));
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(2);
  }
}
