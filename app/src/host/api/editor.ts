// Rendering, live editor sessions, view blocks, reading and saving notes.

import { invoke } from "@tauri-apps/api/core";
import { read, localToday } from "../transport";
import type { LiveParse, NoteSource, NoteState, Rendered, Revision, SaveOutcome, SavedViewDocument, SourceEdit, ViewBlockResult } from "../types";
import type { ViewBlockRunInput, ViewBlockSaveInput } from "../index";

export const editorApi = {
  blockIdentityPath: (blockId: string) => read<string | null>("block_identity_path", { blockId }),
  noteRender: (path: string) => read<Rendered>("note_render", { path }),
  noteRead: (path: string) => read<NoteSource>("note_read", { path }),
  noteCheck: (path: string, base: Revision) => read<NoteState>("note_check", { path, base }),
  noteSave: (path: string, text: string, base: Revision) =>
    invoke<SaveOutcome>("note_save", { path, text, base }),
  noteSaveEdits: (path: string, batches: SourceEdit[][], base: Revision) =>
    invoke<SaveOutcome>("note_save_edits", { path, batches, base }),
  noteApplyEdits: (source: string, batches: SourceEdit[][]) =>
    invoke<string>("note_apply_edits", { source, batches }),
  /** Opens or restarts an editor session's live parse (REQ-EDT-10); `source` when it is not the
   *  file on disk (a restored draft). */
  liveOpen: (key: string, path: string, revision: number, source?: string) =>
    read<LiveParse>("live_open", { key, path, revision, source: source ?? null }),
  /** Feeds coalesced edit batches; answers the reparsed blocks tagged with `revision`. */
  liveEdit: (key: string, revision: number, batches: SourceEdit[][]) =>
    read<LiveParse>("live_edit", { key, revision, batches }),
  /** Resolves a canonical block against the exact text in its live session. */
  liveBlockOrdinal: (key: string, path: string, blockId: string) =>
    read<[number, number | null]>("live_block_ordinal", { key, path, blockId }),
  liveClose: (key: string) => invoke<void>("live_close", { key }),
  /** Runs a fenced `view` block by its core-parsed ordinal and live revision. */
  viewBlockRun: (request: ViewBlockRunInput) => read<ViewBlockResult>(
    "view_block_run",
    { request: { ...request, today: localToday() } },
  ),
  /** Save as view on an inline view block: a new view file with a generated ID (D99). */
  viewBlockSave: (request: ViewBlockSaveInput) => invoke<SavedViewDocument>(
    "view_block_save",
    { request: { ...request, today: localToday() } },
  ),
};
