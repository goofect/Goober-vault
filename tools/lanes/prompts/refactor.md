This slice is a refactor. It changes where code lives and how it is organized, never what the app does.

- Behaviour stays the same: same Host API command names and payloads, same public items exported from each crate (keep a `pub use` where something moved), same errors, same file formats, same events. If the slice cannot be done without a behaviour change, stop and say why in your final message.
- Move first, edit second. Code you move keeps its text, apart from paths, visibility (`pub(super)`, `pub(crate)`) and `use` lines. Do not rename, reformat or "improve" moved code in the same slice.
- Every test keeps its name and its assertions. Tests move with the code they test: a module's tests go in `<module>/tests.rs` behind `#[cfg(test)] mod tests;`. Paths in `include_str!` and fixtures get one extra `../` per level the file moved down.
- Use the module layout without `mod.rs`: `foo.rs` beside a `foo/` folder for its children.
- Keep `tauri::generate_handler!` in `app/src-tauri/src/lib.rs` (its tests read it from there). Command bodies may live in `app/src-tauri/src/commands/<feature>.rs`.
- In `app/src/host/`, `index.ts` keeps exporting every name it exports today, so no screen changes its imports.
- Dependencies point down the layers in `docs/refactor/target-architecture.xml`; never add an import that points up.
- The refactor skills in `.agents/skills/` (names start with `refactor-`) give the recipe for each kind of move and the checks to run. Use them. When the code-intelligence tools (Serena, ast-grep) are available, prefer them to text search for finding callers and moving symbols.
- Before you finish, prove the move: `cargo test --workspace -- --list` lists the same test names as on main, `node tools/work.mjs check --quick` passes, and `git diff origin/main...HEAD --stat -M` shows code moved, not lost. Report the numbers in your final message.
