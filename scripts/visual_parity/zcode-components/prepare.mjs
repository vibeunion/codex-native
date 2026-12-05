#!/usr/bin/env bun
import path from "node:path";
import { cp, mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { $ } from "zx";

const PIN = "3c5b227649371507ddc4eb46ac5133afe6db1cab";
const reference = path.resolve(process.argv[2] ?? "");
if (!reference || reference === path.resolve(".")) {
  console.error("Expected a reference checkout path");
  process.exit(2);
}
const { stdout } = await $`git -C ${reference} rev-parse HEAD`;
const head = stdout.trim();
if (head !== PIN) {
  console.error(`Expected ${PIN}; found ${head}`);
  process.exit(2);
}
const source = path.dirname(fileURLToPath(import.meta.url));
const root = path.dirname(source);
const target = path.join(reference, ".native-parity");
for (const name of [
  "index.html",
  "controls.html",
  "vite.config.ts",
  "src/main.tsx",
  "src/controls.tsx",
  "src/controls.css",
]) {
  const destination = path.join(target, name);
  await mkdir(path.dirname(destination), { recursive: true });
  await cp(path.join(source, name), destination);
}
await cp(path.join(root, "fixtures/multi-agent-running.json"), path.join(target, "src/fixture.json"));
await cp(path.join(root, "fixtures/multi-agent.json"), path.join(target, "src/completed.json"));
await cp(path.join(root, "fixtures/user-message.json"), path.join(target, "src/user-message.json"));
console.log(`Staged ${target}`);
console.log("From the reference checkout: node_modules/.bin/vite --config .native-parity/vite.config.ts --host 127.0.0.1");
