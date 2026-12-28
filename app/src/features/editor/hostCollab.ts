import { host } from "../../host";
import type { CollabBackend } from "./collab";

/** Every session of a note uses this, so the first pane to open it decides nothing. */
export const hostCollab: CollabBackend = {
  open: (key, revision) => host.collabOpen(key, revision),
  pull: (key, revision) => host.collabPull(key, revision),
  materialize: (key) => host.collabMaterialize(key),
  resolve: (key, revision, text, diskHash) => host.collabResolve(key, revision, text, diskHash),
  undo: (key, revision, redo) => host.collabUndo(key, revision, redo),
};
