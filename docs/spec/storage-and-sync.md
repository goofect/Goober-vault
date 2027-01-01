# Storage and sync

How the `STO` rules of [the rulebook](../implementation-roadmap.md#sto-storage-and-sync) behave. This file adds formats and edge cases, not rules. The code is mainly `crates/core/src/storage.rs`, `index/`, `vault.rs` and `note.rs`.

## Filesystem layout

```text
<vault>/
  *.md                                      portable notes & authored ^block-id anchors
  .notes-app/
    vault.json                              { "vault_id": "<id>" } — synced vault identity
    schemes/<scheme-id>.json                optional namespace, pack bindings & RDF 1.1/SKOS maps
    concepts/<scheme-id>.ndjson             optional non-file reference entries for [[ completion
    schemas/<schema-id>.schema.json         typed schemas (x-notes.{ontology, storage, ui})
    schemas/.versions/<hash>.json           immutable schema version blobs
    predicates.json                         relation algebra, qualifiers, promotion, cycle policies
    tasks.json                              declared task statuses (open | complete | excluded)
    mapping.json                            optional RDF terms for types, properties & relations
    mappings/*.sssom.tsv                    optional concept mappings (SSSOM)
    collab.json                             folders shared for co-editing (W7)
    catalog/<device-id>/<seq>-<event>.json  1 file/event in sync folders
    catalog/<device-id>/<first-seq>.ndjson  segments, outside sync folders only
    catalog/<device-id>/checkpoint-<clock-hash>.json
    materializations/                       W7 single-writer lease markers
    yrs/                                    W7 append-only Yrs CRDT update logs
    rules/*.toml                            [[derive]], [[derive_edge]], and [[style]] rules
    views/*.json                            saved views & canvas layouts (with optional lens)
    layouts/*.json                          declared panel trees & docks
    layouts.json                            the layout this folder opens in
    looks.json                              looks of notes and spaces
    backgrounds/                            pictures & videos a theme puts behind the window
    keymap.json                             key chords & `when` clauses
    migrations/*.json                       declared bulk refactors (W5)
    contexts/*.json                         deterministic context slice specs (W5)
    trash/<name>.json                       where a thing in .trash was, and when it was deleted
    extensions/<id>/manifest.json           WASM extensions (ABI v1, W4)
    themes/*.tokens.json                    theme token definitions (W2a)
    themes/<id>.css                         optional stylesheet of one theme, off per device (W2c)
    themes/bindings.json                    active theme bindings (W2a)
    themes/free-form.css                    optional user stylesheet, off per device (W2c)

<per-user app data>/                        (local, non-roaming, never synced, never in vault)
  sync.json                                 sync roots, conflict-copy patterns, chosen data folder
  vaults.json                               vault_id -> last known path hints only
  contexts-cache/                           reserved for JSON-LD 1.1 @context files; not used yet
  library/                                  W8 Encyclopedia Library & its indexes
  vocab/<pack_id>/                          read-only external vocabulary packs (MSC, MeSH, GO, WD, LCSH)
  vaults/<vault_id>/
    index.sqlite                            derived rebuildable index (WAL, synchronous=NORMAL)
    drafts.sqlite                           durable unsaved drafts (WAL, synchronous=FULL)
    device.json                             device_id, last_sequence (+ counter lock)
    device.marker                           shows when device state was restored from a copy
    unbound-identities.json                 identity records waiting to be bound
    emptied-notes.json                      notes found empty that held text before
    journal/                                block move, extraction, and rename journals
    migration-journals/                     journals of migrations being applied
    extensions-enabled.json                 device-local enabled extension IDs
    free-form-css.json                      whether custom CSS is on (W2c)
    free-form-css-boot.json                 the boot guard's record of the last start (W2c)
    dismissed-reviews.json                  dismissed orphan/relink reviews
    workspace-state.json                    active layout, tabs, geometry, zoom, col/sort overrides
```

A declaration file under `.notes-app/`, or `sync.json`, that starts with a byte order mark, as some Windows editors write it, is read like the same file without one (`settings_files_with_a_byte_order_mark_are_read_like_those_without_one`). Its content hash covers the mark.

## Where the databases live

Rules: REQ-STO-01, REQ-STO-02 and REQ-STO-09.

SQLite's WAL mode needs shared memory on one host, so a `-wal` file must never sit on a synced or remote mount. The index folder is checked before anything is created, so a refused choice leaves no folder behind inside the vault. A folder inside a declared or detected sync root is refused when the vault opens, and the app asks for a local one. A sync root declared while the vault is open only raises a warning until the next open.

## SQLite versions

Rule: REQ-STO-03.

The target is `rusqlite 0.44.0` with `libsqlite3-sys 0.41.0`, which bundles SQLite `3.55.0` (MSRV Rust `1.88`/`1.89`). The floor closes:

- the WAL-reset bug present since `3.7.0`;
- the withdrawn `3.52.0` release;
- `CVE-2026-11822` (below `3.53.2`);
- the Oct 30, 2026 CVE wave (below `3.54.0`), including `CVE-2026-119375` / `RUSTSEC-2026-0459`;
- the `3.54.0` 32-bit heap overflow.

`3.55.0` adds `SQLITE_LIMIT_CTES`. Watch lockfiles for `links = "sqlite3"` version blockers (`sqlx-sqlite 0.9.0`, `matrix-sdk-sqlite 0.19.1`, `sqlcipher-src`), and for silent transitive downgrades. `ALTER TABLE` in `3.53.0` and later adds and removes `NOT NULL` and `CHECK`, but column type changes, `UNIQUE` and foreign keys still need a table rebuild.

The legacy decision D45 accepted `3.51.3` and later `3.51` releases as well as `3.53.0` and later. The higher floor of INV-IDX-02 replaced it.

## The trash

Rules: REQ-STO-27 and REQ-STO-30. Code: `ops.rs`; Host API `path_trash`, `trash_list`, `trash_restore`.

- Deleting moves a file or folder to `<vault>/.trash/`, as Obsidian's own trash folder does. A name that is taken there gets a number. Open notes are saved first, so the last words typed go with them.
- `.notes-app/trash/<name in .trash>.json` holds `{ "from": "group/Alpha.md", "trashed_ms": 1798588800000 }`. There is one file per thing, so two synced devices never write the same one, and it goes when the thing is restored. It only remembers the place. What is listed is what `.trash` holds.
- The path in that file may come from another device. One that is absolute, hidden or steps out of the vault is not used.
- A thing with no such file, because another app deleted it, has no known place. It is listed all the same and restored to the top of the vault, as is one whose folder is now a file or a link.
- Restoring makes the old folder again when it is gone. A taken name gets a number (`Alpha 2.md`). Links are not rewritten either way, so links to a note work again once it is back under its name.
- "Undo move to trash" shows in the status bar after a delete, until something else is deleted or it is restored, and opens the note again if it was open. "Show trash" in the command palette and in the file tree's menu lists everything: it brings the layout's `trash` panel forward, or opens the list in a sheet when there is none.
- Nothing empties the trash or deletes from it.

## Rebuilding the index

Rules: REQ-STO-07 and REQ-STO-08.

The new database is built as `<index>.rebuild`, left as one self-contained file (WAL checkpointed, journal mode `DELETE`), and renamed over the index after the old `-wal` and `-shm` are removed. Where the platform refuses to rename over an open file, the old file is deleted first. A failed rebuild removes the temporary file and reports the error.

`files.path_fold` uses SQLite's `lower()`, which folds ASCII only, so non-ASCII names that differ only by case are not folded together. A `UNIQUE` form for case-insensitive volumes is not built, because nothing says how to detect such a volume and the vault walk already reports every collision.

The index is created from [schema.sql](../contracts/schema.sql) itself.

## Read-only sessions

Rules: REQ-STO-09 and REQ-STO-10.

A vault opens read-only when no local folder can hold the databases, or when its identity is broken (see [identity](identity-and-catalog.md#vault-identity)). The banner offers to choose a folder, and a rescan reads the files into the in-memory index.

While the vault is read-only, the file tree has no context menu, rename field or dragging, the note title cannot be edited, and an image pasted or dropped into a note is answered with a notice. The keys and commands that create or trash a file are still listed; the host refuses them.

## Locks

Rule: REQ-STO-11.

OS `flock()`, `fcntl()` and `lockf()` locks are cooperative guards on local files only. They give no guarantee against non-cooperative external editors, BSD NFS no-ops, byte-range emulation quirks on Linux NFS (`2.6.12` and later) and SMB (`5.5` and later), `fork()` ownership bugs and lock-upgrade races, NFSv3 NLM stale locks, NFSv4.x lease drops, or `mmap` incompatibility.

## Cloud placeholders

Rules: REQ-STO-13, REQ-STO-14, REQ-STO-15 and REQ-STO-24.

- **APFS:** check `SF_DATALESS` before reading. `stat` and `getattrlist` still materialize dataless parent directories.
- **APFS downloads (`REQ-STO-24`):** the threads that read note content set `IOPOL_MATERIALIZE_DATALESS_FILES_OFF`, and turn it on only to open or save a note that is evicted (indexing, search, link rewriting and other background work never do), and for the app's own files under `.notes-app/`. A read refused with `EDEADLK` leaves the note listed as only in the cloud. An idle indexer checks every few seconds whether such a note has been downloaded, and indexes it. A rename says how many cloud-only notes it has never read, because their links are not updated. The policy is set per thread, so listing folders and other reads behave as before.
- **Windows:** check `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`.
- **OneDrive on macOS 12.3 and later:** expect APFS and Files On-Demand to be enforced under `~/Library/CloudStorage/`.

Claims about one platform hold only for that platform (INV-PLAT-01).

A note that held text and is found empty, without the app having saved it so, is listed as emptied until it has text again or is gone. The identity keeps the hash of the last text, so a later move can still be matched (REQ-STO-15).

## Conflict copies

Rules: REQ-STO-16, REQ-STO-17 and REQ-STO-23.

Names that mark a probable conflict copy include `conflicted copy`, `.sync-conflict-*` and a second event log such as `ops-2.jsonl`. A copy counts only when the original sits beside it. A copy of the same size is reported only when the indexed content differs.

A `.sync-conflict-` file anywhere under `.notes-app/` means app files were edited on devices that could not see each other. It is reported once, naming every such copy (REQ-STO-23).

## `sync.json`

Rule: REQ-STO-18.

```json
{ "sync_roots": ["/absolute/path/to/a/synced/folder"] }
```

The file also holds custom conflict-copy patterns and the chosen index folder. A file that does not parse is left as it is and reported, never replaced.

## Import, export and backup

Rules: REQ-STO-20, REQ-STO-21 and REQ-STO-22.

The Host opens the folder and file dialogs itself. Import, export, backup, draft restore, canvas import and an extension's export take only a path picked in one of them (a backup, a new folder inside it), so a path sent by the page is not enough. Opening a vault, choosing the data folder and adding a library folder are not limited this way.

Import skips symlinks, symlink loops and special files, and reports them as skipped. A name that differs only by case from an existing one counts as a collision. A backup lists each file in a manifest and checks it against what was written.

## Provider sync scenarios

A sync folder gets segment files only after its provider passes every scenario below.

### Run against a provider folder

Use a disposable folder inside a provider-synced root. To test propagation, run the
same check on a second device and compare the created `catalog-spike-*` directory.
The harness leaves its uniquely named fixture directory in place for that check.

```sh
NOTES_CATALOG_SPIKE_ROOT="/path/to/disposable/provider-folder" \
NOTES_CATALOG_SPIKE_PROVIDER="iCloud Drive" \
cargo test -p notes-core catalog_sync_provider_spike_harness -- --nocapture
```

It appends 1,000 lines and rolls at 500 events, exercises a 1 MiB byte-limit
rollover, and writes an interrupted tail followed by a later segment. The reader
must keep only the contiguous prefix, mark the device incomplete, and leave the
later segment unapplied. Output reports local append/read times and segment sizes;
those timings do not measure remote propagation.

For the iCloud dataless case, first make a disposable test file evicted with the
provider's own controls, then point `NOTES_CATALOG_SPIKE_DATALESS_FILE` at it. The
harness checks the platform availability flag and calls the same bounded hydration
reader only when the platform marks the file unavailable. Do not use a real note.

### Results

Provider round-trip, conflict-copy, refused-delete, and dataless measurements must
be recorded here before changing the writer. Local fixture runs are reported
separately because they do not reproduce a sync provider or a second device.

One local temporary-filesystem fixture run recorded 1,000 appends in 45.615 ms and
a full reader pass in 67.590 ms. Event-count rollover produced 119,460-byte and
120,005-byte segments. The size-limit fixture rolled into two segments, with the
largest at 1,039,268 bytes. The interrupted tail stopped at sequence 1,001 as
expected. This is one local run, not a provider benchmark; dataless hydration was
not exercised.

### Results ledger (D51)

Each cell is `not run`, `pass`, or `fail` with the fallback used. Until every
provider has a row with results, D40 stays proposed, the catalog writer keeps one
file per event, and a provider with no result is unsupported for segments. Mobile
platforms are out of scope.

Scenarios: **append**, **rollover**, **interrupted** sync, **second device**
convergence, **eviction** (dataless or placeholder load under the bounded reader),
and **conflict naming** (the provider's conflict-copy name, checked against the
shipped pattern in `crates/core/src/vault.rs`).

| Provider | OS | Append | Rollover | Interrupted | Second device | Eviction | Conflict naming |
| --- | --- | --- | --- | --- | --- | --- | --- |
| iCloud Drive | macOS | not run | not run | not run | not run | not run | not run |
| iCloud Drive | Windows | not run | not run | not run | not run | not run | not run |
| Dropbox | macOS | not run | not run | not run | not run | not run | not run |
| Dropbox | Windows | not run | not run | not run | not run | not run | not run |
| Dropbox | Linux | not run | not run | not run | not run | not run | not run |
| OneDrive | macOS | not run | not run | not run | not run | not run | not run |
| OneDrive | Windows | not run | not run | not run | not run | not run | not run |
| Google Drive | macOS | not run | not run | not run | not run | not run | not run |
| Google Drive | Windows | not run | not run | not run | not run | not run | not run |
| Syncthing | macOS | not run | not run | not run | not run | not run | not run |
| Syncthing | Windows | not run | not run | not run | not run | not run | not run |
| Syncthing | Linux | not run | not run | not run | not run | not run | not run |

No provider folder or second device has been supplied, so no cell has a result.

#### Platform detection (D50, D65)

What the storage checks in `crates/core/src/storage.rs` detect, per OS. `unit` means
only the classifier, parser, marker, or attribute predicate was tested with constructed
input; `not run` means the host syscall/provider condition was not exercised; `real`
means it was checked against a real mount or provider folder.

| Check | macOS | Linux | Windows |
| --- | --- | --- | --- |
| Network filesystem type (`statfs`; `GetDriveType` = remote) | real (WebDAV mount: `webdav`, not `MNT_LOCAL`) | unit (magic numbers); Linux syscall not run | unit (GetDriveType on temp path); remote drive not run |
| UNC path (`\\server\share`) | n/a | n/a | unit (path parser); live UNC share not run |
| Mapped network drive letter | n/a | n/a | not run (no mapped drive) |
| FUSE filesystem | unit (type names); real mount not run | unit (magic numbers); real mount not run | n/a |
| Placeholder attributes on files and parent folders (macOS `SF_DATALESS`; Windows recall, offline, pinned and unpinned) | not run (no evicted file available) | n/a | unit (temp-file metadata/attribute check); cloud placeholder not run |
| Known sync roots and provider config (`info.json`, `CloudStorage`) | real (iCloud Drive default folder); unit (temp home) | unit (temp home); provider root not run | unit (markers/settings); provider root/config not run |
| Marker files (`.stfolder`, `.dropbox`) | unit | unit | unit |
| Declared roots and conflict patterns in `sync.json` (D61) | unit | unit | unit |
| Index and draft store refused on a network drive | real (WebDAV mount; refused before any folder is created) | not run (no network mount) | not run (no network drive) |
| Vault on a network drive opens with a possibly-remote warning | blocked (see below) | not run (no network mount) | not run (no remote vault) |

Run the real checks with the opt-in probe; each variable enables one check:

```sh
NOTES_STORAGE_PROBE_NETWORK_DIR="/path/to/disposable/folder/on/a/network/mount" \
NOTES_STORAGE_PROBE_SYNC_PATH="/existing/path/inside/a/provider/folder" \
NOTES_STORAGE_PROBE_PLACEHOLDER_FILE="/disposable/evicted/file" \
cargo test -p notes-core --lib storage_detection_platform_probe -- --ignored --nocapture
```

The network check writes a `storage-probe-*` folder under the given folder; the sync and
placeholder checks only read metadata. On macOS, `sh tools/storage-probe/run.sh` serves a
local WebDAV share with `tools/storage-probe/dav.py` (standard library only), mounts it,
runs the network check, and unmounts. `sh tools/cross-check/run.sh windows|linux` repeats
the cross-target clippy check below.

macOS results (2026-12-09, macOS 27.0, Apple silicon): a local stdlib WebDAV server was
mounted with `mount_webdav`. `statfs` reported it as a network filesystem; the chosen
index folder and the session store were both refused with `index_on_network_drive`, and
the server received no request, so nothing was created on the mount. Opening a vault
stored on the mount could not be measured: macOS privacy controls (Network Volumes)
deny the host app every read and write on the mount, while `statfs` still works. Granting
that permission and rerunning the probe measures the possibly-remote warning. The iCloud
Drive default folder was detected as a sync root. No evicted iCloud file was available,
and making one needs the provider's own controls, so placeholder detection was not run.

Windows (2026-12-10): `cargo test --workspace` ran on the Windows host. Unit tests
called `GetDriveType` on a temporary path and read ordinary-file cloud attributes; they
also covered UNC parsing, markers/settings, and cloud-attribute bit predicates. No remote
drive, mapped drive, live UNC share, or cloud placeholder was supplied, so those provider
conditions remain `not run`.

Linux: the cross-check uses an empty-object C compiler stub and runs `cargo check`/Clippy
only; no Linux binary or Tauri host was executed. Real NFS/SMB/FUSE mounts remain
`not run`. These OS/provider cells are left for the Stage 1 provider spike (D51, D107).
