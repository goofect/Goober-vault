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
only the classifier or parser was tested with constructed input; `compiled` means the
platform branch type-checks and passes clippy for that target but has not run there;
`real` means it was checked against a real mount or provider folder.

| Check | macOS | Linux | Windows |
| --- | --- | --- | --- |
| Network filesystem type (`statfs`; `GetDriveType` = remote) | real (WebDAV mount: `webdav`, not `MNT_LOCAL`) | unit (magic numbers); compiled | compiled |
| UNC path (`\\server\share`) | n/a | n/a | unit (path parsing, runs on every OS); compiled |
| Mapped network drive letter | n/a | n/a | compiled |
| FUSE filesystem | unit (type names) | unit (magic numbers); compiled | n/a |
| Placeholder attributes on files and parent folders (macOS `SF_DATALESS`; Windows recall, offline, pinned and unpinned) | not run (no evicted file available) | n/a | compiled |
| Known sync roots and provider config (`info.json`, `CloudStorage`) | real (iCloud Drive default folder); unit (temp home) | unit (temp home) | unit for paths only; compiled |
| Marker files (`.stfolder`, `.dropbox`) | unit | unit | unit |
| Declared roots and conflict patterns in `sync.json` (D61) | unit | unit | unit |
| Index and draft store refused on a network drive | real (WebDAV mount; refused before any folder is created) | compiled | compiled |
| Vault on a network drive opens with a possibly-remote warning | blocked (see below) | compiled | compiled |

Run the real checks with the opt-in probe; each variable enables one check:

```sh
NOTES_STORAGE_PROBE_NETWORK_DIR="/path/to/disposable/folder/on/a/network/mount" \
NOTES_STORAGE_PROBE_SYNC_PATH="/existing/path/inside/a/provider/folder" \
NOTES_STORAGE_PROBE_PLACEHOLDER_FILE="/disposable/evicted/file" \
cargo test -p notes-core --lib storage_detection_platform_probe -- --nocapture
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

Windows and Linux: every workspace crate type-checks and passes clippy with warnings
denied for `x86_64-pc-windows-gnu`, and `notes-core` and `notes-cli` for
`x86_64-unknown-linux-gnu`. The Tauri host was not checked for Linux, which needs the GTK
system libraries. The C dependencies were replaced by an empty-object compiler stub
(`tools/cross-check/`), which is sound for `cargo check` because nothing is linked. No binary was built or run on
either OS: a mapped drive, a UNC share and a OneDrive folder with online-only files are
still needed on Windows, and real NFS/SMB/FUSE mounts on Linux.
