# A004: Link-valued qualifiers resolve to `target_entity_id`

Status: accepted (agent-chosen; roadmap revision 3 has the column and no resolution rule, flagged for review)

## Context

`assertion_qualifiers.target_entity_id` exists so a qualifier such as `source:: [[Alpha]]` can be followed like an edge. A002 left it NULL. Links resolve at read time (A010), so a stored note id could go stale.

## Decision

The indexer fills `target_entity_id` for a Markdown-origin qualifier whose `value_type` is `link`, on every rebuild of those rows:

1. The first link in the value resolves to a note with the same resolver relations use. The entity is the note's `file_id`.
2. If the link has a `#^anchor` fragment and that note has a block with that authored anchor, the entity is the block's `block_id` instead.
3. If no note resolves and the target reads `scheme:id`, the entity is `concept:<scheme>:<id>` when that concept is declared (A001).
4. Otherwise it is NULL. A link that does not resolve is never guessed.

A list of links is `value_type = 'list'` and stays unresolved. The column is a foreign key with `ON DELETE SET NULL`, so a deleted note or concept clears it, and a note or concept that appears later is picked up because the qualifier rows are rebuilt whenever a note or the declared concepts change.

Propagation (A003) adds `"target"` to a propagated value when it resolved. `catalog` and `pack` qualifiers are still never written by the indexer.

## Consequences

Only `qualifiers.rs` (`LinkResolver`) changes if the roadmap later fixes another rule. The concept refresh now runs before the relation caches so a qualifier can name a concept declared in the same sync.
