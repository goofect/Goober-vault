# Identity and catalog

How the `IDN` rules of [the rulebook](../implementation-roadmap.md#idn-identity-and-catalog) behave. This file adds formats and edge cases, not rules. The code is mainly `crates/core/src/identity.rs` and `catalog/`.

## Vault identity

Rules: REQ-IDN-01 and REQ-IDN-02.

```json
{ "vault_id": "<id>" }
```

`vaults.json`, in app data, holds only hints of each vault's last known path. A second folder carrying a known ID asks whether it is a copy (which gets its own identity, index and drafts) or a moved vault (which keeps them). "Back up and recreate" keeps the invalid file beside the new one.

The sections below describe what the rules require. [status.md](../status.md) says which of them are built, and [A018](../adr/A018-identity-carried-between-revisions.md) says why. For a text with no revision record, the code finds a block again by a fingerprint of its path, heading path, type, text and rank among identical blocks (`fingerprint.rs`).

## Identifiers

Rules: REQ-IDN-05, REQ-IDN-06 and REQ-IDN-07.

A new ID is a random UUIDv4 with no meaning. IDs of the older `device:counter` form are read as opaque strings and are never rewritten, so no catalog needs converting and no event file is deleted for the change. An authored `^anchor` is the portable form of a block's identity: indexing links a saved anchor back to the ID it was made from.

## Revision records

Rules: REQ-IDN-19 and REQ-IDN-05.

A record is kept only for a note with block IDs. It says which IDs sat where in one exact text, so it stays true however late a sync delivers it. A block's position is a key only inside that text (INV-ANCHOR-01). When records disagree about the same text, a person's confirmation outranks an edit made in the app, which outranks an observation. Equal claims that disagree become a review.

A record is a `revision.record` event. It names the note by its ID, so a new note created at a released path starts with none, and holds the path, the hash of the exact text, the records it followed, and each block's ID, fingerprint, position, anchor and excerpt.

Bindings are restored when a device sees the file's text change, or reads a note it has not indexed. It does not happen when only the catalog changed, so two devices whose files differ never push IDs back and forth. A block that already holds an ID the record does not know keeps it. After a checkpoint only the newest 20 records of a note remain ([defaults.toml](../contracts/defaults.toml)).

## Matching

Rules: REQ-IDN-20 and REQ-IDN-04.

Matching compares a block's type and own text. It ignores line endings, Unicode form, child blocks, a trailing `^anchor` and the state of a checkbox. The heading path does not decide a match; it only orders suggestions.

| Evidence | Action |
| --- | --- |
| The text equals a recorded revision | Restore |
| An authored `^anchor` is unique in the note | Keep the ID, even if the text changed |
| A whole section, or a list item with children, is unchanged and unique before and after | Keep its IDs |
| Every longest alignment of old and new blocks pairs the same two | Keep the ID |
| An edit made in the app leaves part of the block's text | Keep the ID |
| Anything else | Review |

With `call back`, `middle`, `call back`, deleting the first `call back` leaves one alignment, so the second keeps its ID. Reducing `call back`, `call back` to one leaves two alignments, so the app asks. A block typed over completely counts as one block deleted and another inserted.

The old side of a match is the note as this device last indexed it, so matching runs when a device sees a note's text change to one with no record. A block moves its ID only if the ID has not already been moved by an edit made here or by a synced record. An ID that would attach to another block only because the text and position read the same is left unattached on this device, and becomes a review. Beyond `alignment_cells_max` old times new blocks ([defaults.toml](../contracts/defaults.toml)), the blocks that the other rules do not decide are all reviews.

In practice, two plain paragraphs that swap places in another editor leave two alignments, so one of them asks.

### Edits made in the app

Every write path (typing, checkbox, property patch, portable anchor, migration and rename rewrites) carries the IDs of the whole note through one step, then records the new text as made by the app.

The editor sends what each transaction took out and put in, so it is known which text was left. A block keeps its ID when its own text, not counting Markdown markers, survives in one block that holds no other block's text. A block typed over keeps nothing. A block split in two, or two merged, becomes a review. A block that is still all there, once, was moved by the edit, and keeps its ID.

A write that does not send edit ranges is read from the two texts. Text shared at both ends counts only where it could not belong to either end, and only by whole words. A block left alone on each side of one gap, sharing a word, is the same block.

Where the app's edit removes a block and another ID takes its place, the removal is recorded for other devices. A change only seen on disk is never recorded that way (REQ-IDN-18).

## Absence

Rules: REQ-IDN-18.

A sync tool may deliver catalog events before the Markdown they describe. A block that cannot be found is therefore only unbound on this device, and nothing about it syncs. A note counts as deleted when the app deletes it or watches an indexed file disappear. A deletion releases the path and keeps every recorded binding. An evicted or unreadable file is not missing.

A device unbinds only a block its own index held, in a note it saw change or disappear. It lists those bindings in `unbound-identities.json`, outside the vault, and a later move back onto the same text ends the entry. A new ID minted on such text names the IDs it replaces, so other devices do not see two names for one block. An `identity.orphan` record from an older version removes nothing by itself and only decides between two IDs.

## Reviews

Rules: REQ-IDN-12, REQ-IDN-14 and REQ-IDN-04.

A review lists candidate matches for an orphaned block or note, with an excerpt of the old text. A block review is raised only for an ID that an app value or a canvas card uses. Candidates in the same note come first: a block with no ID of its own that has the same `^id`, the same text, or at least half of the old words. Other notes offer a block with the same `^id` or the same text. A line under `short_line_chars` ([defaults.toml](../contracts/defaults.toml)) that is in several places is not offered as moved to another note.

Confirming writes a record every device follows. Dismissals are stored in `dismissed-reviews.json` per device, and a dismissed review returns when its set of candidates changes. A note that is only unreadable or evicted is not treated as missing, so it raises no review.

A file system ID may support a rename suggestion and never decides one, because it can be reused or can change on save.

A path whose note has an app value gets a new identity when the text there shares no block with what was last seen, and either that text is now at another path or the change happened while the app was closed. A note review offers the paths that hold the old text exactly, then those that hold at least half of its recorded blocks. Confirming restores the IDs of the recorded blocks that are found there once. A rename that only respells a name in another Unicode form keeps the identity without asking.

## Competing IDs

Rules: REQ-IDN-17, REQ-IDN-07 and REQ-IDN-22.

Two devices can each name the same block before they sync. A `same_as` record links the two IDs, every device shows the smallest ID of the linked set, and the person can undo the link.

The record is an `identity.link` event, written when a vault opens and two devices are found to have each minted an ID for one block. A block that moved onto identical text is not such a claim. Writes go to the smallest ID. Values written under either ID are read together: equal values agree, and different ones are a conflict until one is chosen.

Undoing writes `identity.unlink`. The smallest ID keeps the block, and the other keeps the values written under it, which return if the two are joined again. The latest of these two records wins, and an undone pair is never joined without being asked.

## Paths

Rules: REQ-IDN-21.

macOS and other systems can spell one accented file name in two Unicode forms. Identity lookups use one form, except where that would make two files on disk into one note.

## Temporary handles

Rules: REQ-IDN-24.

Indexing does not mint an ID for every block. A block without one gets a handle that is good only for the revision it was read from. An ID is minted when something durable needs one (REQ-IDN-13).

A handle reads `provisional:v3:<note path in hex>:<hash>`, where the hash covers the note's text and the block. Any change to the note therefore expires every handle read from it, and views of that note's blocks receive them anew. Older handles, which did not depend on the text, are no longer accepted. Aliases recorded from them by earlier versions still resolve.

A block moved in front of blocks that read the same keeps its own ID, and they keep theirs under their new places.

## Device state

Rules: REQ-IDN-23.

`device.json` sits outside the vault. A marker beside it, `device.marker`, records which file the marker itself is, so a copied folder is noticed and gets a new device ID. An unreadable `device.json` is copied aside before a new one is written. A copy of a whole disk passes that check, and is caught later as two events with one sequence (REQ-IDN-11).

## Catalog layout

Rules: REQ-IDN-08 to REQ-IDN-11 and REQ-IDN-23.

Events live under `catalog/<device-id>/`. A file holding one event is named `<sequence>-<event-id>.json`, so a sync tool or a second writer cannot overwrite it, and a checkpoint lists the IDs of the events it covers. Outside sync folders a writer may append to a segment, which rolls over at 500 events or 1 MiB, and each line carries a hash. An unterminated last line left by a crash is dropped from the local segment when the vault opens. A running app keeps what it read in memory and reads the catalog again only when a file in it is added, removed or changes size or time. Folder syncing is judged from declared sync roots and detected providers. The provider scenarios are in [catalog-sync.md](../spikes/catalog-sync.md).
