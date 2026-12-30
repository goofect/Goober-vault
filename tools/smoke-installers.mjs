#!/usr/bin/env node
// Installs the built installers on this machine, starts each installed app and checks that it works.
// It changes the machine (installs and removes packages), so run it on a CI runner or a throwaway VM.
//
//   node tools/smoke-installers.mjs <installers dir> <report dir>
//
// Linux (.deb, .AppImage) and Windows (.msi, -setup.exe) drive the app through `tauri-driver`: the
// start screen must show, a folder must open, and a note's text must reach the editor. That needs
// `tauri-driver` on PATH, WebKitWebDriver on Linux and msedgedriver on Windows, and on Linux a
// display (`xvfb-run`). The .rpm is installed in a Fedora container and, like the macOS .dmg (macOS
// has no WebDriver for its web view), is only checked to start and stay up.
import { spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const UP_MS = 30_000;
const DRIVER = "http://127.0.0.1:4444";
const BODY = "Smoke body text.";

const [installersDir, reportDir] = process.argv.slice(2).map((path) => resolve(path));
if (!installersDir || !reportDir) {
  console.error("usage: node tools/smoke-installers.mjs <installers dir> <report dir>");
  process.exit(2);
}
mkdirSync(reportDir, { recursive: true });

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

function installer(suffix) {
  const name = readdirSync(installersDir).find((file) => file.endsWith(suffix));
  if (!name) throw new Error(`no *${suffix} in ${installersDir}`);
  return join(installersDir, name);
}

function run(command, args) {
  console.log(`$ ${command} ${args.join(" ")}`);
  const { status, error } = spawnSync(command, args, { stdio: "inherit" });
  if (error) throw error;
  if (status !== 0) throw new Error(`${command} exited with ${status}`);
}

/** A folder of two notes. A new one each time, so nothing is left over from the last launch. */
function fixtureVault() {
  const vault = mkdtempSync(join(tmpdir(), "smoke-vault-"));
  writeFileSync(join(vault, "Alpha.md"), `# Alpha\n\n${BODY} See [[Beta]].\n`);
  writeFileSync(join(vault, "Beta.md"), "# Beta\n");
  return vault;
}

async function webdriver(method, path, body) {
  const response = await fetch(`${DRIVER}${path}`, {
    method,
    headers: { "content-type": "application/json" },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(120_000),
  });
  const { value } = await response.json();
  if (!response.ok) throw new Error(`WebDriver ${method} ${path}: ${value?.message ?? response.status}`);
  return value;
}

/** Runs the installed app under tauri-driver and takes it from the start screen to an open note. */
async function drive(application, label) {
  const native = process.env.EdgeWebDriver;
  const args = process.platform === "win32" && native ? ["--native-driver", join(native, "msedgedriver.exe")] : [];
  const driver = spawn("tauri-driver", args, { stdio: "inherit" });
  let failed = null;
  driver.on("error", (error) => (failed = error));
  let session = null;
  try {
    for (let tries = 0; ; tries++) {
      if (failed) throw failed;
      try {
        await webdriver("GET", "/status");
        break;
      } catch (error) {
        if (tries === 50) throw error;
        await sleep(200);
      }
    }
    const { sessionId } = await webdriver("POST", "/session", {
      capabilities: { alwaysMatch: { "tauri:options": { application } } },
    });
    session = `/session/${sessionId}`;
    const script = (source, ...args) => webdriver("POST", `${session}/execute/sync`, { script: source, args });
    const until = async (what, source, ...args) => {
      const end = Date.now() + UP_MS;
      let last = null;
      while (Date.now() < end) {
        try {
          if (await script(source, ...args)) return;
        } catch (error) {
          last = error; // The page may be between loads.
        }
        await sleep(250);
      }
      const text = await script("return document.body.innerText").catch(() => "");
      throw new Error(`${label}: timed out waiting for ${what}. ${last?.message ?? ""}\nThe window shows:\n${text}`);
    };
    const shows = "return document.body?.innerText.includes(arguments[0])";

    // An earlier launch on this machine may have left a folder to reopen. It has to finish opening
    // first, or it is remembered again after being forgotten here.
    const welcome = "Open a folder of Markdown notes";
    await until(
      "the start screen or the last folder",
      "return document.body?.innerText.includes(arguments[0]) || (document.querySelector('[data-part=workbench]')?.getAttribute('aria-busy') !== 'true' && !!document.querySelector('.tree-row[title=\"Alpha.md\"]'))",
      welcome,
    );
    await script("localStorage.clear(); location.reload()");
    await until("the start screen", shows, welcome);
    // The folder picker is a system dialog WebDriver cannot reach; this is what it remembers.
    await script("localStorage.setItem('notes.lastFolder', arguments[0]); location.reload()", fixtureVault());
    // The tree fills while the folder is still opening, and a click made then is undone.
    await until(
      "the folder to finish opening",
      "return document.querySelector('[data-part=workbench]').getAttribute('aria-busy') !== 'true' && !!document.querySelector('.tree-row[title=\"Alpha.md\"]')",
    );
    await script("document.querySelector('.tree-row[title=\"Alpha.md\"]').click()");
    await until("the note's text in the editor", "return document.querySelector('.cm-content')?.textContent.includes(arguments[0])", BODY);
    console.log(`ok ${label}: started, opened a folder and showed a note`);
  } finally {
    if (session) {
      try {
        const png = await webdriver("GET", `${session}/screenshot`);
        writeFileSync(join(reportDir, `${label}.png`), Buffer.from(png, "base64"));
      } catch (error) {
        console.error(`no screenshot for ${label}: ${error.message}`);
      }
      await webdriver("DELETE", session).catch(() => {});
    }
    driver.kill();
    await sleep(1000); // Frees the port for the next launch.
  }
}

async function linux() {
  run("sudo", ["apt-get", "install", "--yes", installer(".deb")]);
  await drive("/usr/bin/notes-app", "deb");
  run("sudo", ["apt-get", "remove", "--yes", "notes"]);

  const appImage = installer(".AppImage");
  run("chmod", ["+x", appImage]);
  // Runners have no FUSE; the image unpacks itself instead.
  process.env.APPIMAGE_EXTRACT_AND_RUN = "1";
  await drive(appImage, "appimage");

  // Fedora shows whether the package's declared dependencies are enough on an rpm system.
  run("docker", [
    "run", "--rm", "--volume", `${installersDir}:/installers:ro`, "fedora:latest", "bash", "-c",
    `dnf install --assumeyes --quiet /installers/*.rpm xorg-x11-server-Xvfb xorg-x11-xauth &&
     { xvfb-run --auto-servernum timeout ${UP_MS / 1000} notes-app; status=$?; [ $status -eq 124 ] || { echo "the app exited with $status"; exit 1; }; }`,
  ]);
  console.log("ok rpm: installed on Fedora and stayed up");
}

/** The installed program, wherever the installer put it. */
function installedExe() {
  const found = [process.env.LOCALAPPDATA, process.env.ProgramFiles]
    .map((base) => join(base, "Notes", "notes-app.exe"))
    .find((path) => existsSync(path));
  if (!found) throw new Error("notes-app.exe is not installed under LOCALAPPDATA or ProgramFiles");
  return found;
}

async function windows() {
  // A runner's processes are elevated, and WebView2 then ignores the debugging port that
  // msedgedriver asks for through the environment. The machine-wide policy is still read.
  const policy = "HKLM\\Software\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments";
  run("reg", ["add", policy, "/v", "notes-app.exe", "/d", "--remote-debugging-port=0", "/f"]);

  run(installer("-setup.exe"), ["/S"]);
  let exe = installedExe();
  await drive(exe, "setup-exe");
  // `_?=` keeps the uninstaller in the foreground.
  run(join(exe, "..", "uninstall.exe"), ["/S", `_?=${join(exe, "..")}`]);
  if (existsSync(exe)) throw new Error("setup.exe: uninstalling left the app in place");

  const msi = installer(".msi");
  run("msiexec", ["/i", msi, "/qn", "/norestart"]);
  exe = installedExe();
  await drive(exe, "msi");
  run("msiexec", ["/x", msi, "/qn", "/norestart"]);
  if (existsSync(exe)) throw new Error("msi: uninstalling left the app in place");
  run("reg", ["delete", policy, "/v", "notes-app.exe", "/f"]);
}

async function macos() {
  const mount = mkdtempSync(join(tmpdir(), "smoke-dmg-"));
  const applications = mkdtempSync(join(tmpdir(), "smoke-apps-"));
  const app = join(applications, "Notes.app");
  run("hdiutil", ["attach", installer(".dmg"), "-nobrowse", "-readonly", "-mountpoint", mount]);
  try {
    cpSync(join(mount, "Notes.app"), app, { recursive: true, verbatimSymlinks: true });
  } finally {
    run("hdiutil", ["detach", mount]);
  }
  const child = spawn(join(app, "Contents", "MacOS", "notes-app"), [], { stdio: "inherit" });
  let exit = null;
  child.on("error", (error) => (exit = error.message));
  child.on("exit", (code, signal) => (exit = `exit ${code ?? signal}`));
  await sleep(UP_MS);
  spawnSync("screencapture", ["-x", join(reportDir, "dmg.png")], { stdio: "inherit" });
  if (exit) throw new Error(`dmg: the app did not stay up (${exit})`);
  child.kill();
  // A downloaded bundle that is not sealed is reported as "damaged"; an ad hoc signature is enough.
  run("codesign", ["--verify", "--deep", "--strict", "--verbose=2", app]);
  console.log("ok dmg: installed, stayed up and is signed");
}

const platforms = { linux, win32: windows, darwin: macos };
await platforms[process.platform]();
