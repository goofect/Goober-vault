# Catalog sync spike (D40)

The NDJSON reader, the harness, and the segment writer are implemented. Since
2026-12-15 a device writes segments only where nothing marks the vault as
sync-managed; inside any detected or declared sync folder it keeps immutable
per-event `.json` files, because no provider below has a result (D51).

## Writer (2026-12-15)

`EventLayout::for_vault` (`crates/core/src/catalog/segments.rs`) chooses the layout
when a session opens, and the CLI's `index rebuild` and checkpoint commands use the
same rule:

- **Per-event files** when `storage::sync_root_for` finds a known or declared sync
  root (`sync.json` `sync_roots`), a Syncthing or Dropbox marker, cloud placeholder
  attributes on the vault or a parent, or a network or FUSE filesystem. A folder
  synced by a tool the app does not detect (rsync, Git, a NAS client) can be declared
  in `sync_roots` to get per-event files.
- **Segments** otherwise: `<first-sequence>.ndjson`, one hashed line per event, a new
  segment after 500 events or before a line would pass 1 MiB (the harness's rule). A
  single larger line gets a segment of its own.

The two layouts mix freely in one device folder; the reader takes them in sequence
order, so a vault moved into or out of a sync folder keeps working. Crash and
pruning rules:

- A new segment is published like a per-event file (complete or not at all). An
  append is synced before the device state moves; one that fails partway is
  truncated back.
- On open, an unterminated last line in the local device's latest segment is cut
  (and an emptied segment removed). No reader accepts such a line, and leaving it
  would mark the device incomplete and pause its writes. Other devices' segments
  are never changed. A whole line whose device-state write was lost is adopted by
  the existing one-event-ahead repair.
- Pruning removes a segment once a checkpoint every active device acknowledged
  covers its last line, and only when a later file of that device exists or the
  device is retired: a device may still be appending to its latest segment.

Provider round trips are still `not run`, so a provider folder never gets segments.
When a provider row passes every scenario, the detection rule is where to allow it.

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
