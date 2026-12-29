// What the editor needs from the host: the agreed note read/check/save commands.
// The editor depends on this narrow interface (so tests can fake it); `hostBackend`
// adapts the Host API client. Requirements still open: docs/spec/editor-and-inspector.md.

import { host } from "../../host";
import type {
  AppPropertyRestore, AppPropertyState, HostError, NoteSource, NoteState, PropertyMoveOutcome, PropertyMoveRequest,
  Revision, SaveOutcome, SourceEdit,
} from "../../host/types";

export type { NoteSource, NoteState, Revision, SaveOutcome };

export interface EditorBackend {
  read(path: string): Promise<NoteSource>;
  /** Writes only if the file on disk is still `base`; a conflict writes nothing. */
  save(path: string, text: string, base: Revision): Promise<SaveOutcome>;
  /** Writes transaction edits against the exact base file, preserving untouched bytes. */
  saveEdits(path: string, batches: SourceEdit[][], base: Revision): Promise<SaveOutcome>;
  /** Materializes edits against exact source text, used for a parked draft or explicit overwrite. */
  applyEdits(source: string, batches: SourceEdit[][]): Promise<string>;
  check(path: string, base: Revision): Promise<NoteState>;
  /** App-only values and moves between stores, for undo across stores (D98). */
  app?: AppValueBackend;
}

export interface AppValueBackend {
  read(entity: string, key: string): Promise<AppPropertyState>;
  /** Head-checked as one batch; keys that had no value are retired. */
  restore(entity: string, restores: AppPropertyRestore[]): Promise<AppPropertyState[]>;
  /** The journaled move value path (D52, D62). */
  move(request: PropertyMoveRequest): Promise<PropertyMoveOutcome>;
}

export const hostBackend: EditorBackend = {
  read: (path) => host.noteRead(path),
  save: (path, text, base) => host.noteSave(path, text, base),
  saveEdits: (path, batches, base) => host.noteSaveEdits(path, batches, base),
  applyEdits: (source, batches) => host.noteApplyEdits(source, batches),
  check: (path, base) => host.noteCheck(path, base),
  app: {
    read: (entity, key) => host.appProperty(entity, key),
    restore: (entity, restores) => host.restoreAppProperties(entity, restores),
    move: (request) => host.propertyMove(request),
  },
};

/** Text that could not be saved (a conflict), kept outside the vault by the host for the
 *  open vault, so it survives closing the note, switching folders, and quitting. */
export interface DraftStore {
  put(path: string, text: string): Promise<void>;
  read(path: string): Promise<string | null>;
  list(): Promise<string[]>;
  remove(path: string): Promise<void>;
}

export const hostDrafts: DraftStore = {
  put: (path, text) => host.draftPut(path, text),
  read: (path) => host.draftRead(path),
  list: () => host.draftList(),
  remove: (path) => host.draftDelete(path),
};

/** Error codes that mean "this note is gone": `not_found` when the file is missing on
 *  disk, `not_in_vault` when the path is no longer in the vault snapshot. */
export const NOT_FOUND_CODES = new Set(["not_found", "not_in_vault"]);

export function hostErrorCode(e: unknown): string | null {
  return e && typeof e === "object" && "code" in e ? String((e as HostError).code) : null;
}
