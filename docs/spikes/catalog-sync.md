# Catalog sync spike (D40)

The NDJSON reader and harness are implemented. The production catalog writer stays
on immutable per-event `.json` files until provider results are reviewed and the
writer change is approved.

## Run against a provider folder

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

## Results

Provider round-trip, conflict-copy, refused-delete, and dataless measurements must
be recorded here before changing the writer. Local fixture runs are reported
separately because they do not reproduce a sync provider or a second device.

One local temporary-filesystem fixture run recorded 1,000 appends in 45.615 ms and
a full reader pass in 67.590 ms. Event-count rollover produced 119,460-byte and
120,005-byte segments. The size-limit fixture rolled into two segments, with the
largest at 1,039,268 bytes. The interrupted tail stopped at sequence 1,001 as
expected. This is one local run, not a provider benchmark; dataless hydration was
not exercised.

## Results ledger (D51)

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

### Platform detection (D50, D65)

What the storage checks in `crates/core/src/storage.rs` detect, per OS. `unit` means
only the classifier or parser was tested with constructed input; `real` means it was
checked against a real mount or provider folder. Nothing here is `real` yet.

| Check | macOS | Linux | Windows |
| --- | --- | --- | --- |
| Network filesystem type (`statfs`; `GetDriveType` = remote) | unit (type names) | unit (magic numbers) | not compiled or run |
| UNC path (`\\server\share`) | n/a | n/a | unit (path parsing, runs on every OS) |
| Mapped network drive letter | n/a | n/a | not compiled or run |
| FUSE filesystem | unit (type names) | unit (magic numbers) | n/a |
| Placeholder attributes on files and parent folders (macOS `SF_DATALESS`; Windows recall, offline, pinned and unpinned) | not run | n/a | not compiled or run |
| Known sync roots and provider config (`info.json`, `CloudStorage`) | unit (temp home) | unit (temp home) | unit for paths only; not run |
| Marker files (`.stfolder`, `.dropbox`) | unit | unit | unit |
| Declared roots and conflict patterns in `sync.json` (D61) | unit | unit | unit |
| Index and draft store refused on a network drive | not run on a real mount | not run on a real mount | not compiled or run |

The Windows branches were written against the documented API but were not built here:
this machine has no Windows target or Windows C toolchain for the bundled SQLite. They
need a Windows build and a run against a mapped drive, a UNC share and a OneDrive folder
with files online-only before any Windows cell changes.
