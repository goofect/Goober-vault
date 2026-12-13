import { spawn } from "node:child_process";
import { createServer } from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createServer as createViteServer } from "vite";

const appRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const htmlPath = "/src/features/workspace/workspaceLayoutBrowser.html";
const storageKey = "workspace-layout-browser-check";
const elementKey = "element-6066-11e4-a52e-4f735466cecf";

async function availablePort() {
  const server = createServer();
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("Could not reserve a local port.");
  await new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
  return address.port;
}

async function waitFor(check, message, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const result = await check();
    if (result) return result;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(message);
}

const vite = await createViteServer({
  configFile: path.join(appRoot, "vite.config.ts"),
  root: appRoot,
  logLevel: "error",
  server: { host: "127.0.0.1", port: 0, strictPort: true },
});
let driver;
let sessionId;
let driverUrl;

try {
  await vite.listen();
  const address = vite.httpServer?.address();
  if (!address || typeof address === "string") throw new Error("Vite did not bind a local address.");
  const appUrl = `http://127.0.0.1:${address.port}${htmlPath}`;
  const driverPort = await availablePort();
  driverUrl = `http://127.0.0.1:${driverPort}`;
  driver = spawn("safaridriver", ["--port", String(driverPort)], { stdio: "ignore" });

  const request = async (method, resource, body) => {
    const response = await fetch(`${driverUrl}${resource}`, {
      method,
      headers: body === undefined ? undefined : { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const payload = await response.json();
    if (!response.ok || payload.value?.error) {
      throw new Error(payload.value?.message ?? `WebDriver ${method} ${resource} failed with ${response.status}.`);
    }
    return payload.value;
  };

  await waitFor(async () => {
    try {
      await request("GET", "/status");
      return true;
    } catch {
      return driver.exitCode === null ? false : null;
    }
  }, "Safari WebDriver did not start.");

  const session = await request("POST", "/session", { capabilities: { alwaysMatch: { browserName: "safari" } } });
  sessionId = session.sessionId;
  if (!sessionId) throw new Error("Safari WebDriver did not return a session ID.");
  const sessionPath = `/session/${sessionId}`;
  const execute = (script, args = []) => request("POST", `${sessionPath}/execute/sync`, { script, args });

  await request("POST", `${sessionPath}/url`, { url: appUrl });
  await waitFor(async () => (await execute("return document.readyState")) === "complete", "The workspace check page did not load.");
  await execute("localStorage.removeItem(arguments[0])", [storageKey]);
  await request("POST", `${sessionPath}/refresh`);
  await waitFor(async () => (await execute("return window.__workspaceLayoutBrowserCheck?.().status")) === "ready", "The recursive layout did not initialize.");

  const before = await execute("return window.__workspaceLayoutBrowserCheck()");
  const element = await request("POST", `${sessionPath}/element`, {
    using: "css selector",
    value: "[data-workspace-root-splitter]",
  });
  const splitterId = element[elementKey];
  if (!splitterId) throw new Error("The root split sash was not rendered.");
  const rect = await request("GET", `${sessionPath}/element/${splitterId}/rect`);
  const startX = Math.round(rect.x + rect.width / 2);
  const startY = Math.round(rect.y + rect.height / 2);
  await request("POST", `${sessionPath}/actions`, {
    actions: [{
      type: "pointer",
      id: "mouse",
      parameters: { pointerType: "mouse" },
      actions: [
        { type: "pointerMove", duration: 0, origin: { [elementKey]: splitterId }, x: 0, y: 0 },
        { type: "pointerDown", button: 0 },
        { type: "pointerMove", duration: 200, origin: "viewport", x: startX + 80, y: startY },
        { type: "pointerUp", button: 0 },
      ],
    }],
  });

  const saved = await waitFor(async () => {
    const state = await execute("return window.__workspaceLayoutBrowserCheck()");
    const sizes = state.rootSizes;
    const ratio = sizes[0] / sizes.reduce((sum, size) => sum + size, 0);
    return state.status === "saved" && ratio > 0.52 ? { state, ratio } : false;
  }, "A pointer drag did not save a changed split weight.");

  await request("POST", `${sessionPath}/refresh`);
  const restored = await waitFor(async () => {
    const state = await execute("return window.__workspaceLayoutBrowserCheck()");
    if (state.status !== "restored") return false;
    const sizes = state.rootSizes;
    const ratio = sizes[0] / sizes.reduce((sum, size) => sum + size, 0);
    return Math.abs(ratio - saved.ratio) < 0.03 ? { state, ratio } : false;
  }, "The browser reload did not restore the dragged split weight.");

  console.log(JSON.stringify({ browser: "Safari/WebKit", pointer_resize: saved.ratio, restored_after_reload: restored.ratio }));
} finally {
  if (sessionId) {
    try {
      await fetch(`${driverUrl}/session/${sessionId}`, { method: "DELETE" });
    } catch {
      // The browser may have exited after a WebDriver failure.
    }
  }
  driver?.kill("SIGTERM");
  await vite.close();
}
