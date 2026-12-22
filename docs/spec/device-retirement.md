# Device retirement

How the `RET` rules of [the rulebook](../implementation-roadmap.md#ret-device-retirement) behave. This file adds terms and edge cases, not rules. The rules were carried over from the frozen legacy decisions D119, D138, D139 and D152. The code is `crates/core/src/catalog/` (`device_lifecycle.rs`, `checkpoints.rs`, `catalog_read.rs`, `anchors.rs`).

## Terms

- A **device** is one registered writer of the vault catalog, with a device ID.
- A **checkpoint** holds the resolved catalog state, unresolved conflicts (with their head IDs, so a resolution can still cite a pruned head), the alias graph, and a vector clock. Checkpoints are ordered by vector-clock dominance, never by wall time.
- A **retirement record** says one device is retired and the last sequence number seen from it (its **cut-off**).
- `device.ack` is the event a device publishes to say it has loaded a checkpoint.

## Retiring a device

Rules: REQ-RET-01 to REQ-RET-03.

A retirement record names the retired device and its cut-off.

## Checkpoints and retirement

Rules: REQ-RET-04 and REQ-RET-05.

A loader that rejects a checkpoint falls back to the newest one that lists every retirement it knows, or replays from event files. The app has never shipped, so no earlier checkpoint needs repair.

## Why the exception is safe

REQ-RET-05 makes one exception, for two devices that each retire another before seeing each other's retirement. Whatever was pruned under the rejected checkpoint had been acknowledged by every device then registered, so the retiring device had already seen it. Loading it keeps those values visible.

## Incomparable checkpoints

Rules: REQ-RET-06 and REQ-RET-07.

Neither snapshot is trusted for block locations, because each saw only part of the history.

## A returning retired device

Rules: REQ-RET-08 to REQ-RET-10.

The device never resumes its retired ID. A device restored from a backup registers a new ID too, and its old ID is retired only when the person confirms (REQ-RET-10), because the original machine may still be in use. Anchored events are the exception to reporting instead of publishing, so that `^anchor`s already synced in Markdown do not lose their catalog history.

## Tests

Each rule names its tests in the rulebook. Most are in `crates/core/src/catalog/tests.rs`. The local conflict report has tests for what it contains, but no separate audit of the file a person sees.
