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

## Typed links

`[[supports:: Beta]]` links to `Beta` and says this note `supports` it (`REQ-ONT-35`). It works in a paragraph, a list item, a table cell, an embed (`![[supports:: Beta]]`) and a quoted front matter value (`author: "[[cites:: Beta]]"`), and takes `#heading` and `|label`. The editor shows the target or label and keeps the relation as its tooltip.

- The name is what a `key::` line may name: letters, digits, `_`, `-` and spaces.
- One written link states one relation. A front matter key or a `key:: ` line around it adds none, and a heading that promotes links leaves it alone.
- `[[scheme:id]]`, `[[Note#a::b]]`, `[[a.b:: c]]`, `[[Beta|x:: y]]` and `[[name:: ]]` state nothing.
- Qualifiers go on child bullets, as for any relation. Formulas and views read `supports` as a property of the note.
- Quote a link in front matter. An unquoted `[[x]]` is a YAML list: its relation is still read, but it is not a link, so a rename does not rewrite it.
- The app never writes a typed link. Obsidian reads the whole text inside the brackets as a note name, so a vault that uses them is not fully portable there.

## Predicates

`.notes-app/predicates.json` (and schema mirrors) declare predicates. Names come only from files.

- `inverse`, `symmetric`, `transitive` add virtual edges, limited by `max_depth` (`REQ-ONT-04`).
- `domain` lists schema IDs for the source note and `range` for the target (`REQ-ONT-06`). The range also feeds the constructor picker (`REQ-ONT-15`).
- A schema's `x-notes.children` names the predicate that holds its children (`REQ-ONT-08`).
- A declaration that cannot be read is skipped with a diagnostic (`REQ-ONT-05`).

## Defining a relation

The app writes one entry of `.notes-app/predicates.json` from four answers: the name from the other note (`inverse`), the same in both directions (`symmetric`), carries on through a chain (`transitive`), and only one per note (`cardinality: "one"`). Answering no removes the key, and with `transitive` also `max_depth`. Other entries and unknown keys stay. The file is rewritten with keys in alphabetical order and keeps its line endings and a byte order mark. A file with invalid JSON, a repeated member, or an entry that is not an object is refused, as are answers that would add a diagnostic. It opens from the **Define** button on a row whose value is a link, or from the "Define a relation" command. The dialog writes with the vault generation it opened in, so the host refuses a save made after another folder opened; opening a folder also closes it. The chain example, the reason a box is disabled and a refusal of the other name are read as the description of that control; any other refusal describes Save. See `REQ-ONT-02` and `REQ-ONT-03`.

## Declarations that build on each other

Each entry of `.notes-app/predicates.json` may also carry:

| Key | Meaning |
| --- | --- |
| `extends` | Relations whose `domain`, `range`, `graph`, `qualifiers` and limits (`max`, `min`, `target_max`, `closed_qualifiers`) fill what this one leaves out, nearest first |
| `term` | The vocabulary term: an IRI or `prefix:name`. It is not inherited |
| `graph` | An IRI template for the graph its statements belong to |
| `qualifiers` | Per key: `required`, `type` (`text`, `number`, `boolean`, `date`, `datetime`, `link`), `range` (schema IDs), `relation` (another relation whose `range` also applies) and `term` |

A missing or wrong qualifier is a warning on the note that wrote the relation (`relation_qualifier_missing`, `_type`, `_range`). Nothing is refused (`REQ-ONT-36`). `extends` does not make one relation imply another; that is `sub_property_of`. The Define dialog keeps these keys and does not edit them; the Relations panel does.

## What a declaration can limit

| Key | Meaning | Diagnostic |
| --- | --- | --- |
| `label`, `description` | A readable name and what the relation means. They change no check | |
| `deprecated` | Writing the relation warns | `relation_deprecated` |
| `replaced_by` | The relation to write instead. It implies `deprecated` | `relation_deprecated` |
| `abstract` | Declared only to be extended | `relation_abstract` |
| `max` | Most distinct targets one note names. `1` is `cardinality: "one"` | `relation_cardinality` |
| `min` | Fewest targets each note matching the `domain` names, so it needs a domain | `relation_min_cardinality` |
| `target_max` | Most distinct notes that name one target | `relation_target_cardinality` |
| `closed_qualifiers` | Only the keys in `qualifiers` may be said under a statement | `relation_qualifier_undeclared` |
| `qualifiers.<key>.values` | The only values, compared as written | `relation_qualifier_value` |
| `qualifiers.<key>.min`, `.max` | The number's bounds | `relation_qualifier_value` |
| `qualifiers.<key>.single` | Said at most once under a statement | `relation_qualifier_repeated` |

