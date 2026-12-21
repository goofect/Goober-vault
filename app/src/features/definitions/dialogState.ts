// Kept apart from the dialogs so their components and styles load on demand.
import { createSignal } from "solid-js";

export const [defineRelationRequest, setDefineRelationRequest] = createSignal<{ name: string | null } | null>(null);

/** Opens "Define a relation" for `name`, or asks which relation first. */
export function openDefineRelation(name?: string): void {
  setDefineRelationRequest({ name: name ?? null });
}
