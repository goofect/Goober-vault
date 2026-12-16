# Development setup

One Rust workspace and one frontend package. There is no other package.json or app scaffold.

| Part | Where | Tooling |
| --- | --- | --- |
| Rust workspace | `Cargo.toml` (root): `crates/core`, `crates/cli`, `crates/ext`, `app/src-tauri` | Rust stable (rustup) |
| Frontend | `app/` | Node 24+, npm 11 (lockfile `app/package-lock.json`) |

## Commands

Run Rust commands from the repo root, and JavaScript commands from `app/`.

| What | Command | Where |
| --- | --- | --- |
| Install frontend packages | `npm ci` | `app/` |
| Run the app (dev) | `npm run tauri dev` | `app/` |
| Build the app | `npm run tauri build` | `app/` |
| Type-check the UI | `npm run typecheck` | `app/` |
| Build the UI only | `npm run build` | `app/` |
| Regenerate Host API types | `cargo run -p notes-app --example export_host_bindings` | root |
| Check generated Host API types | `cargo test -p notes-app --test host_bindings` | root |
| Rust tests | `cargo test --workspace` | root |
| Lints | `cargo clippy --workspace -- -D warnings` | root |
| Core without a window | `cargo run -p notes-cli -- <tree\|search\|render\|census> <vault> …` | root |

`npm run tauri dev` starts Vite on port 1420 and the Tauri host together (see
`app/src-tauri/tauri.conf.json`).

The `notes` CLI (W5) also has `validate`, `query`, `patch`, `migrate`, `index`,
`transfer`, `catalog`, `doctor`, and `context`; run `cargo run -p notes-cli -- --help`.

SQLite must meet the roadmap's version rule (D45): 3.51.3 and later 3.51 releases, or 3.53.0
and later. Every 3.52 release is refused. Check the rule before changing the bundled SQLite.

## Libraries added only when their stage starts

CodeMirror 6 (`@codemirror/*`, `@lezer/markdown`) and `@codemirror/autocomplete` are
already installed for the editor. The libraries below are chosen but not installed, so
nothing unused ships. Add each when the feature lands: frontend packages to
`app/package.json` with `npm install --save-exact`, Rust crates with `cargo add`.

| Library | Version chosen | For |
| --- | --- | --- |
| `dockview-core` | 8.11 | Panes and tabs (Stage 2) |
| `pixi.js` | 8.23 | Graph view (Stage 2) |
| `wasmtime` (Rust crate) | pinned when added | Extension runtime (roadmap W4) |
| `wat` (Rust dev-dependency) | pinned when added | Compile `module.wat` test fixtures (roadmap W4) |

The W2c.2 stylesheet reader uses the Rust `cssparser` crate at 0.38.0, now a direct
`notes-core` dependency. Its source includes the MPL-2.0 license.

## Extension fixtures (roadmap W4, D128)

Manifest and module cases live in `crates/core/tests/fixtures/extensions/`: one folder per
case with a `manifest.json`, and one `catalog.json` that lists every case and the
diagnostic code it must report (or `ok`). A case that needs a module commits `module.wat`
text only. The test compiles it with the `wat` crate at run time, so no `.wasm` binary is
committed. Add a case by adding its folder and its catalog row in the same commit. The test
fails if a folder is missing from the catalog, a listed case has no folder, or a code
differs. `cargo test --workspace` runs it. The required cases and the manifest rules are in
the roadmap, section W4.

## Removed duplicates (2026-12-06)

Two other setups existed and were moved to the macOS Trash (`~/.Trash/notes-app-duplicates-*`),
not deleted:

- `goober vault/`: an unmodified `create-tauri-app` Solid starter ("greet" demo), never
  installed and not in the Cargo workspace.
- Root `package.json`, `package-lock.json`, `node_modules/`: no scripts, only the libraries
  listed above. A root `node_modules` also let imports from `app/` resolve packages that
  `app/package.json` does not declare.

## Agent tools (`tools/`)

| What | Command |
| --- | --- |
| Run every check, print one line | `node tools/work.mjs check [--quick] [--budget] [--only <step>]`; the full output is in `target/check.txt` |
| What a change touched, without the diff | `node tools/work.mjs digest [--staged \| <commit>]` |
| Read one function or type, not the file | `python tools/symbols.py outline <file>` or `python tools/symbols.py read <name> [file]` |
| Rebuild the code graph (no model, zero tokens) | `tools/graph-refresh.sh`, also run after each commit by `.git/hooks/post-commit`: code, docs (sections and list items linked to the code they name), Tauri commands to their Rust functions and UI callers, CSS variables |

`tools/symbols.py` and `tools/graph-rebuild.py` run with the interpreter graphify is installed with
(`graphify-out/.graphify_python`), which has tree-sitter.