# Mapping coverage report

Status: draft, waiting for approval. First of five features taken from the AIOTI "Data to Ontology Mapping Tools" paper. Order: coverage report, SHACL export, table import, value matching, vocabulary import. All are built into the app (not extensions) and each gets its own design and requirement.

## Intent

Before handing notes to another tool, see what RDF export will say under a made-up `urn:notes:` term and what it will leave out, so the gaps can be declared in `.notes-app/mapping.json` or `predicates.json`.

## What you see

A palette command, **RDF coverage**, opens a read-only dialog. `notes mapping-coverage <vault> --index <file>` prints the same.

```
RDF coverage
Types without a class          1 of 3   item
Properties without a term      2 of 5   owner (14 notes), status (9 notes)
Relations without a term       1 of 4   related (6 statements)

Left out of export
  Relations that point at no note or concept, left out: 2.
  Block properties are never exported.
```

## Rules

- A type is a schema that applies to notes. It has a class when a `subjects` rule for it in `mapping.json` lists `types`.
- A property is a file-level, non-link property that some note has. It has a term when `mapping.json` gives a usable one.
- A relation is one that is declared or stated. It has a term when `predicates.json` or a scheme's `rdf_map` gives a usable one.
- A term that is not an IRI or a declared prefix counts as missing and is listed with the reason.
- The "left out" lines are the messages the `trig-1.1` export itself reports, so the two cannot disagree.
- With no mapping file, everything is listed as missing. That is not an error.
- It writes nothing, fetches nothing, changes no exit code and adds nothing to Problems.

## Non-goals

Editing the mapping in the dialog, suggesting terms, a percentage score, checking that a term exists in its vocabulary.

## Approaches

1. **Command with a dialog, plus the CLI (picked).** One core function beside the RDF mapping; both surfaces show its result.
2. **Entries in Problems.** No new dialog, but every vault that never exports RDF would fill with warnings.
3. **CLI only.** Smallest, but the app's user would not see it.

## Left to the builder

Dialog layout (follow the existing definition dialogs), the CLI's exact line format, and the requirement's wording (`ONT-44`, provisional, with its `docs/status.md` row).
