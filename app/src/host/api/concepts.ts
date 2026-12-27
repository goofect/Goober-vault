// Calls for making a concept from link completion. Not spread into `host`: the editor and the
// dialog import them directly, so they stay out of the entry bundle.

import { invoke } from "@tauri-apps/api/core";
import { read } from "../transport";
import type { ConceptCard, ConceptCheck, ConceptQuery, NewConcept } from "../types";

export const conceptsApi = {
  /** The declared concept a `scheme:id` link names, or null. Writes nothing. */
  card: (link: string) => read<ConceptCard | null>("concept_card", { link }),
  /** Whether a link field of the note may name a concept at all. */
  fieldTakes: (currentNote: string, field: string) => read<boolean>("concept_field_takes", { currentNote, field }),
  /** What a new concept would be. Writes nothing. */
  check: (query: ConceptQuery) => read<ConceptCheck>("concept_check", { query }),
  /** Appends the concept and returns its `scheme:id`. Refused if another folder was opened
   *  since `openedIn`. */
  add: (concept: NewConcept, openedIn: number) => invoke<string>("concept_add", { concept, generation: openedIn }),
};
