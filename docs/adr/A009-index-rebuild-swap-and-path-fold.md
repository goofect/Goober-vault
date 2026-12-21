# A009: Atomic index rebuild and `files.path_fold`

Status: accepted (agent-chosen where the roadmap is silent, flagged for review)

## Context

The roadmap (revision 3) and its Stage 1 gate said a `user_version` bump or a damaged index rebuilds "atomically through a temp file, clears stale `-wal`/`-shm`". The code deleted the old file and created a new one at the same path, so readers saw no index during the rebuild and a failed rebuild left nothing. Its reference schema gave `files.path_fold` (`lower(path)`, non-`UNIQUE` on POSIX, `UNIQUE` only in case-insensitive mode) and `idx_files_path_fold`; the live table had neither.

## Decision

- A rebuild creates the new database as `<index>.rebuild`, leaves it one self-contained file (WAL checkpointed, journal mode `DELETE`), removes the old `-wal` and `-shm`, then renames it over the index. If the platform refuses to rename over an open file, it deletes the old file and renames. A failed rebuild removes the temp file and reports the error. `drafts.sqlite` is never touched.
- `files.path_fold` and `idx_files_path_fold` match section 9 (schema 43). The case-collision diagnostic already comes from the vault walk (`DiagnosticKind::CaseCollision`).
- Not built: the `UNIQUE` form for case-insensitive volumes. The roadmap does not say how the app detects such a volume, and the walk already reports every collision; a unique constraint would reject a vault instead of indexing it. Recorded as open for the owner.

## Consequences

SQLite's `lower()` folds ASCII only, which is what the roadmap writes. Non-ASCII case collisions on POSIX are not folded together.
