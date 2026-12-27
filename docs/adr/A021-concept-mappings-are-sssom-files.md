# A021: Concept mappings are SSSOM files

Status: accepted (agent-chosen, from a review of ontology mapping practice, 2026-12; flagged for review)

## Context

Concepts had labels and redirects but no way to say how one corresponds to a term in another vocabulary. Current practice is to publish such mappings with a predicate and a justification on every row, in SSSOM.

## Decision

Store them as SSSOM TSV files in `.notes-app/mappings/`, separate from the concept files.

- A published set is imported by copying it in, and the folder's own files are already an export.
- A concept of a read-only vocabulary pack can be mapped without writing the pack.
- The predicate is data, so the code names no relation (INV-OPEN-01).

The files are not indexed. They are read when a card, an export or a validation asks, so there is no schema change.

## Left out

Writing mappings from the app, automatic matching, chaining mappings, and mappings with more than one term on a side.
