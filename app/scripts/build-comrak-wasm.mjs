import { rm } from "node:fs/promises";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import path from "node:path";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const crate = path.join(appDir, "wasm", "comrak");
const targetDir = path.join(appDir, "target");
const output = path.join(appDir, "public", "generated", "comrak-wasm");

function run(command, args) {
  const result = spawnSync(command, args, { cwd: appDir, stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}

await rm(output, { recursive: true, force: true });
run("cargo", [
  "build", "--locked", "--release", "--target", "wasm32-unknown-unknown",
  "--manifest-path", path.join(crate, "Cargo.toml"), "--target-dir", targetDir,
]);
run("wasm-bindgen", [
  "--target", "web", "--out-dir", output,
  path.join(targetDir, "wasm32-unknown-unknown", "release", "stage4_comrak.wasm"),
]);
