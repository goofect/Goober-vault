# Device retirement, checkpoint pruning and returning devices

Status: living spec. Roadmap revision 3 (section 5, "Device retirement", and section 12) names this file as the only place these rules are written. The text is carried over unchanged in meaning from the frozen legacy decisions D119, D138, D139 and D152 in `docs/archive/legacy-roadmap-D1-D157.md` (sections 4.2 to 4.4), so a reader no longer needs the archive. The code is `crates/core/src/catalog/` (`device_lifecycle.rs`, `checkpoints.rs`, `catalog_read.rs`).

## Terms

- A **device** is one registered writer of the vault catalog, with a device ID.
- A **checkpoint** holds the resolved catalog state, unresolved conflicts (with their head IDs, so a resolution can still cite a pruned head), the alias graph, and a vector clock. Checkpoints are ordered by vector-clock dominance, never by wall time.
- A **retirement record** says one device is retired and the last sequence number seen from it (its **cut-off**).
- `device.ack` is the event a device publishes to say it has loaded a checkpoint.

## Retiring a device

1. Any device can retire another device after the user confirms. An unconfirmed call does nothing.
2. A retired device no longer blocks pruning.
3. Events from the retired device after its cut-off are not applied.

## Checkpoints and retirement (D138)

1. A checkpoint lists the retirements it applied: each retired device ID and the last sequence seen from it.
2. A device reads every retirement record in the vault and applies its cut-off before it compacts a checkpoint.
3. A loader that knows a retirement a checkpoint does not list rejects that checkpoint with a diagnostic. It uses the newest checkpoint that does list it, or replays from event files when none does (except as the exception below allows).
4. Event files are pruned only under a checkpoint that lists every retirement the vault records.
5. The app has never shipped, so no earlier checkpoint needs repair.

**Exception (D152).** A checkpoint that does not list a retirement, but covers no unlisted retired device beyond its cut-off, holds nothing that retirement excludes. The loader still rejects it (rule 3), except when it covers events that the accepted checkpoints and the event files on disk do not supply. Then it is loaded. This keeps values visible after two devices each retire another before seeing each other's retirement: whatever was pruned was acknowledged by every device then registered, so the retiring device had seen it. A checkpoint loaded this way never authorizes pruning.

## Incomparable checkpoints (D139)

When the loader merges incomparable checkpoints (neither dominates the other), both are kept. Block locations are not taken from either snapshot. They are recomputed by replaying every `identity.transition` in causal order: vector clock first, ties broken by device ID and then sequence. Covered event files are kept until a checkpoint that dominates both exists.

## Pruning

Covered event files are pruned only when all of these hold:

1. Every registered, non-retired device has published `device.ack` for that checkpoint.
2. That checkpoint dominates every other known checkpoint.
3. That checkpoint lists every retirement the vault records.
4. The checkpoint was not loaded under the D152 exception.

## A returning retired device (D119)

A retired device that returns:

1. Registers under a new device ID. It never resumes the retired ID.
2. Loads the newest checkpoint before it publishes any new event.
3. Writes its unpublished events to a local conflict report instead of publishing them.
4. Exception to rule 3: any unpublished `identity.mint` and `alias.add` events that an authored `^anchor` in its synced Markdown files references are re-emitted as one reconciliation batch under its new device ID. If the block was already indexed elsewhere, the batch aliases it to the existing ID. Synced Markdown anchors therefore never lose their catalog history.

Restoring a device from a backup is the same case: it starts a new device and retires the old one.

## Required tests

The Stage 1 gate in the roadmap ("the full retirement, pruning, and returning-device suite") covers at least:

- a retired device cannot resume with its old identity;
- restoring device state from a backup starts a new device and retires the old one;
- a loader rejects a checkpoint that omits a known retirement and uses the newest one that lists it, or replays event files;
- two devices that each retire another before seeing each other's retirement still show every value (D152), and the checkpoint loaded that way does not authorize pruning;
- merging incomparable checkpoints recomputes block locations by replay (D139) and keeps covered event files until a dominating checkpoint exists;
- pruning waits for every registered, non-retired device's `device.ack`;
- a returning device writes unpublished events to a conflict report and re-emits only anchor-referenced `identity.mint` and `alias.add` events.

`crates/core/src/catalog/tests.rs` already has tests for most of these (for example `retired_devices_cannot_resume_with_their_old_identity`, `stale_checkpoint_without_known_retirement_is_rejected_and_replayed`, `incomparable_checkpoints_replay_block_moves_in_both_load_orders`, `concurrent_retirements_keep_values_already_pruned_into_a_checkpoint`). The anchor reconciliation batch is in `catalog/anchors.rs`. The local conflict report for unpublished events was not audited against the code; if it is missing, that is a gap, not a reason to change this text.
