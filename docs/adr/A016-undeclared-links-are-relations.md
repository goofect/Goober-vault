# A016: An undeclared typed link is a relation

Status: accepted (stated by the legacy roadmap, section 6.1, and the rulebook's build order)

## Context

A link written under a property name (`linked:: [[B]]`, or `linked: ["[[B]]"]` in frontmatter) became a relation only once some other relation was declared. With no declaration the index skipped the whole refresh, so a plain vault had no relations.

## Decision

A property whose value is a `[[link]]` is stored as a relation under its own name, declared or not. An undeclared relation is plain: it has no inverse, chain or checks until it is defined.

In a list whose key is neither a declared relation nor a `relation=1` field, only the `[[...]]` items are links. `words: [one, two]` states no relation.

The index schema version moves to 44 so that existing indexes rebuild and gain these relations.
