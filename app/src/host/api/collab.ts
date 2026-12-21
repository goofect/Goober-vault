// Real-time collaboration on shared notes (W7). Each call names an open live session.

import { invoke } from "@tauri-apps/api/core";
import type { CollabSync } from "../types";

export const collabApi = {
  /** Shares the session's note when `.notes-app/collab.json` covers it; `off` otherwise. */
  collabOpen: (key: string, revision: number) => invoke<CollabSync>("collab_open", { key, revision }),
  /** One sync pass: writes queued local updates, applies other devices' new ones. */
  collabPull: (key: string, revision: number) => invoke<CollabSync>("collab_pull", { key, revision }),
  /** Writes the converged text to the note when this device holds the lease. */
  collabMaterialize: (key: string) => invoke<CollabSync>("collab_materialize", { key }),
  /** Finishes a three-way compare on a paused shared note (REQ-EDT-16). */
  collabResolve: (key: string, revision: number, text: string, diskHash: string) =>
    invoke<CollabSync>("collab_resolve", { key, revision, text, diskHash }),
  /** Undoes or redoes this device's last text step (D108). */
  collabUndo: (key: string, revision: number, redo: boolean) =>
    invoke<CollabSync>("collab_undo", { key, revision, redo }),
  collabSplitUndo: (key: string) => invoke<void>("collab_split_undo", { key }),
};
