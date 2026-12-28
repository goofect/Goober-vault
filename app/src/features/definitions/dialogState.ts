// Kept apart from the dialogs so their components and styles load on demand.
import { createSignal } from "solid-js";
import type { ConceptCard, Coverage } from "../../host/types";

export const [defineRelationRequest, setDefineRelationRequest] = createSignal<{ name: string | null } | null>(null);

/** Opens "Define a relation" for `name`, or asks which relation first. */
export function openDefineRelation(name?: string): void {
  setDefineRelationRequest({ name: name ?? null });
}

export const [defineTypeRequest, setDefineTypeRequest] = createSignal<{ path: string } | null>(null);

/** Opens "Make a type from this note" for the note at `path`. */
export function openDefineType(path: string): void {
  setDefineTypeRequest({ path });
}

export const [newConceptRequest, setNewConceptRequest] =
  createSignal<{ name: string; done: (inner: string) => void } | null>(null);

/** Opens "New concept" for a typed name. `done` gets what to write inside the link's brackets. */
export function openNewConcept(name: string, done: (inner: string) => void): void {
  setNewConceptRequest({ name, done });
}

export const [conceptCardRequest, setConceptCardRequest] = createSignal<ConceptCard | null>(null);

export const [coverageRequest, setCoverageRequest] = createSignal<Coverage | null>(null);
