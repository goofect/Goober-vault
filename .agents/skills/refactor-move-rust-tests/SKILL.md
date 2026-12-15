---
name: refactor-move-rust-tests
description: Move a Rust module's inline #[cfg(test)] tests into a sibling tests.rs file without changing any test. Use when a refactor slice shrinks a large .rs file by moving its tests out.
---

# Move a module's inline tests to `<module>/tests.rs`

1. Find the test module: `grep -n '#\[cfg(test)\]' crates/core/src/<module>.rs`. A file can have several; move only the `mod tests { ... }` block (and any test-only helper modules the slice names).
2. Create `crates/core/src/<module>/tests.rs` with the block's body, unchanged. Keep `use super::*;` and every other `use` line. Do not reindent by hand: run `cargo fmt -p notes-core` afterwards.
3. In `<module>.rs`, replace the block with:
   ```rust
   #[cfg(test)]
   mod tests;
   ```
4. Fix paths only:
   - `include_str!("../...")` and `include_bytes!` paths are relative to the file, so add one `../` per level the code moved down.
   - `super::` inside the tests still means `<module>`, so it does not change.
   - Items of `<module>` that the tests used from inside the same file are still visible (a child module sees its parent's private items).
5. Prove it (see `refactor-prove-a-move`): same test names before and after, `cargo test -p notes-core <module>::tests` passes.

Do not rename tests, change assertions, merge test modules, or move tests between modules in the same slice.
