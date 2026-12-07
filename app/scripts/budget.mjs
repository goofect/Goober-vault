// Size budgets for the built frontend (run after `vite build`). Budgets are set from the
// current build and only ever lowered. KaTeX must stay in its own chunk, loaded only
// when a note has math.
import { readdirSync, readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";

const BUDGET = {
  entryJsGzip: 300_000, // bytes, gzipped: everything loaded before first paint
  entryCss: 60_000,
};

const dir = new URL("../dist/assets/", import.meta.url);
const files = readdirSync(dir);
const one = (re) => {
  const found = files.filter((f) => re.test(f));
  if (found.length !== 1) throw new Error(`expected one ${re}, found ${found.join(", ") || "none"}`);
  return readFileSync(new URL(found[0], dir));
};

const entry = one(/^index-.*\.js$/);
const css = one(/^index-.*\.css$/);
const failures = [];
const gz = gzipSync(entry).length;
if (gz > BUDGET.entryJsGzip) failures.push(`entry JS ${gz} B gzipped > ${BUDGET.entryJsGzip}`);
if (css.length > BUDGET.entryCss) failures.push(`entry CSS ${css.length} B > ${BUDGET.entryCss}`);
if (!files.some((f) => /^katex-.*\.js$/.test(f))) failures.push("KaTeX is not in its own chunk");
if (entry.includes("KaTeX parse error")) failures.push("KaTeX code is in the entry chunk");

console.log(`entry JS ${gz} B gzipped, entry CSS ${css.length} B`);
if (failures.length) {
  console.error(failures.join("\n"));
  process.exit(1);
}
