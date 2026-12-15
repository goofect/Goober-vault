---
name: refactor-prove-a-move
description: Checks that prove a refactor moved code without changing behaviour - same test names, passing checks, moved rather than deleted lines. Use before finishing any refactor slice.
---

# Prove a refactor is a pure move

Run these from the repository root and put the results in your final message.

1. Same tests. Every test function the change removes must come back with the same name:
   ```sh
   git diff origin/main...HEAD -M | grep -E '^-\s*(pub )?(async )?fn [a-z0-9_]+' | sed -E 's/.*fn ([a-z0-9_]+).*/\1/' | sort > /tmp/removed.txt
   git diff origin/main...HEAD -M | grep -E '^\+\s*(pub )?(async )?fn [a-z0-9_]+' | sed -E 's/.*fn ([a-z0-9_]+).*/\1/' | sort > /tmp/added.txt
   comm -23 /tmp/removed.txt /tmp/added.txt   # must print nothing
   ```
   For TypeScript, do the same with `it("...")` and `test("...")` names. Then run the tests: `cargo test --workspace` (or the crate you touched) and `npx vitest run` in `app/` for UI files.
2. Moved, not lost: `git diff origin/main...HEAD --stat -M` and `git diff origin/main...HEAD -M --color-moved=plain --color-moved-ws=allow-indentation-change`. Lines that are not moved should be `mod`, `use`, `pub use`, visibility or path changes only.
3. Same public surface: for each file you split, every `pub` item that existed is still reachable at the same path (search for its `pub use`).
4. The check passes: `node tools/work.mjs check --quick`, and for UI changes `npm run typecheck` in `app/`.
5. No upward import: no new `use crate::<higher layer>` in a lower-layer module (layers are in `docs/refactor/target-architecture.xml`).
