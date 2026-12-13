import { readFile } from "node:fs/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";

const output = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public/generated/comrak-wasm");
const wasm = await import(pathToFileURL(path.join(output, "stage4_comrak.js")).href);
wasm.initSync({ module: await readFile(path.join(output, "stage4_comrak_bg.wasm")) });

for (const [source, expected, listItem = false] of [
  ["A paragraph.", true],
  ["First paragraph.\n\nSecond paragraph.", false],
  ["- first\n- second", true],
  ["- first\n- second", false, true],
  ["- first\n  - nested", true, true],
  ["- first\n  lazy continuation\n- second", true],
  ["| head |\n| --- |\n| cell |", true],
  ["- outer\n  - nested", true],
  ["~~~text\ncode\n~~~", true],
  ["---\nfixture: value\n---\n\nBody.", false],
]) {
  const actual = wasm.is_single_block(source, listItem);
  if (actual !== expected) {
    throw new Error(`Comrak WASM split check disagreed for ${JSON.stringify(source)}: ${actual}`);
  }
}