Counts look at what is written under that name, not at inverse or inferred rows. When only `inverse` names the other side, `max` there is this side's `target_max` and the other way round. A value that cannot be used is reported and left out. Every finding is a warning (`REQ-ONT-40`). `relation_min_cardinality` and the qualifier findings are listed in Problems; the others show on the property, like `domain` and `range`.

## The Relations panel

The `relations` panel kind, or "Show relations", which opens the layout's panel and otherwise the same panel under "Relations" in [Settings](workbench-and-styling.md#settings) (`REQ-ONT-41`). It lists every name that is declared, written in a note, or named as another relation's inverse, with how often it is written. Choosing one opens its declaration; "New relation" starts an empty one. The panel writes the whole entry, so keys it has no field for stay. A save that would add a diagnostic is refused, as is one made after the file changed.

Delete removes the entry and every mention of it in other relations (`extends`, `disjoint_with`, `sub_property_of`, `inverse`, `replaced_by`, `qualifiers.<key>.relation`). A relation whose successor is deleted stays `deprecated`. Before it deletes, the panel names those relations and the files under `.notes-app/` (`rules`, `schemas`, `views`, `contexts`, `layouts`, `mapping.json`) that quote the name. Those files and the notes are not changed, so a note keeps linking and stating the relation, now undeclared.

## Renaming a relation

"Rename" in the panel asks for a new name of letters, digits, spaces, `-` and `_`, and previews it (`REQ-ONT-42`). The preview lists each note line as it is and as it would be, the declaration files that change, the files it must skip and why, and the files that would still name the old name. Nothing is written until it is accepted, and a preview that no longer matches the vault is refused and shown again.

The run is a `rename_predicate` migration written to `.notes-app/migrations/rename-relation-<n>.json`, so it is journaled and checks each file's revision, and `notes migrate` does the same. It rewrites:

- the key of `name::` lines and `[name:: value]` spans, and front matter keys,
- the relation in `[[name:: target]]` and `![[name:: target]]`, in the text and in quoted front matter values, but not in code,
- the entry in `predicates.json` and its mentions in other entries,
- a schema's field, `required` entry and `x-notes.children`, `mapping.json` `properties`, and a scheme's `rdf_map`,
- app-stored values under that name.

Rules, views, contexts, layouts and formulas that quote the name are listed, not changed. A note that already holds the new name where it holds the old one is skipped, as is one with an unsaved draft. A skipped note keeps the old name, which then shows as undeclared and can be renamed again.

A name that is in use is refused when the old name is declared, since that would merge two relations. A name that only notes write may join another. `tags` and `aliases` are never renamed.

## Promoted links

A predicate with `promote` scope selectors turns ordinary wiki links inside matching scopes into virtual edges. Embeds and code are skipped (`REQ-ONT-07`). A `where` selector reads the block's effective properties, the same when indexing and when an extraction lists the relations it would lose: a schema default counts only when nothing is written for the key in any letter case, and two values in conflict count as none.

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

The live index is created from `docs/contracts/schema.sql`, so the two do not differ. One point is worth knowing: `links` carries `target_file_id`, `target_anchor` and `is_embed`, refreshed after every parse for `note_link_metrics`, but backlinks and relations still resolve a target when read (`REQ-ONT-16`).

## Concept schemes

- `.notes-app/schemes/<scheme-id>.json` holds one object. `title` is required; `base_uri` and `pack_id` are optional. The id is the file name without extension and contains no `:`.
- `.notes-app/concepts/<scheme-id>.ndjson` holds one concept per line: `id` (required, unique in the file), `uri`, `status` (`active`, `deprecated`, `split`, `merged`), `labels` (`label`, `lang`, `kind`, `scope_note`), and `redirects` (`to`, `kind`, `effective_year`).
- Limits are 16 MiB and 200,000 concepts per concepts file, 64 labels per concept, and 1 MiB per scheme file (`REQ-ONT-17`).
- A concept's entity id is `concept:<scheme-id>:<id>`.
- Vocabulary packs live in `<app-data>/vocab/<pack_id>/` in the same shape, outside the vault. When the vault declares the same scheme, the vault wins and the clash is reported as `pack_scheme_shadowed` (`REQ-ONT-18`).
- A redirect to a missing concept, or one that closes a cycle, is dropped (`REQ-ONT-19`).

