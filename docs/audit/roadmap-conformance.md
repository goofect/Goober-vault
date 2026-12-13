# Roadmap conformance audit

Code audited: `main` at b151ae6. Method: seven read-only passes by area, then fixes with a failing test first. Where the committed roadmap and the newer uncommitted draft disagreed, neither was chosen.

## Fixed

- Catalog and transfer: checkpoint ancestry, atomic writes, retirement cutoff, import into a parent of the source, extensions in backup.
- Write path: case-only rename overwrite, identities on trash and link rewrites, block-move recovery and nested blocks, unreadable referrer on open, cross-note moves.
- Editor: restored drafts, CRLF, mirrors, embed cycles, task statuses, make portable.
- Metadata: demote guard, inline brackets, enum types, property keys, undeclared rows, merge modes, scope chain, block adds.
- Queries: unindexed candidates, scan limits, candidate formulas, info diagnostics, inverse keys, column reset, live refresh, `where` from the renderer, `in_degree`, type errors, CLI exit codes.
- Layouts and keymap: panel kinds, `when` variables, unbinding, diagnostics, command registry, cursor path, workspace state, fallback panels.

The index schema version moved from 19 to 20.

## Decisions needed

1. Settled for this change: view sort, keymap `when`, migration operations and theme bindings (D113, D120, 5.8, 6.3) follow the committed roadmap. The uncommitted draft differs on all four and adds D126 (cache names) and D127 (context slices); adopting it needs its own change to roadmap, schemas, parsers and fixtures.
2. External delete then recreate at the same path: does the new note keep the old app values? Renaming onto such a path still fails halfway.
3. Block app values on an unminted block follow identical content at the same path.
4. An incomplete block move cannot be dismissed.
5. Layout `expression` sources still send formula text from the renderer. Fixing it means requests by layout and panel ID.
6. App-only property writes do not refresh saved views.
7. A scan limit fails the whole view. Should it list the affected rows instead?
8. Should combining merges skip ill-typed scopes (draft only) and two-store conflicts?
9. Which schema is active for the keymap when a note matches several?
10. `in_degree` still counts symmetric edges.
11. Authored values beat formulas on linked notes; the formula wins on the current note.
12. Spec or code: property event format, lone CR next to LF, lossy display of invalid UTF-8, formulas evaluated in Rust instead of compiled to SQL, `--note-*` against `--rule-*` style variables, top-level `predicate` in tree view blocks, saved view `rules`.

## Open, not fixed

- A device that has not seen a retirement can checkpoint a post-retirement write that replaces an older value (read from code). Checkpoints written before this change are not repaired.
- Merging incomparable checkpoints can revive an old block location (4.4).
- Note relink has no UI (D19, D52). Block orphan reviews are lost on restart.
- A rename that finishes during vault open records no identity transitions (read from code).
- Adding a property to a paragraph ending in `^id` may break the anchor (read from code).
- The SQL view and cache for effective properties apply `override` only: no merge modes, no `!unset` (Appendix A).
- Empty link slots have no picker; defaults have no override action (D78, D82).
- The theme layer of W2a is absent. The fallback layout differs from D83 and D124.
- `on_connect` does no domain or range check (D56). `nearest()` skips unreadable notes silently.
- Editor decorations rebuild the whole document; view blocks are addressed by a Lezer ordinal.
- Section 10 tests still missing: randomized edit parity (D42), Rust oracles for relation closure and promoted edges (D76, D104), the cross-store conflict (D32).

## Not verified

No manual run of the app. Case-sensitive rename was checked on a temporary volume only. Windows and Linux paths, the no-hard-link fallback and cloud eviction are untested.
