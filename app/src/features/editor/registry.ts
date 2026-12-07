import type { VaultEvent } from "../../host/types";
import type { EditorSession } from "./session";

const live = new Set<EditorSession>();

export function registerSession(s: EditorSession): () => void {
  live.add(s);
  return () => live.delete(s);
}

/** Forward every vault event here; each open editor picks out its own note's events. */
export function dispatchToEditors(e: VaultEvent): void {
  for (const s of live) void s.handleEvent(e);
}

/** True while any open editor holds text that is not safely on disk. */
export function hasUnsavedEditors(): boolean {
  for (const s of live) {
    if (s.dirty || s.status().kind === "conflict") return true;
  }
  return false;
}