Completion writes `[[scheme:id|Label]]`, matching any label of an `active` concept and showing the scheme and scope note, which is what tells homonyms apart. Concepts appear only in unscoped completion (`REQ-ONT-20`).

### Scheme and concept files

**`schemes/<scheme-id>.json`**: one JSON object. `title` is required (`schemes.title` is `NOT NULL`). `base_uri` and `pack_id` are optional strings. The scheme id is the file stem and must be non-empty and contain no `:`. Indexed with `origin = 'vault'`, or `origin = 'pack'` for a scheme from a vocabulary pack.

**`concepts/<scheme-id>.ndjson`**: one JSON object per line, blank lines ignored.

| Key | Meaning |
| --- | --- |
| `id` | Required, unique in the file. |
| `uri` | Optional, stored as `canonical_uri`. |
| `status` | `active` (default), `deprecated`, `split`, `merged`. |
| `labels` | Array of `{label, lang?, kind?, scope_note?}`. `kind` is `pref` (default), `alt`, `notation`, `symbol`, `hidden`. Indexed with `origin = 'scheme'`. |
| `redirects` | Array of `{to, kind, effective_year?}`. `to` is another concept id in the same scheme; `kind` is `merged_into`, `split_into` or `replaced_by`. |

A concept's entity id is `concept:<scheme-id>:<id>`, which cannot collide with note or block ids. Notes and anchored blocks are entities too (ids are their `file_id` and `block_id`); a note's title is a `pref` label and its `aliases` are `alt` labels, both with `origin = 'frontmatter'`.

**Limits.** 16 MiB and 200,000 concepts per concepts file, 64 labels per concept, 1 MiB per scheme file. A breach, an unreadable file or any invalid line skips the whole file with an `invalid_concept_declaration` diagnostic, never a partial result. A redirect to an undeclared concept, or one that would close a cycle, is dropped with a diagnostic; the table triggers stay as the backstop.

**Refresh.** The registry hash (`metadata_state.concept_hash`) is compared at each sync; rows are replaced only when it changes. Note edits never touch concept rows, and concept changes never touch note rows.

## Concept mappings

