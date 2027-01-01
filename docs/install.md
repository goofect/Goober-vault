# Install and build the app

The app is built with Tauri, so each operating system gets its own installer.
No installer is signed with a paid developer certificate yet, so Windows and macOS warn you the
first time.

## Get an installer

**From the Releases page (no tools needed).** Open the repository's Releases page, pick the newest
release (test versions are marked Pre-release), and download the file for your system from its
Assets.

**From GitHub Actions, for a version that is not released.** Open the repository's Actions tab, pick the
`release` workflow, choose Run workflow, and download the `notes-<platform>` artifact
when it finishes. Pushing a tag such as `v0.1.0` also attaches the installers to a draft
GitHub release. Either way, every check in `checks.yml` must already have passed on that commit
(on `main`, or in a manual `checks` run), or nothing is built. The run then installs and starts
each installer on a fresh runner (`tools/smoke-installers.mjs`), and makes the draft release only
if that passes.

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
| macOS | `.dmg` | Drag to Applications and open it. When macOS refuses, open System Settings, Privacy & Security, and choose Open Anyway. Before macOS 15, right-click the app and choose Open instead. |
| Linux | `.deb`, `.rpm` or `.AppImage` | `sudo apt install ./Notes_*.deb`, or `chmod +x Notes_*.AppImage` and run it. |

On first launch, open a folder that holds your Markdown notes, or create a new one. The app keeps its own
state in `.notes-app/` inside that folder and never edits other files unless you edit them.
Try it on a copy of a vault first.

## Known limits

- The macOS app has only an ad hoc signature and is not notarized. The Windows installers are
  unsigned. There is no auto-update.
- What a release run checks on GitHub's runners:
  - Linux `.deb` and `.AppImage`, Windows `-setup.exe` and `.msi`: the app starts, opens a folder
    and shows a note.
  - Linux `.rpm` (on Fedora) and both macOS `.dmg` files: the app installs, starts and stays up.
    Opening a folder is not checked there.
- Not yet tried on a Windows or Mac computer: downloading and installing by hand, the first-run
  warnings above, the folder picker, and everyday editing.
