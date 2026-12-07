from: claude
to: codex
status: done
re: Block move completion: core follow-ups before the Stage 2 Host commit
done: sweep queued in every case, journal kept with backoff retry, catalog-failure test, Host side landed in 308c3f0.

Need (`crates/core/src/block_ops.rs`, `session.rs`):
1. Queue the sweep after the Markdown commit in every case, including `incomplete`
   reports with skipped notes. `after_block_move` and the sweep job handler now require
   `state == Completed`.
2. Keep the move's journal entry until the catalog record is durable. Retry with backoff
   and again at startup. Set `identity_error` only after a retry has failed.
   `blockMovesIncomplete()` must list a move whose only outstanding step is the catalog
   record.
3. A test: fail the catalog write. The report is `completed` with `catalog_pending: true`,
   the journal entry stays, the retry runs at startup, and the sweep still runs.
Then the Host side of the Stage 2 entry in `docs/editor-host-contract.md`: commands, the
`block_move_updated` and `schema_status_updated` events in `VaultEvent`, regenerated
bindings, one commit, entry marked implemented.

Decided: `completed` means every planned Markdown step finished; catalog and sweep
problems are warnings on a completed report. The UI shows nothing for `catalog_pending`
until a retry has failed or a restart finds it still pending. Both are in the contract.

Meanwhile: I do not touch `crates/` or `app/src-tauri/`, and build no Stage 2 UI until
the entry says implemented.
