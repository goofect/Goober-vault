#!/usr/bin/env node
// Stage 4 spike runner (7.1). From app/:
//   node spikes/stage-4/run.mjs            build, bench, then run the harness in the Tauri app
//   node spikes/stage-4/run.mjs --browser  build, bench, then serve the harness for any browser
// Results land in spikes/stage-4/results/; the ledger is docs/spikes/stage-4-editor.md.
// Needs ~/.cargo/bin with the wasm32-unknown-unknown target and wasm-bindgen-cli 0.2.130.

import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdirSync, statSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { homedir } from "node:os";

const here = dirname(fileURLToPath(import.meta.url));
const app = join(here, "..", "..");
const results = join(here, "results");
const crate = join(here, "comrak-wasm");
const env = { ...process.env, PATH: `${join(homedir(), ".cargo", "bin")}:${process.env.PATH}` };
const run = (cmd, args, cwd) => execFileSync(cmd, args, { cwd, env, stdio: ["ignore", "pipe", "inherit"] }).toString();

mkdirSync(results, { recursive: true });

// 1. Fixtures for the native bench (the same text the harness generates).
const { largeNote, SLICES } = await import("./fixtures.ts");
const largePath = join(results, "large-note.md");
const slicesPath = join(results, "slices.tsv");
writeFileSync(largePath, largeNote());
writeFileSync(slicesPath, Object.entries(SLICES).map(([name, text]) => `${name}\t${text.replace(/\n/g, "\\n")}`).join("\n"));

// 2. Comrak to WASM (D16).
console.log("Building Comrak for wasm32…");
run("cargo", ["build", "--release", "--target", "wasm32-unknown-unknown", "--lib"], crate);
run("wasm-bindgen", [
  "--target", "web",
  "--out-dir", join(here, "pkg"),
  join(crate, "target", "wasm32-unknown-unknown", "release", "stage4_comrak.wasm"),
], crate);
const wasmFile = join(here, "pkg", "stage4_comrak_bg.wasm");

// 3. Native timings: the IPC side's parse cost and the LiveDoc reparse.
console.log("Native bench…");
run("cargo", ["build", "--release", "--bin", "native_bench"], crate);
const native = JSON.parse(run(join(crate, "target", "release", "native_bench"), [largePath, slicesPath], crate));

// 4. Parser sizes: the Lezer Markdown parser with GFM, minified, against the WASM.
console.log("Measuring parser bundle sizes…");
const { build } = await import("vite");
const entry = join(results, "lezer-entry.js");
writeFileSync(entry, 'import { parser, GFM } from "@lezer/markdown";\nexport default parser.configure(GFM);\n');
const output = await build({
  root: app,
  logLevel: "silent",
  configFile: false,
  build: { write: false, lib: { entry, formats: ["es"], fileName: "lezer" }, minify: true },
});
const chunks = (Array.isArray(output) ? output[0] : output).output.filter((o) => o.type === "chunk");
const lezerCode = chunks.map((c) => c.code).join("");
const wasmBytes = statSync(wasmFile).size;
const sizes = {
  lezer_markdown_gfm_min_bytes: Buffer.byteLength(lezerCode),
  lezer_markdown_gfm_min_gzip_bytes: gzipSync(lezerCode).length,
  comrak_wasm_bytes: wasmBytes,
};
writeFileSync(join(results, "native.json"), JSON.stringify({ native, sizes, platform: process.platform, arch: process.arch }, null, 2));
console.log(JSON.stringify({ native, sizes }, null, 2));

// 5. The harness in a real WebView.
const browser = process.argv.includes("--browser");
const resultFile = join(results, browser ? "browser.json" : "tauri-webview.json");
const startedAt = Date.now();
const child = browser
  ? spawn("npx", ["vite", "--config", "spikes/stage-4/vite.config.ts"], { cwd: app, env, stdio: "inherit", detached: true })
  : spawn("npx", ["tauri", "dev", "--config", "spikes/stage-4/tauri.spike.json"], { cwd: app, env, stdio: "inherit", detached: true });
if (browser) console.log("Open http://localhost:1420/spikes/stage-4/index.html?engine=<name> in each browser; Ctrl-C when done.");

const stop = () => {
  try {
    process.kill(-child.pid, "SIGTERM");
  } catch {}
};
process.on("SIGINT", () => (stop(), process.exit(130)));

if (!browser) {
  const deadline = Date.now() + 15 * 60_000;
  while (Date.now() < deadline) {
    if (existsSync(resultFile) && statSync(resultFile).mtimeMs > startedAt) break;
    await new Promise((resolve) => setTimeout(resolve, 1000));
  }
  stop();
  if (!existsSync(resultFile) || statSync(resultFile).mtimeMs <= startedAt) {
    console.error("The harness did not report within 15 minutes.");
    process.exit(1);
  }
  console.log(`Results: ${resultFile}`);
  process.exit(0);
}
