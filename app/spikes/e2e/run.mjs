// Runs the real app on a throwaway vault and walks the everyday actions. From app/:
//   node spikes/e2e/run.mjs
// The app gets its own identifier and port, so it never sees the user's vaults or settings.
import { spawn, execSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const app = join(here, "..", "..");
const vault = mkdtempSync(join(tmpdir(), "notes-e2e-"));
const files = {
  "Alpha.md": "---\nstatus: open\ntags: [item]\n---\n\n# Alpha\n\nFirst entry, see [[Beta]] and #topic.\n\n- [ ] A task\n\n| key | value |\n| --- | ----- |\n| a   | 1     |\n",
  "Beta.md": "# Beta\n\nBack to [[Alpha]].\n",
  "Group/Entry.md": "# Entry\n\nThe word zebra is only here.\n",
};
for (const [name, text] of Object.entries(files)) {
  mkdirSync(dirname(join(vault, name)), { recursive: true });
  writeFileSync(join(vault, name), text);
}
writeFileSync(join(here, "fixture.json"), JSON.stringify({ vault }));
const result = join(here, "..", "stage-4", "results", "e2e.json");
rmSync(result, { force: true });

const env = { ...process.env, PATH: `${join(homedir(), ".cargo", "bin")}:${process.env.PATH}` };
const child = spawn("npx", ["tauri", "dev", "--no-watch", "--config", "spikes/e2e/tauri.spike.json"], { cwd: app, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
let log = "";
for (const stream of [child.stdout, child.stderr]) stream.on("data", (chunk) => (log = (log + chunk).slice(-20000)));
const stop = () => {
  try { process.kill(-child.pid, "SIGTERM"); } catch {}
};
const deadline = Date.now() + 12 * 60_000;
while (Date.now() < deadline && !existsSync(result) && child.exitCode === null) await new Promise((r) => setTimeout(r, 1000));
stop();

const onDisk = {};
for (const name of readdirSync(vault, { recursive: true })) {
  if (String(name).endsWith(".md")) onDisk[name] = readFileSync(join(vault, String(name)), "utf8");
}
if (!existsSync(result)) {
  console.log("No report from the app. Last output:\n" + log.slice(-4000));
  process.exit(1);
}
console.log(readFileSync(result, "utf8"));
console.log("ON DISK:", JSON.stringify(onDisk, null, 1));
rmSync(vault, { recursive: true, force: true });
rmSync(join(here, "fixture.json"), { force: true });
