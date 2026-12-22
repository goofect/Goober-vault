# Install and build the app

The app is built with Tauri, so each operating system gets its own installer.
The installers are **not code-signed** yet, so each system warns you the first time.

## Get an installer

**From GitHub Actions (no tools needed).** Open the repository's Actions tab, pick the
`release` workflow, choose Run workflow, and download the `notes-<platform>` artifact
when it finishes. Pushing a tag such as `v0.1.0` also attaches the installers to a draft
GitHub release. Either way, the run first does every check in `checks.yml` on that commit and
builds nothing if one fails.

**Build it yourself.** Needs Rust (rustup.rs), Node 24 or newer, and
`cargo install wasm-bindgen-cli --version 0.2.130 --locked`. Then, from the repository root:

```sh
tools/build-app.sh
```

Installers land in `target/release/bundle/`. On Linux you first need:

```sh
sudo apt-get install build-essential curl file libayatana-appindicator3-dev \
  libssl-dev libwebkit2gtk-4.1-dev libxdo-dev librsvg2-dev wget
```

## Install it

| System | File | First run |
| --- | --- | --- |
| Windows | `*-setup.exe` or `.msi` | SmartScreen: choose More info, then Run anyway. |
| macOS | `.dmg` | Drag to Applications. Right-click the app, choose Open, then Open again. |
| Linux | `.deb`, `.rpm` or `.AppImage` | `sudo apt install ./Notes_*.deb`, or `chmod +x Notes_*.AppImage` and run it. |

On first launch, choose a folder that holds your Markdown notes. The app keeps its own
state in `.notes-app/` inside that folder and never edits other files unless you edit them.
Try it on a copy of a vault first.

## Known limits

- No code signing or notarization, no auto-update.
- The Linux build was run once in a headless X server and stayed up for 20 seconds. Windows and
  macOS installers come from CI and have not been run on those systems.
