# A020: Typed links, and relations inside the note ID

## Context

A relation could be stated only by a property key or a promoting heading, so a link in prose could not say what it meant. The person also asked for relations to show in note IDs and URIs.

## Decision

- `[[name:: target]]` states `name`. It reuses the `::` of inline properties, and the name is data, never code.
- A note's full ID is its stored random ID, then `~` and a digest of its stated relations. The person chose this over a fixed ID with a derived URI.

- A note's default URI is `<base>note/<stored ID>`, and the export records the full ID beside it. At first the URI held the full ID, so a relation edit renamed the note and every export that pointed at it. The person chose a stable address.

## Why the stored ID stays

An ID made only from relations would break every saved reference on each edit, could not be computed for two notes that point at each other, and would differ between two devices that edited apart. Keeping the stored ID as the first part avoids all three: lookups use it, the digest names objects by stored ID and no minted IRI, and the digest is worked out from the files, so devices that hold the same files agree.

## Consequences

- A copied full ID says which relations the note had. It is not a permanent name for that set; use the stored ID to refer to the note.
- Typed links are not portable to Obsidian, which reads them as note names.
- The export uses RDF 1.1 statements because RDF 1.2 is deferred (`REQ-EXT-13`).
