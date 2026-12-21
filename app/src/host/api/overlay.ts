// Ontology overlay reads: labels, redirects, inferred edges with traces, qualifiers and
// declared concepts. Read-only. Every answer is empty when the vault declares nothing, so
// screens show these sections only when they have rows.

import { read } from "../transport";
import type { InferredEdges, NoteBadge, NoteOverlay, OverlayConcept } from "../types";

export const overlayApi = {
  /** The overlay of one note, or null when the path is not an indexed note. */
  noteOverlay: (path: string) => read<NoteOverlay | null>("note_overlay", { path }),
  /** Declared concepts whose label contains the query; an empty query lists them. */
  conceptSearch: (query: string, limit = 50) => read<OverlayConcept[]>("concept_search", { query, limit }),
  /** Inferred edges of one predicate between notes, for relation views. */
  inferredEdges: (predicate: string, limit = 2000) => read<InferredEdges>("inferred_edges", { predicate, limit }),
  /** Status, redirect and extra labels for the notes among `paths` that have any. */
  noteBadges: (paths: string[]) => read<NoteBadge[]>("note_badges", { paths }),
};
