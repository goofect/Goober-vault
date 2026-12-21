// Kept apart from the dialogs so their components and styles load on demand.
import { createSignal } from "solid-js";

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
