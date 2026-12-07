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

| Provider | Append and rollover | Interrupted sync | Dataless load | Status |
| --- | --- | --- | --- | --- |
| iCloud Drive | not run | not run | not run | no provider test folder supplied |
| Dropbox | not run | not run | not run | no provider test folder supplied |
| OneDrive | not run | not run | not run | no provider test folder supplied |
| Google Drive | not run | not run | not run | no provider test folder supplied |
| Syncthing | not run | not run | not run | no provider test folder supplied |