A file `.notes-app/mappings/<name>.sssom.tsv` holds correspondences in [SSSOM](https://mapping-commons.github.io/sssom/) TSV, so a published mapping set is used by copying it in. `#` lines are the YAML header; only its `curie_map` is read. The columns `subject_id`, `predicate_id`, `object_id` and `mapping_justification` are required; `predicate_modifier`, `subject_label`, `object_label` and `comment` are read when present, and other columns are ignored.

```
#curie_map:
#  other: https://other.example/
subject_id	predicate_id	object_id	mapping_justification
topics:alpha	skos:exactMatch	other:A	semapv:ManualMappingCuration
```

`scheme:id` names a concept of the vault or a pack. The app names no predicate: each row says its own.

Following a `[[scheme:id]]` link opens a card with the concept's labels, what replaced it, and every row that names it, as subject or object. The card writes nothing.

`trig-1.1` writes each row as a triple, with an `rdf:Statement` that carries `sssom:mapping_justification`. A row marked `Not` is counted and left out. A term that is no concept, IRI or declared prefix is reported and its row left out.

Problems lists a skipped file (16 MiB or 200,000 rows at most), a row that names a concept that is deprecated, split or merged, and a row that names an ID the vault's own scheme does not have.

## New concepts

Typing `[[Free Will` offers "New concept" below the matches (`REQ-ONT-32`). The app suggests the ID `free-will`: the name in lower case, with each run of characters that are not letters or digits turned into one hyphen and none left at either end. Letters of any script are kept. An ID holds letters, digits and hyphens, at most 64 characters. A new scheme also avoids the ID of a vocabulary pack scheme, which it would hide. A name with nothing to make an ID from leaves the field empty for the person to fill (`REQ-ONT-33`).

Confirming adds one line to `.notes-app/concepts/<scheme-id>.ndjson`, with a `scope_note` on the label if one was typed, and inserts `[[scheme:free-will|Free Will]]`:

```json
{"id":"free-will","labels":[{"label":"Free Will"}]}
```

A new scheme is `.notes-app/schemes/<scheme-id>.json` holding its `title`. A name cannot hold `[`, `]` or `|`, which would break the link. The ID stays when the label is edited later, so links keep working. Two devices that add the same name while apart make the same ID; if a sync tool then merges their lines, the file is skipped with a diagnostic naming the line (`REQ-ONT-17`, `REQ-ONT-34`).

Following a concept link opens its [card](#concept-mappings).

## Qualifiers

```markdown
- related:: [[Beta]] ^edge1
  - owner:: Alpha
```

A property on an indented child bullet is a `child_block` qualifier. An inline span in the same block is a `span` qualifier, unless its key is one of the block's relations (`REQ-ONT-21`). Each qualifier attaches through an `assertion_key` computed per note from the authored `^anchor`, or from the content and rank of the relation (`REQ-ONT-22`, `REQ-ONT-23`).

A link value records the note, the anchored block, or the declared concept it names, and is empty otherwise (`REQ-ONT-24`).

Qualifiers stored in the catalog wait behind the [Dual-Authority Gate](../implementation-roadmap.md#dual-authority-gate) (`REQ-ONT-25`). They never point at an edge row, so rebuilding edges leaves them in place (`REQ-ONT-31`).

## Inferred edges

Input is the stored edges between notes (authored and promoted), without self edges. A derived row never feeds another rule, so cycles terminate and rule order does not matter (`REQ-ONT-26`).

| Declared as | Where | Effect |
| --- | --- | --- |
| `symmetric`, `inverse`, `transitive` | `predicates.json` | Reverse edges and paths; transitive rows have depth 2 or more |
| `sub_property_of` | `predicates.json` | An edge also holds under each named predicate, transitively |
| `[[derive_edge]]` with `id`, `predicate`, `chain` | `rules/*.toml` | A chain of 1 to 4 steps; `^name` walks a step backward (`REQ-ONT-28`) |

`propagate_qualifiers` copies up to 16 qualifier keys from Markdown-origin qualifiers in the row's trace. `derivation_json` records the rule and path. See `REQ-ONT-27` and `REQ-ONT-29`.

A `when` guard is one expression over the source note's own file-level properties. It may not read relations or the date.

### Inference semantics

`property_chain` is no longer supported: use a `[[derive_edge]]` rule. A malformed field or
rule is skipped as a whole with an `invalid_inference_rule` diagnostic.

- **Input is stored edges only**. A derived row never feeds another rule, so a `sub_property_of` cycle terminates and rules do not depend on each other's order.
- **`sub_property`**: `predicate` is the implied predicate, `rule_id` the declaring predicate, `depth` 1. The hierarchy is followed transitively and cycle-safe; the declaring predicate is never implied by itself.
- A row is never a stored edge, a self edge, or a duplicate of the same rule. Different rules may derive the same triple, each as its own row.
- **Trace.** `derivation_json` for a rule is `{"rule", "id", "predicate", "chain": [steps], "path": [entity ids], "via": [stored edges]}`. When several paths reach the same pair, the one found first in name order is recorded.
- **Limit.** More than 500,000 rows is a breach: the cache is left empty and an `invalid_inference_rule` diagnostic says so (INV-SAFE-01).
- **`derived_rule`** rows have `rule_id` = the rule's `id` and `depth` = its step count.

`propagated_qual_json` is `{key: [{"type", "value"}, ...]}` over the **Markdown-origin** qualifiers (`span`, `child_block`) of the edges in the row's own trace, for the keys the rule's owner lists in `propagate_qualifiers`. The owner is the predicate that declares the rule, or the `derive_edge` rule itself. Values are deduplicated and sorted; the column is NULL when nothing matches. `catalog` and `pack` qualifiers are never read, so propagation stays behind the Dual-Authority Gate.

## Relation shapes

| Key in `predicates.json` | Flags | Diagnostic |
| --- | --- | --- |
| `asymmetric` | `a -> b` together with `b -> a` | `relation_asymmetric` |
| `irreflexive` | `a -> a` | `relation_irreflexive` |
| `disjoint_with` | Both predicates between one pair in one direction | `relation_disjoint` |
| `cycle_policy`: `ignore`, `warn`, `error` | A cycle | `relation_cycle` |

`acyclic: true` is the old spelling of `cycle_policy: "error"`. Some subjects have real cycles, so nothing is blocked (`REQ-ONT-30`).

## Mapping to RDF

`.notes-app/mapping.json` is optional. An unknown key, at the top or inside an entry, or a wrong shape skips the whole file with a diagnostic (`REQ-ONT-37`). An unknown field in `predicates.json` is reported and the rest of that relation is read.

A declared term is a full IRI with `//` after its scheme, a `urn:`, `tag:`, `mailto:`, `doi:`, `info:`, `did:`, `ark:`, `tel:`, `geo:`, `file:`, `data:` or `isbn:` IRI, or a name under a declared prefix. Anything else is reported and never written.

```json
{
  "base": "https://example.org/",
  "prefixes": { "ex": "https://example.org/ns#" },
  "subjects": [ { "schema": "item", "iri": "ex:item/{code}", "types": ["ex:Item"] } ],
  "properties": { "title": { "term": "ex:title", "language": "en" } }
}
```

- A subject rule applies to notes that match its schema. Its template reads `{name}` (the file name), `{id}` (the stored ID) and any property. Two notes that make one IRI both keep the default, and both are reported.
- A property rule may set `term`, `datatype`, `language`, and `as` (`literal` or `iri`).
- A relation's term is its `term`, else a scheme's `rdf_map`, else `<base>predicate/<name>`.
- A `graph` template reads `{subject.key}`, `{object.key}` and `{qualifier.key}`. When it cannot be filled the statement stays in the default graph and is reported.

## Mapping coverage

The "RDF coverage" command and `notes mapping-coverage` list which types, properties and relations `mapping.json` and `predicates.json` still give no term; qualifiers are not listed (`REQ-ONT-44`).

- A type is a schema that applies to notes. It has a class when the first `subjects` rule for it lists a usable entry in `types`, and that rule is the first match for at least one of its notes, if it has any.
- A property is a file-level property some note has with a value that is not a link or blank. It has a term when `mapping.json` gives a usable one.
- A relation is one that is declared or written. It has a term when its `term` or a scheme's `rdf_map` gives one.
- A written term that cannot be used counts as missing and is shown with the reason.
- "Left out" repeats what the `trig-1.1` export reports, once each. Block properties are never exported.

It reads the index, writes nothing and adds nothing to Problems.

## Note IDs and URIs

A note's full ID is `<stored ID>~<digest>` (`REQ-ONT-38`). The stored ID is the random one of `REQ-IDN-05` and never changes. The digest is 16 hexadecimal characters over the sorted predicate, object and graph of the relations the note states; inferred ones do not count. A note that states nothing has the stored ID alone.

The full ID changes when a relation is added, removed or points elsewhere, and returns when the relations return. Lookups drop the part after `~`, so an ID copied earlier still finds the note. The digest names a relation by its declared `term` as written, else its scheme term, else its name, a note by its stored ID, and a graph by its filled template before prefixes are expanded. So the base, the mapping file and a target's properties do not change it unless they change the graph, and two notes may point at each other.

The note's URI is its subject template IRI, else `<base>note/<stored ID>`, so a relation edit does not change it and two exports name the same note alike. `turtle-1.1` and `json-ld-1.1` use the same note URIs, base and relation terms. `trig-1.1` records the full ID beside it with `http://purl.org/dc/terms/identifier`. The default base is `urn:notes:`; the app does not register a link scheme that opens one. "Copy note ID" and "Copy note URI" are commands; `notes note-id <vault> <path or ID> --index <file>` prints both.

## RDF export

`notes graph-export --format trig-1.1` writes, for each note, its types, its file-level properties that are not links, and its relations (`REQ-ONT-39`). Each written relation also has a statement `<base>statement/<digest>`, typed `rdf:Statement` with `rdf:subject`, `rdf:predicate` and `rdf:object`, which carries the qualifiers. The digest covers the source, predicate, object, graph and qualifiers, so identical statements are one. Named graphs hold both the triple and its statement. `--include-inferred` adds inferred triples without a statement.

A list keeps its text beside its links. Left out: relations and qualifier links that point at no note or concept (reported), and block properties. This maps notes only. RML also reads CSV, JSON, XML and databases, and this does not. RDF 1.2 triple terms wait (`REQ-EXT-13`).

