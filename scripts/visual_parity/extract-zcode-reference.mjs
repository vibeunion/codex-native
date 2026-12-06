#!/usr/bin/env bun
import path from "node:path";
import { readFile } from "node:fs/promises";
import { $ } from "zx";
import {
  cssBlock,
  cssVariables,
  parseArgs,
  resolveToken,
  sha256,
  writeJsonExclusive,
} from "./lib.mjs";

export async function extract(sourcePath) {
  const source = path.resolve(sourcePath);
  const { stdout } = await $`git -C ${source} rev-parse HEAD`;
  const commit = stdout.trim();
  const packageJson = JSON.parse(await readFile(path.join(source, "package.json"), "utf8"));
  const css = await readFile(path.join(source, "packages/ui/src/styles.css"), "utf8");
  const root = {
    ...cssVariables(cssBlock(css, ":root")),
    ...cssVariables(cssBlock(css, "@theme")),
  };
  const theme = {
    ...root,
    ...cssVariables(cssBlock(css, ".theme-zai-light")),
  };
  const dark = {
    ...root,
    ...cssVariables(cssBlock(css, ".theme-zai-dark")),
  };
  const token = (variables, name) => resolveToken(variables[name], variables);
  return {
    schema_version: 1,
    source: "zai-org/ZCode",
    commit,
    version: packageJson.version ?? null,
    license: "Apache-2.0",
    license_sha256: await sha256(path.join(source, "LICENSE")),
    ui_source: "packages/ui/src/styles.css",
    desktop_source: "packages/desktop",
    tokens: {
      font_size: theme["--ui-font-size"] ?? null,
      light_background: token(theme, "--color-background"),
      light_sidebar: token(theme, "--color-sidebar"),
      light_panel: token(theme, "--color-panel"),
      light_border: token(theme, "--color-border"),
      light_selected: token(theme, "--color-selected"),
      light_primary: token(theme, "--color-primary"),
      light_foreground: token(theme, "--color-foreground"),
      light_input: token(theme, "--color-input"),
      light_focus: token(theme, "--color-input-border-focused"),
      dark_background: token(dark, "--color-background"),
      dark_sidebar: token(dark, "--color-sidebar"),
      dark_panel: token(dark, "--color-panel"),
      dark_border: token(dark, "--color-border"),
      dark_selected: token(dark, "--color-selected"),
      dark_primary: token(dark, "--color-primary"),
      dark_foreground: token(dark, "--color-foreground"),
      dark_input: token(dark, "--color-input"),
      dark_focus: token(dark, "--color-input-border-focused"),
      settings_sidebar_wide: "268px",
      settings_sidebar_compact: "68px",
      settings_header: "48px",
      settings_control: "32px",
      settings_radius: "12px",
    },
    implementation: {
      target: "codex-native/crates/cnx-desktop",
      renderer: "GPUI native; no copied React/Electron runtime",
      codex_behavior_reference: "local reverse contract and captured Codex 21477 frames",
    },
  };
}

if (import.meta.main) {
  try {
    const args = parseArgs(process.argv.slice(2));
    if (!args.source || !args.output) throw new Error("Missing --source or --output");
    const result = await extract(args.source);
    await writeJsonExclusive(path.resolve(args.output), result);
    console.log(JSON.stringify(result, null, 2));
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(2);
  }
}
