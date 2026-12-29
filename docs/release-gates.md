# Release gates

The rulebook lists four gates that block a release. Gates 1 to 3 run in CI as the
`release-gates` job in `.github/workflows/checks.yml`, and the required `checks` job fails when
they fail. The `release` workflow builds no installer for a tag or a manual run unless all of
`checks.yml` has already passed on that exact commit (a run on `main` or a manual run; a pull
request's run does not count). Gate 4 cannot run in CI.

| Gate | What it checks | Where |
| --- | --- | --- |
| 1. SQLite version and Cargo audit | The bundled SQLite is at least 3.54.1 (not 3.54.0, not 3.52.x). `Cargo.lock` has one `libsqlite3-sys` (0.41.0 or later), one `rusqlite` (0.44.0 or later), and none of `sqlx-sqlite`, `matrix-sdk-sqlite`, `sqlcipher-src`. | `crates/core/tests/gate_sqlite_lockfile.rs` |
| 2. Oracle fuzzing | The effective-property views of `docs/contracts/schema.sql`, which the live index is built from, against an independent Rust model, for every merge mode, with duplicate and storage conflicts, malformed and NULL lists, mixed JSON item types, number/date mixing, integers above 2^53, and `!unset`. Also parent cycles, cross-file parents, self-edge metrics, and list reordering above relations. | `crates/core/tests/gate_oracle_fuzz.rs` |
| 3. Sync and eviction fuzzing | Conflict copies, `ops-2.jsonl`, `.syncthing.*`, `~syncthing~`, 0-byte stubs and placeholder files injected into the vault and the catalog, in any subset: open never aborts, notes keep their bytes, catalog history is never rewritten or removed. | `crates/core/tests/gate_sync_resilience.rs` |
| 4. Physical-device CJK IME | Manual. See below. | Release checklist |

Raise fuzz depth locally with `PROPTEST_CASES=5000 cargo test -p notes-core --test gate_oracle_fuzz`.
CI uses 2000 cases for gate 2, as two
parallel processes of 1000.

## Limits of gate 3 on a Linux runner

APFS dataless files and Windows recall placeholders cannot be created on the Linux runner. The gate
injects their observable shape (0-byte stubs, `.icloud` placeholders). The real attribute paths
are exercised by the `windows-storage` job and by the opt-in spike in
`crates/core/src/catalog/tests.rs` (`NOTES_CATALOG_SPIKE_DATALESS_FILE`).

When a device's own catalog history is truncated or a stub, the vault opens read-only with a
diagnostic and nothing is written, instead of aborting.

## Gate 4: physical-device CJK IME (manual)

Run before any release that expands block-replacement widgets. A person with the devices does
this; no CI job can.

Platforms, each on a physical machine with the release build:

- macOS, WKWebView
- Linux, WebKitGTK
- Windows, WebView2

For each platform, with a Chinese Pinyin IME and a Korean Hangul IME:

1. Compose Pinyin and Hangul text in a paragraph, a list item and a table cell. Candidates must
   show, commit once, and not duplicate or drop characters.
2. Blur the editor (click elsewhere, switch window) during composition. The composition must
   commit or cancel cleanly, with no lost or doubled text.
3. Toggle Hangul mode mid-word. Text must not reorder.
4. Drag-select across a block widget (embed, table, callout). Selection must not flicker or
   collapse.

Record platform, OS and WebView version, IME, and pass or fail with notes in the release
notes. Any failure blocks the release.
