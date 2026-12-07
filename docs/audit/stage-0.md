# Stage 0 audit — Baseline

Spec: `/Users/goofect/Downloads/implementation-roadmap-2.md`, §3. The existing
uncommitted work is preserved and listed below. The baseline characterization
tests were committed in `2d10b2c`; this audit records their status and is
committed separately. Feature work is reviewed in its own stage.

| Roadmap requirement | Where it lives in the code | Status | Planned change |
| --- | --- | --- | --- |
| Keep the single SQLite writer thread and characterize concurrent saves while readers query. | `crates/core/src/session.rs` (`VaultSession::open`, `run_worker`); `crates/core/tests/baseline.rs::one_writer_takes_saves_from_many_threads_while_readers_search` | ok | Keep the single named writer worker and the concurrency characterization. |
| Keep parallel note parsing and characterize its indexed output against serial parsing. | `crates/core/src/index.rs` parallel parse path; `crates/core/tests/baseline.rs::parallel_indexing_matches_parsing_one_note_at_a_time` | ok | Keep the test as the parser baseline. |
| Use a separate read-only SQLite connection for index readers and characterize that it cannot write. | `crates/core/src/index.rs::Index::reader`; `crates/core/src/index.rs::tests::reader_connection_cannot_write` | ok | Keep the read-only connection and its characterization test. |
| Keep the file tree virtualized with a bounded DOM and characterize it at large input size. | `app/src/features/file-tree/FileTree.tsx`; `app/src/features/file-tree/FileTree.test.tsx::keeps_the_rows_in_the_page_bounded_not_one_per_note` | ok | Keep the bounded-row test. |
| Record the editor used by the app; Milestone 1 stays on it (D22). | `app/src/features/editor/Editor.tsx`; CodeMirror 6 dependencies in `app/package.json` | ok | Record CodeMirror 6 as the current editor. Keep it through Stages 1–3. |
| Audit and preserve the existing uncommitted work. | `git diff`: Tauri/Host query API, formula/query core work, metadata and session/index changes; new `crates/core/src/query.rs`; `docs/editor-host-contract.md` | drifted | Preserve all feature work. Do not mix it into the Stage 0 commit; audit each portion against its required stage before changing or committing it. |
| Commit a baseline with the Stage 0 characterization tests. | Commit `2d10b2c` and `crates/core/tests/baseline.rs`, `app/src/features/file-tree/FileTree.test.tsx`, and the read-only connection test above | ok | Keep the existing baseline commit; commit this audit separately. |

## Questions

None for Stage 0. The current editor is CodeMirror 6.

## Stage summary

- **Already correct:** one writer worker, parallel indexing, separate read-only
  reader connections, virtualized file-tree rows, and the CodeMirror 6 editor.
- **Changed:** this audit records the baseline evidence and inventories the
  unrelated uncommitted feature work.
- **Deferred:** the uncommitted query, formula, schema, and Host API work remains
  for its corresponding stage audit.
