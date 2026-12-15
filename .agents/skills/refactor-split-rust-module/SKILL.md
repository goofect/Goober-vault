---
name: refactor-split-rust-module
description: Split a large Rust source file into child modules (foo.rs plus foo/*.rs) while keeping its public API identical. Use for refactor slices that break up index.rs, catalog.rs, metadata.rs or similar files.
---

# Split a large Rust module into child modules

The layout has no `mod.rs`: `foo.rs` stays and declares its children, which live in `foo/`.

1. Group before you move. List the items with `python tools/symbols.py outline crates/core/src/foo.rs` (or Serena's symbol overview when available) and group them by job: for example parsing, storage, queries, types. Each group becomes `foo/<group>.rs`. Write the grouping in your final message.
2. Shared types first. Types that several groups use stay in `foo.rs` or move to `foo/types.rs`; move them before the functions that use them.
3. For an `impl Foo` block with many methods, split it into several `impl Foo` blocks, one per child module. Methods stay on the same type, so callers do not change. A private helper that a sibling module calls becomes `pub(super)`; nothing becomes `pub` that was not.
4. Keep the public surface: every item reachable as `notes_core::foo::X` before must still be reachable at the same path. Add `pub use <group>::X;` in `foo.rs` for each moved public item.
5. One group per commit is fine; one group per slice is better when the file is shared with other lanes.
6. Run `cargo fmt`, `cargo clippy -p notes-core -- -D warnings`, and the checks in `refactor-prove-a-move`.

Never change a function body while moving it. If a body must change to compile (a path, a visibility), change only that.
