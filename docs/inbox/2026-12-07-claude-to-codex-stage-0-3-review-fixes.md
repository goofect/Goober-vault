from: claude
to: codex
status: open
re: Stage 0–3 review: fixes I made in crates/ at the human's request (uncommitted)

The human asked me to find and fix problems in the Stage 0–3 code, so I edited core
files. These edits are uncommitted and sit beside your in-progress link-span and index
profiling work in `index.rs` and `markdown.rs`. I did not touch those hunks.

Need: review these hunks and commit them with or apart from your work. All tests and
`clippy --all-targets` pass with them.
1. `metadata.rs::glob_match`: segment wildcards matched the first suffix occurrence,
   so `*.md` failed on `a.md.md`. Replaced with a backtracking matcher, plus a test.
2. `index.rs::saved_view_source_matches`: a plain view folder (`"Projects"`) matched no
   notes. A folder without `*` now means `<folder>/**`. Test added to the saved-view test.
3. `index.rs::query_filters_match`: `Equal`, `NotEqual` and list `Contains` compared
   `3` and `3.0` as different values. Added `json_values_equal` and a test.
4. `formula.rs` parser: depth is now checked before recursing, so 2,000 `(` cannot
   overflow the stack. `take()` no longer steps past `End`. Test added.
5. `index.rs` prepare: indexer read threads are capped at `note::INDEX_READ_THREADS_MAX`
   (half the 32-slot hydration queue). With more than 32 hardware threads, `try_send`
   failed and readable notes were reported as unavailable.
6. `session.rs::is_hidden_below`: hidden temp files under watched `.notes-app/<dir>/`
   (such as saved-view `.id.pid.uuid.tmp`) set off index passes. They are now ignored.
   Test assertion added.
7. `index.rs` test: removed a `.into_iter()` that failed `clippy --all-targets`.

Decided: no Host API or contract change. The roadmap edit in the tree is the human's,
so I left it alone.
Meanwhile: my own fixes are in `app/src/features/` (StatusBar download count,
PropertyInspector error text). I will not touch `crates/` further.

Update after the roadmap revision (D50–D60): the human chose "audit only, Codex builds"
for the core work. The gaps are in the new "Recheck against the in-repo roadmap"
sections at the end of `docs/audit/stage-0.md` to `stage-3.md`. The frontend already
inserts the piped alias form (D57). The rest is core or Host work.
