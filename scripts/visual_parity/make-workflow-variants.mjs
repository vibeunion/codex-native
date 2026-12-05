#!/usr/bin/env bun
import path from "node:path";
import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const ROOT = path.dirname(fileURLToPath(import.meta.url));
const FIXTURES = path.join(ROOT, "fixtures");
const BASE = JSON.parse(await readFile(path.join(FIXTURES, "multi-agent.json"), "utf8"));

async function writeVariant(name, snapshot) {
  snapshot.title = `${snapshot.title} · ${name}`;
  snapshot.delivery = "仅用于检查多 Agent 状态布局，不代表真实 Agent 执行结果。";
  for (const stage of snapshot.stages) {
    const observed = stage.nodes.filter((node) => node.status !== "waiting").length;
    const settled = stage.nodes.filter((node) =>
      ["completed", "failed", "interrupted"].includes(node.status)).length;
    stage.progress = observed ? { settled, observed } : null;
  }
  await writeFile(path.join(FIXTURES, `multi-agent-${name}.json`), `${JSON.stringify(snapshot, null, 2)}\n`);
}

function running() {
  const value = structuredClone(BASE);
  value.status = "running";
  value.stages.forEach((stage, stageIndex) => {
    stage.status = stageIndex === 0 ? "running" : "waiting";
    stage.nodes.forEach((node, nodeIndex) => {
      node.status = stageIndex === 0 ? (nodeIndex < 2 ? "running" : "completed") : "waiting";
    });
  });
  value.changes = [];
  return value;
}

function failed() {
  const value = running();
  value.status = "failed";
  value.stages[0].status = "completed";
  value.stages[0].nodes.forEach((node) => { node.status = "completed"; });
  value.stages[1].status = "failed";
  value.stages[1].nodes[0].status = "failed";
  value.stages[1].nodes[0].detail = "离线样例：模拟 Agent 失败状态。";
  return value;
}

function interrupted() {
  const value = running();
  value.status = "interrupted";
  value.stages[0].status = "interrupted";
  value.stages[0].nodes[0].status = "completed";
  value.stages[0].nodes[1].status = "interrupted";
  return value;
}

await writeVariant("running", running());
await writeVariant("failed", failed());
await writeVariant("interrupted", interrupted());
