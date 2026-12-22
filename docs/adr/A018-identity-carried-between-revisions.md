# A018: Identity is carried between revisions

Status: accepted (approved with the plan for more robust note and block IDs). Changes [D4](D004.md) only in the form of new IDs: they still never reach Markdown unasked.

## Context

A block was found again by a fingerprint of its path, heading path, type, text and rank among identical blocks, and new IDs were `device_id:counter`. An audit of `main` showed by test that this loses, swaps or duplicates IDs: a catalog that syncs before its Markdown records blocks as gone on every device, two devices naming one block offline stop the vault opening, a copied device state repeats IDs, and an identical block inserted above another takes its ID.

## Decision

- New IDs are random UUIDv4. Old IDs stay valid strings.
- The catalog records which IDs sat where in each exact revision, and carries them forward.
- Only a match with one possible answer happens without asking (REQ-IDN-20).
- Nothing syncs that says a thing is gone unless a device saw it go.
- Competing IDs are linked with a reversible `same_as` record. This replaces leaving them unresolved. Values that clash surface as conflicts.
- A review keeps an excerpt of at most 120 characters in the vault.

## Alternatives

- **UUIDv7 or ULID:** both put the creation time into every export, and ULID needs a new dependency.
- **IDs derived from content or path:** they change when text is edited, and a reused path revives a dead note.
- **Fuzzy matching of edited text:** a wrong guess is saved and looks like fact. Asking is cheaper than finding it later.

## Consequences

People see more one-click reviews after editing in another app. Text of a deleted block can linger in `.notes-app/` as an excerpt. A synced folder gets one more event file for each save of a note with block IDs.
