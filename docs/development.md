# Development setup

One Rust workspace and one frontend package. There is no other package.json or app scaffold.

| Part | Where | Tooling |
| --- | --- | --- |
| Rust workspace | `Cargo.toml` (root): `crates/core`, `crates/cli`, `crates/ext`, `crates/library`, `app/src-tauri` | Rust stable (rustup) |
| Frontend | `app/` | Node 24+, npm 11 (lockfile `app/package-lock.json`) |

The editor's Markdown parser is a WASM module that `npm run dev`, `build` and `test` compile
from source, so they also need the `wasm32-unknown-unknown` target
(`rustup target add wasm32-unknown-unknown`) and
`cargo install wasm-bindgen-cli --version 0.2.130 --locked`.

## Commands

Run Rust commands from the repo root, and JavaScript commands from `app/`.

| What | Command | Where |
| --- | --- | --- |
| Install frontend packages | `npm ci` | `app/` |
| Run the app (dev) | `npm run tauri dev` | `app/` |
| Build the app | `npm run tauri build` | `app/` |
| Build installers, checking the tools first | `tools/build-app.sh` | root |
| Frontend tests | `npm test` | `app/` |
| Type-check the UI | `npm run typecheck` | `app/` |
| Build the UI only | `npm run build` | `app/` |
| Regenerate Host API types | `cargo run -p notes-app --example export_host_bindings` | root |
| Check generated Host API types | `cargo test -p notes-app --test host_bindings` | root |
| Rust tests | `cargo test --workspace` | root |
| Lints | `cargo clippy --workspace --all-targets -- -D warnings` | root |
| Licence check | `node tools/check-licences.mjs` | root |
| Network-mount probe (macOS) | `sh tools/storage-probe/run.sh` (the terminal needs Network Volumes access) | root |
| Core without a window | `cargo run -p notes-cli -- <tree\|search\|render> <vault> …` | root |

`npm run tauri dev` starts Vite on port 1420 and the Tauri host together (see
`app/src-tauri/tauri.conf.json`).

The `notes` CLI also has `validate`, `query`, `patch`, `migrate`, `context`,
`graph-export`, `index`, `transfer`, `catalog`, `ref` (the Encyclopedia Library) and
`doctor`; run `cargo run -p notes-cli -- --help`.

SQLite must meet the roadmap's version rule (INV-IDX-02): 3.54.1 or later. 3.54.0, every 3.52
release and anything older are refused. Check the rule before changing the bundled SQLite.

## Library notes

The W2c.2 stylesheet reader uses the Rust `cssparser` crate at 0.38.0, now a direct
`notes-core` dependency. Its source includes the MPL-2.0 license.

## Extension fixtures

Manifest and module cases live in `fixtures/extensions/`: one folder per
case with a `manifest.json`, and one `catalog.json` that lists every case and the
diagnostic code it must report (or `ok`). A case that needs a module commits `module.wat`
text only. The test compiles it with the `wat` crate at run time, so no `.wasm` binary is
committed. Add a case by adding its folder and its catalog row in the same commit. The test
fails if a folder is missing from the catalog, a listed case has no folder, or a code
differs. `cargo test --workspace` runs it. The rules are the `EXT` rules in the rulebook;
the manifest format is in [Extensions and CLI](spec/extensions-and-cli.md).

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

`tools/symbols.py` runs with the interpreter graphify is installed with
(`graphify-out/.graphify_python`), which has tree-sitter.