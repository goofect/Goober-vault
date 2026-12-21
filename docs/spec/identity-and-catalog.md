# Identity and catalog

How the `IDN` rules of [the rulebook](../implementation-roadmap.md#idn-identity-and-catalog) behave. This file adds formats and edge cases, not rules. The code is mainly `crates/core/src/identity.rs` and `catalog/`.

## Vault identity

Rules: REQ-IDN-01 and REQ-IDN-02.

```json
{ "vault_id": "<id>" }
```

`vaults.json`, in app data, holds only hints of each vault's last known path. A second folder carrying a known ID asks whether it is a copy (which gets its own identity, index and drafts) or a moved vault (which keeps them). "Back up and recreate" keeps the invalid file beside the new one.

## Block identity

Rules: REQ-IDN-05, REQ-IDN-06 and REQ-IDN-07.

A block's fingerprint ignores line endings and Unicode normalization differences, so re-saving a file does not mint new IDs. An authored `^anchor` is the portable form of a block's identity: indexing links a saved anchor back to the ID it was made from. Durable keys never come from sibling ordinals (INV-ANCHOR-01).

## Catalog layout

Rules: REQ-IDN-08 to REQ-IDN-11.

Events live under `catalog/<device-id>/`. Outside sync folders a writer may append to a segment, which rolls over at 500 events or 1 MiB, and each line carries a hash. An unterminated last line left by a crash is dropped from the local segment when the vault opens. Folder syncing is judged from declared sync roots and detected providers. The provider scenarios are in [catalog-sync.md](../spikes/catalog-sync.md).

## Reviews

Rules: REQ-IDN-12 and REQ-IDN-14.

A review lists candidate matches for an orphaned block or note. Dismissals are stored in `dismissed-reviews.json` per device, and a dismissed review returns when its set of candidates changes. A note that is only unreadable or evicted is not treated as missing, so it raises no review.
