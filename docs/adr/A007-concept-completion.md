# A007: Declared concepts in `[[` completion

Status: accepted (agent-chosen; roadmap revision 3 says labels "appear in `[[` autocomplete" without fixing the written link or the ranking, flagged for review)

## Context

Roadmap sections 1, 6 and 10 require homonym labels, multilingual labels and vocabulary-pack terms in `[[` completion, with hover previews, such as `Field (abstract algebra)` and `Field (physics)`. Concepts are not files (A001), and nothing read `concept_labels`.

## Decision

`LinkSuggestion` gains `concept: Option<String>`. A suggestion with `concept` set is a declared concept, not a note.

- **What gets written.** `[[scheme:id|Label]]`, where `scheme:id` is the concept's entity id without the `concept:` prefix (the form A004 already resolves) and `Label` is the label that matched, or the preferred label when that one did. The link reads well in prose and still resolves by id, so a later label edit never breaks it.
- **What matches.** Any label of an `active` concept (`pref`, `alt`, `notation`, `symbol` and `hidden`, in any language), by the same case-insensitive substring rule as note names. A concept is offered once, under its best-matching label. `deprecated`, `split` and `merged` concepts are not offered; their redirects name the concept to use.
- **What shows.** `title` is the preferred label (the one with no language first, then by language), `alias` is the matched label when it differs, and `label` is the scheme's title plus the concept's scope note when it has one (`Algebra: algebra`). That line is what tells two homonyms apart, so no `(abstract algebra)` suffix is invented in the label itself. Pack and vault concepts look the same.
- **Where.** Only unscoped completion: prose links and link fields with no declared `range` or `disambiguate_by`. A scoped field offers notes only, because a concept matches no schema.
- **Order.** Notes and concepts share the existing order (names starting with the query, then shorter, then alphabetical); a tie goes to the note. The limit covers both. Notes that share a title still get path-qualified names; a concept never counts as a duplicate title.
- A vault with no `schemes/` or `concepts/` files and no packs offers exactly what it did before.

## Consequences

The hover preview for a concept link is not built; the link resolves for qualifiers (A004) but a body link `[[scheme:id]]` to a concept is not yet a resolvable note link in views. Both are open questions for the roadmap, listed in the gap file.
