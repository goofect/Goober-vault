# Ontology and relations

How the `ONT` rules of [the rulebook](../implementation-roadmap.md#ont-ontology-and-relations) behave. There is no separate ontology app and no forced form. Each step builds on ordinary notes:

| What you write | What the app shows |
| --- | --- |
| Plain `[[Target]]` | Backlinks, hover preview, and a graph edge |
| `relation:: [[Target]]`, or a link under a `promote` heading | A typed edge, tree and graph views, and domain and range checks |
| A relation with indented child bullets | Qualifiers, shown in the `record` panel and hover cards |
| Frontmatter or block properties that match schemas | The matching constraints together in the inspector |
| Declared algebra, `schemes`, and vocabulary packs | Inferred edges with traces, and concept names in `[[` completion |

A note never has to become a database record. The `entities` table is a lookup index that lets notes, blocks, concepts, and library references be linked alike.

## Undeclared relations

A typed link needs no declaration (`REQ-ONT-01`). Both of these state a `linked` relation from the note to `B`:

```markdown
- linked:: [[B]]
```

```markdown
---
linked: ["[[B]]"]
---
```

- An undeclared relation is plain. It has no inverse, chain or checks until a predicate of that name is declared.
- In a list, only the `[[...]]` items are links, so `words: [one, two]` states nothing. A list under a declared predicate, or under a schema field of kind `link`, may also name its targets without brackets.
- A target that is no note is kept as an unresolved relation.
- On the other note, what points at it appears under the same name. Where that note holds a value of its own under the name, the two are listed apart: the value stays as written, and only it can be edited. A declared inverse or symmetric relation is read together with the written value in views and formulas; the inspector still lists them apart (`REQ-ONT-04`).

## Predicates

`.notes-app/predicates.json` (and schema mirrors) declare predicates. Names come only from files.

- `inverse`, `symmetric`, `transitive` add virtual edges, limited by `max_depth` (`REQ-ONT-04`).
- `domain` lists schema IDs for the source note and `range` for the target (`REQ-ONT-06`). The range also feeds the constructor picker (`REQ-ONT-15`).
- A schema's `x-notes.children` names the predicate that holds its children (`REQ-ONT-08`).
- A declaration that cannot be read is skipped with a diagnostic (`REQ-ONT-05`).

## Defining a relation

The app writes one entry of `.notes-app/predicates.json` from four answers: the name from the other note (`inverse`), the same in both directions (`symmetric`), carries on through a chain (`transitive`), and only one per note (`cardinality: "one"`). Answering no removes the key, and with `transitive` also `max_depth`. Other entries and unknown keys stay. The file is rewritten with keys in alphabetical order and keeps its line endings. A file with invalid JSON, a repeated member, or an entry that is not an object is refused, as are answers that would add a diagnostic. It opens from the **Define** button on a row whose value is a link, or from the "Define a relation" command. The dialog writes with the vault generation it opened in, so the host refuses a save made after another folder opened; opening a folder also closes it. The chain example, the reason a box is disabled and a refusal of the other name are read as the description of that control; any other refusal describes Save. See `REQ-ONT-02` and `REQ-ONT-03`.

## Promoted links

A predicate with `promote` scope selectors turns ordinary wiki links inside matching scopes into virtual edges. Embeds and code are skipped (`REQ-ONT-07`).

## Aliases and homonyms

A frontmatter alias never silently resolves a bare link (`REQ-ONT-09`). `disambiguate_by` is declared on a link-type field. While completing inside that field, candidates whose values for those keys match the current note's values rank first; prose completion has no such ranking. A candidate's label is its name followed by `key: value` for each of its own schema's keys that has a value, in field declaration order (`REQ-ONT-10`).

## Link metrics

| Metric | Counts |
| --- | --- |
| `backlink_count` | Distinct other notes that link to or embed the note |
| `in_degree_distinct` | Distinct (predicate, source note) pairs on stored incoming edges |
| `in_edge_count` | Stored incoming edges, one per source row |

Virtual inverse and symmetric rows are for traversal and display and are not counted (`REQ-ONT-11`).

## Reserved keys

`inherit_from`, inheritance along a predicate, is deferred. A schema that names it gets an information diagnostic and only the structural axis runs (`REQ-ONT-12`).

## Nearest

`nearest("<predicate>", "key")` walks a predicate's closure nearest first and returns the closest asserted value on a note: from Markdown, the app catalog, a rule, a formula, or a virtual mirror. It ignores block values and seed defaults. Equally near values that differ are a conflict (`REQ-ONT-13`, `REQ-ONT-14`).

## Differences from the schema contract

The live index is created from `docs/contracts/schema.sql`, so the two do not differ ([A019](../adr/A019-one-schema.md)). One point is worth knowing: `links` carries `target_file_id`, `target_anchor` and `is_embed`, refreshed after every parse for `note_link_metrics`, but backlinks and relations still resolve a target when read ([A010](../adr/A010-links-resolve-at-read-time.md), `REQ-ONT-16`).

## Concept schemes

- `.notes-app/schemes/<scheme-id>.json` holds one object. `title` is required; `base_uri` and `pack_id` are optional. The id is the file name without extension and contains no `:`.
- `.notes-app/concepts/<scheme-id>.ndjson` holds one concept per line: `id` (required, unique in the file), `uri`, `status` (`active`, `deprecated`, `split`, `merged`), `labels` (`label`, `lang`, `kind`, `scope_note`), and `redirects` (`to`, `kind`, `effective_year`).
- Limits are 16 MiB and 200,000 concepts per concepts file, 64 labels per concept, and 1 MiB per scheme file (`REQ-ONT-17`).
- A concept's entity id is `concept:<scheme-id>:<id>`.
- Vocabulary packs live in `<app-data>/vocab/<pack_id>/` in the same shape, outside the vault. When the vault declares the same scheme, the vault wins and the clash is reported as `pack_scheme_shadowed` (`REQ-ONT-18`).
- A redirect to a missing concept, or one that closes a cycle, is dropped (`REQ-ONT-19`).

Completion writes `[[scheme:id|Label]]`, matching any label of an `active` concept and showing the scheme and scope note, which is what tells homonyms apart. Concepts appear only in unscoped completion (`REQ-ONT-20`).

## New concepts

Typing `[[Free Will` offers "New concept" below the matches (`REQ-ONT-32`). The app suggests the ID `free-will`: the name in lower case, with each run of characters that are not letters or digits turned into one hyphen and none left at either end. Letters of any script are kept. An ID holds letters, digits and hyphens, at most 64 characters. A new scheme also avoids the ID of a vocabulary pack scheme, which it would hide. A name with nothing to make an ID from leaves the field empty for the person to fill (`REQ-ONT-33`).

Confirming adds one line to `.notes-app/concepts/<scheme-id>.ndjson`, with a `scope_note` on the label if one was typed, and inserts `[[scheme:free-will|Free Will]]`:

```json
{"id":"free-will","labels":[{"label":"Free Will"}]}
```

A new scheme is `.notes-app/schemes/<scheme-id>.json` holding its `title`. A name cannot hold `[`, `]` or `|`, which would break the link. The ID stays when the label is edited later, so links keep working. Two devices that add the same name while apart make the same ID; if a sync tool then merges their lines, the file is skipped with a diagnostic naming the line (`REQ-ONT-17`, `REQ-ONT-34`).

Following a concept link does not open anything yet ([A007](../adr/A007-concept-completion.md)).

## Qualifiers

```markdown
- related:: [[Beta]] ^edge1
  - owner:: Alpha
```

A property on an indented child bullet is a `child_block` qualifier. An inline span in the same block is a `span` qualifier, unless its key is one of the block's relations (`REQ-ONT-21`). Each qualifier attaches through an `assertion_key` computed per note from the authored `^anchor`, or from the content and rank of the relation (`REQ-ONT-22`, `REQ-ONT-23`).

A link value records the note, the anchored block, or the declared concept it names, and is empty otherwise (`REQ-ONT-24`, [A004](../adr/A004-link-valued-qualifiers.md)).

Qualifiers stored in the catalog wait behind the [Dual-Authority Gate](../implementation-roadmap.md#dual-authority-gate) (`REQ-ONT-25`). They never point at an edge row, so rebuilding edges leaves them in place (`REQ-ONT-31`).

## Inferred edges

Input is the stored edges between notes (authored and promoted), without self edges. A derived row never feeds another rule, so cycles terminate and rule order does not matter (`REQ-ONT-26`).

| Declared as | Where | Effect |
| --- | --- | --- |
| `symmetric`, `inverse`, `transitive` | `predicates.json` | Reverse edges and paths; transitive rows have depth 2 or more |
| `sub_property_of` | `predicates.json` | An edge also holds under each named predicate, transitively |
| `[[derive_edge]]` with `id`, `predicate`, `chain` | `rules/*.toml` | A chain of 1 to 4 steps; `^name` walks a step backward (`REQ-ONT-28`) |

`propagate_qualifiers` copies up to 16 qualifier keys from Markdown-origin qualifiers in the row's trace. `derivation_json` records the rule and path. See `REQ-ONT-27` and `REQ-ONT-29`.

A `when` guard is one expression over the source note's own file-level properties. It may not read relations or the date ([A006](../adr/A006-derive-edge-guard.md)).

## Relation shapes

| Key in `predicates.json` | Flags | Diagnostic |
| --- | --- | --- |
| `asymmetric` | `a -> b` together with `b -> a` | `relation_asymmetric` |
| `irreflexive` | `a -> a` | `relation_irreflexive` |
| `disjoint_with` | Both predicates between one pair in one direction | `relation_disjoint` |
| `cycle_policy`: `ignore`, `warn`, `error` | A cycle | `relation_cycle` |

`acyclic: true` is the old spelling of `cycle_policy: "error"`. Some subjects have real cycles, so nothing is blocked (`REQ-ONT-30`).
