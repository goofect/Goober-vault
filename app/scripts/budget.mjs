// Size budgets for the built frontend (run after `vite build`). Budgets are set from the
// current build and only ever lowered. KaTeX stays in its own on-demand chunk; Dockview
// and the note editor stay in the on-demand workspace chunk.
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
const workspaceFiles = files.filter((f) => /^Workspace-.*\.js$/.test(f));
const workspaceCssFiles = files.filter((f) => /^Workspace-.*\.css$/.test(f));
if (workspaceFiles.length !== 1 || workspaceCssFiles.length !== 1) {
  throw new Error("expected one separate workspace JS and CSS chunk");
}
const workspaceName = workspaceFiles[0];
const workspaceCssName = workspaceCssFiles[0];
const workspace = readFileSync(new URL(workspaceName, dir));
const workspaceCss = readFileSync(new URL(workspaceCssName, dir));
const html = readFileSync(new URL("../dist/index.html", import.meta.url), "utf8");
const failures = [];
const gz = gzipSync(entry).length;
const workspaceGz = gzipSync(workspace).length;
if (gz > BUDGET.entryJsGzip) failures.push(`entry JS ${gz} B gzipped > ${BUDGET.entryJsGzip}`);
if (css.length > BUDGET.entryCss) failures.push(`entry CSS ${css.length} B > ${BUDGET.entryCss}`);
if (!files.some((f) => /^katex-.*\.js$/.test(f))) failures.push("KaTeX is not in its own chunk");
if (entry.includes("KaTeX parse error")) failures.push("KaTeX code is in the entry chunk");
if (!entry.includes(workspaceName) || !entry.includes(workspaceCssName)) {
  failures.push("workspace JS and CSS are not referenced by the app entry as separate chunks");
}
if (html.includes(workspaceName) || html.includes(workspaceCssName)) {
  failures.push("workspace chunks are linked as startup assets instead of loaded on demand");
}
if (entry.includes("dv-dockview") || !workspace.includes("dv-dockview")) {
  failures.push("Dockview is not isolated in the workspace JS chunk");
}

// The editor's accessible name marks its code. A static import of the editor from startup
// code (an index.ts re-export is enough) would pull all of it back before first paint.
if (entry.includes("Note source") || !workspace.includes("Note source")) {
  failures.push("the note editor is not isolated in the workspace JS chunk");
}

console.log(`entry JS ${entry.length} B raw / ${gz} B gzipped, entry CSS ${css.length} B raw`);
console.log(`workspace JS ${workspace.length} B raw / ${workspaceGz} B gzipped`);
console.log(`workspace CSS ${workspaceCss.length} B raw; Dockview isolated`);
if (failures.length) {
  console.error(failures.join("\n"));
  process.exit(1);
}
