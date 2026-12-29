# Documentation

Start with [AGENTS.md](../AGENTS.md) (how to work here) and
[architecture.md](architecture.md) (how the code works and where a change goes).

## What the app must do

| Question | Read |
| --- | --- |
| Requirements, invariants, build order, glossary | [implementation-roadmap.md](implementation-roadmap.md) (the rulebook; look up by ID, do not read it all) |
| What is built, and which check proves it | [status.md](status.md) |
| Exact values: index tables, shipped defaults, formula grammar | [contracts/](contracts/) |

## How one topic behaves

| Topic | Read |
| --- | --- |
| Vault layout, index, sync folders | [spec/storage-and-sync.md](spec/storage-and-sync.md) |
| Block IDs and the catalog | [spec/identity-and-catalog.md](spec/identity-and-catalog.md), [spec/device-retirement.md](spec/device-retirement.md) |
| Writing to a note safely, block moves | [spec/patching-and-moves.md](spec/patching-and-moves.md), [save-contract.md](save-contract.md) |
| Properties, scopes, schemas | [spec/properties-and-schemas.md](spec/properties-and-schemas.md) |
| Relations, concepts, mappings | [spec/ontology-and-relations.md](spec/ontology-and-relations.md) |
| Formulas and views | [spec/queries-and-views.md](spec/queries-and-views.md) |
| Editor, inspector, Markdown syntax | [spec/editor-and-inspector.md](spec/editor-and-inspector.md), [editor-host-contract.md](editor-host-contract.md), [obsidian-syntax.md](obsidian-syntax.md) |
| Layouts, themes, styling | [spec/workbench-and-styling.md](spec/workbench-and-styling.md), [free-form-css.md](free-form-css.md) |
| Encyclopedia Library and PDF conversion | [encyclopedia-library.md](encyclopedia-library.md) |
| Extensions and the CLI | [spec/extensions-and-cli.md](spec/extensions-and-cli.md) |
| Real-time collaboration and canvas | [spec/canvas-and-collaboration.md](spec/canvas-and-collaboration.md) |

## Running and shipping

[development.md](development.md) (setup and commands), [release-gates.md](release-gates.md),
[install.md](install.md) (for people installing the app).
