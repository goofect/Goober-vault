---
name: refactor-break-module-cycle
description: Break an import cycle between two notes-core modules by moving the shared items down a layer, without changing behaviour. Use for refactor slices that remove cycles such as index<->catalog or migrate->session.
---

# Break a module cycle

1. Confirm the cycle in non-test code. For modules `a` and `b`:
   `grep -n 'crate::b\|use crate::{[^}]*\bb\b' crates/core/src/a.rs crates/core/src/a/*.rs` and the same the other way. Ignore lines inside `tests.rs` or `#[cfg(test)]` blocks: test-only imports are not a cycle. If no cycle remains, change nothing and report it.
2. List exactly which items cross the cycle (types, constants, functions).
3. Decide where they go using the layers in `docs/refactor/target-architecture.xml`: the lowest layer that both modules may use. Often that is a small new module (for example `catalog/types.rs` or a module in the domain layer).
4. Move those items there unchanged, and keep the old paths working with `pub use` so nothing outside the two modules changes.
5. A function that one module calls "upwards" (for example `migrate` calling `session::note_has_unsaved_draft`) moves to the lower module that owns its data; the old function stays as a one-line delegate if other callers use it.
6. Prove the cycle is gone with the grep in step 1, then run the checks in `refactor-prove-a-move`.
