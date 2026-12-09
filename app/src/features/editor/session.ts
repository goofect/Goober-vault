// One open note in the editor: its base revision, save queue, and how it reacts to
// external changes. Independent of CodeMirror; the view is reached through EditorBuffer.
//
// Invariants:
// - At most one save is in flight. Saves requested meanwhile coalesce into one follow-up.
// - A save always names `base`, the revision the buffer was last loaded or saved as. The
//   host refuses it if the disk differs, so an external change is never overwritten
//   silently. Overwriting happens only through keepMine(), an explicit choice.
// - Vault events for this note that arrive during a save are deferred until it settles,
//   so the echo of our own write (same hash as the new base) is recognised and ignored.
// - A dirty buffer is never replaced from disk. A clean one is, silently.
// - Nothing ever asks the person to save. Edits save themselves; text that cannot be
//   saved (a conflict) is handed back by close() so it can be restored, never dropped.

import { createSignal, type Accessor } from "solid-js";
import { redo, undo, history } from "@codemirror/commands";
import { Annotation, ChangeSet, EditorState, Transaction, type EditorSelection, type StateCommand } from "@codemirror/state";
import type { SourceEdit, VaultEvent } from "../../host/types";
import { hostErrorCode, NOT_FOUND_CODES, type EditorBackend, type Revision } from "./contract";
import type { LiveSync } from "./liveSync";

export type ConflictReason = "save_rejected" | "changed_on_disk" | "removed";
/** Files the editor could not write back byte for byte. */
export type ReadOnlyReason = "not_utf8" | "vault_read_only";

/** CodeMirror sees LF line breaks and omits the UTF-8 BOM; Rust maps edits to exact bytes. */
export function editorTextOf(text: string): string {
  return text.replace(/^\uFEFF/, "").replace(/\r\n|\r/g, "\n");
}

export type EditorStatus =
  | { kind: "loading" }
  | { kind: "clean" }
  | { kind: "dirty" }
  | { kind: "saving" }
  | { kind: "conflict"; reason: ConflictReason; disk: Revision | null }
  | { kind: "read_only"; reason: ReadOnlyReason }
  | { kind: "error"; message: string };

export interface EditorBuffer {
  getText(): string;
  /** Replaces the LF-normalized editor document. Must not be reported through noteEdit(). */
  replaceText(text: string, lineSeparator: string, origin?: "cli" | "external"): void;
  /** Applies a session transaction to this view without recording view-local history. */
  applyEdits(edits: SourceEdit[], change?: { source: string; origin: SessionTransactionOrigin }): void;
  setReadOnly(readOnly: boolean): void;
}

export type SessionTransactionOrigin = "editor" | "inspector" | "task" | "merge" | "cli" | "external";

/** ChangeSets identify their source note and the action that produced them (W7). */
export const sessionChange = Annotation.define<{ source: string; origin: SessionTransactionOrigin }>();
/** A peer view must not send a session transaction back to its owner. */
export const fromSession = Annotation.define<boolean>();

export const AUTOSAVE_MS = 1500;

/** The stable session key uses the catalog entity ID once indexing has minted it. */
export function editorSessionKey(vaultKey: string, path: string, noteEntityId: string | null = null): string {
  return noteEntityId === null
    ? JSON.stringify([vaultKey, "path", path])
    : JSON.stringify([vaultKey, "note", noteEntityId]);
}

export interface ConflictSnapshot {
  base: string;
  draft: string;
  disk: string;
  diskRevision: Revision;
  generation: number;
}

export type CompareApplyResult = "saved" | "stale_draft" | "stale_disk" | "save_failed" | "not_conflicted";

export class SessionDirtyError extends Error {
  readonly code = "session_dirty";
  constructor() { super("The open note has unsaved changes or a conflict."); }
}

function errorMessage(e: unknown): string {
  return e && typeof e === "object" && "message" in e ? String((e as { message: unknown }).message) : String(e);
}

export class EditorSession {
  /** The canonical state is the only state with a history field. Views own selection and viewport. */
  private state = EditorState.create({ extensions: [history()] });
  private readonly buffers = new Set<EditorBuffer>();
  readonly path: Accessor<string>;
  readonly status: Accessor<EditorStatus>;
  /** The disk version, while the person is comparing it with theirs. */
  readonly diskText: Accessor<string | null>;
  private setPath: (p: string) => void;
  private setStatus: (s: EditorStatus) => void;
  private setDiskText: (t: string | null) => void;

  private base: Revision | null = null;
  /** Exact text at `base`; pending edits stay in CodeMirror UTF-16 coordinates. */
  private baseSource: string | null = null;
  private pendingEdits: SourceEdit[][] = [];
  private untrackedEditGen = 0;
  private editGen = 0;
  private savedGen = 0;
  private inFlight: Promise<void> | null = null;
  private saveAgain = false;
  private deferred: VaultEvent[] = [];
  private timer: ReturnType<typeof setTimeout> | undefined;
  private closed = false;
  private sourceLineSeparator = "\n";
  private cliPatchPending = false;
  private noteEntityId: string | null = null;
  private noteIdentityRegistrar: ((id: string) => boolean) | null = null;

  constructor(
    readonly vaultKey: string,
    path: string,
    private readonly backend: EditorBackend,
    private readonly autosaveMs = AUTOSAVE_MS,
    /** The core's live parse of this note (7.2), kept in step with every edit. */
    readonly live: LiveSync | null = null,
  ) {
    [this.path, this.setPath] = createSignal(path);
    [this.status, this.setStatus] = createSignal<EditorStatus>({ kind: "loading" });
    [this.diskText, this.setDiskText] = createSignal<string | null>(null);
  }

  get registryKey(): string {
    return editorSessionKey(this.vaultKey, this.path(), this.noteEntityId);
  }

  get catalogEntityId(): string | null {
    return this.noteEntityId;
  }

  /** The registry rekeys atomically when the core reports the first indexed ID. */
  setNoteIdentityRegistrar(registrar: (id: string) => boolean): void {
    this.noteIdentityRegistrar = registrar;
  }

  /** Keeps the temporary path key until the core has minted this note's catalog ID. */
  adoptNoteEntityId(id: string): boolean {
    if (!id) return false;
    if (this.noteEntityId === id) return true;
    if (this.noteEntityId !== null) return false;
    if (this.noteIdentityRegistrar && !this.noteIdentityRegistrar(id)) return false;
    this.noteEntityId = id;
    return true;
  }

  get text(): string {
    return this.state.doc.toString();
  }

  /** Adds a pane to this note's canonical session. The returned function detaches it. */
  attachBuffer(buffer: EditorBuffer): () => void {
    this.buffers.add(buffer);
    buffer.replaceText(this.text, this.sourceLineSeparator);
    buffer.setReadOnly(this.status().kind === "read_only");
    return () => this.buffers.delete(buffer);
  }

  get dirty(): boolean {
    return this.editGen !== this.savedGen;
  }

  /** The text that is not on disk (edits not yet saved, or a conflict), or null. */
  async unsavedText(): Promise<string | null> {
    return this.dirty || this.status().kind === "conflict" ? this.materializeCurrent() : null;
  }

  get baseRevision(): Revision | null {
    return this.base;
  }

  get generation(): number { return this.editGen; }

  async load(): Promise<void> {
    this.setStatus({ kind: "loading" });
    try {
      const doc = await this.backend.read(this.path());
      if (this.closed) return;
      if (doc.note_entity_id && !this.adoptNoteEntityId(doc.note_entity_id)) {
        this.fail(new Error("This note identity is already open at another path. Close that session before reopening it here."));
        return;
      }
      this.adoptDisk(doc.text, doc.revision, !doc.lossy, doc.vault_read_only);
    } catch (e) {
      this.fail(e);
    }
  }

  /** Called by the view for every change the person makes. */
  noteEdit(
    edits?: SourceEdit[],
    source?: EditorBuffer,
    selection?: EditorSelection,
    userEvent?: string,
  ): void {
    if (this.cliPatchPending) return;
    this.editGen++;
    if (edits) this.pendingEdits.push(edits);
    else this.untrackedEditGen = this.editGen;
    if (edits) {
      const changes = ChangeSet.of(edits, this.state.doc.length);
      const origin = userEvent === "task.toggle" ? "task" as const : "editor" as const;
      const annotations = [sessionChange.of({ source: this.path(), origin })];
      this.state = this.state.update({
        changes,
        selection,
        annotations: userEvent ? [...annotations, Transaction.userEvent.of(userEvent)] : annotations,
      }).state;
      const change = { source: this.path(), origin };
      for (const buffer of this.buffers) if (buffer !== source) buffer.applyEdits(edits, change);
    }
    if (this.live) {
      // Editor coordinates are those of the LF text, so the buffer restarts it exactly.
      if (!edits || this.live.needsReset) void this.live.reset(this.text);
      else this.live.push(edits);
    }
    const s = this.status();
    if (s.kind === "clean" || s.kind === "dirty" || s.kind === "error") {
      this.setStatus({ kind: "dirty" });
      this.scheduleAutosave();
    }
  }

  /** Saves if dirty. Does nothing while loading, read-only or in conflict. */
  save(): Promise<void> {
    if (this.inFlight) {
      this.saveAgain = true;
      return this.inFlight;
    }
    const kind = this.status().kind;
    if (!this.base || !this.dirty || kind === "loading" || kind === "read_only" || kind === "conflict") {
      return Promise.resolve();
    }
    return this.runSave(this.base);
  }

  async handleEvent(e: VaultEvent): Promise<void> {
    if (e.type === "file_renamed") {
      if (e.from === this.path()) {
        if (e.in_app) {
          this.setPath(e.to);
          this.live?.rename(e.to);
        } else {
          this.conflict("removed", null);
        }
      }
      return;
    }
    if (!("path" in e) || e.path !== this.path()) return;
    if (this.cliPatchPending) {
      this.deferred.push(e);
      return;
    }
    if (this.inFlight) {
      this.deferred.push(e);
      return;
    }
    switch (e.type) {
      case "file_changed":
      case "note_saved":
        await this.diskChanged(e.revision);
        break;
      case "file_removed":
        this.conflict("removed", null);
        break;
      case "file_created":
        await this.checkDisk();
        break;
    }
  }

  /** Compares with the disk directly; covers watcher events that were missed. */
  async checkDisk(): Promise<void> {
    if (!this.base || this.inFlight || this.status().kind === "loading") return;
    try {
      const st = await this.backend.check(this.path(), this.base);
      if (st.state === "changed") await this.diskChanged(st.disk);
      else if (st.state === "missing") this.conflict("removed", null);
      else if (this.status().kind === "conflict") this.setStatus({ kind: this.dirty ? "dirty" : "clean" });
    } catch (e) {
      this.fail(e);
    }
  }

  /** Conflict resolution: discard the buffer and take the disk version. */
  async reloadFromDisk(): Promise<void> {
    if (this.inFlight) await this.inFlight;
    try {
      const doc = await this.backend.read(this.path());
      this.adoptDisk(doc.text, doc.revision, !doc.lossy, doc.vault_read_only);
    } catch (e) {
      this.fail(e);
    }
  }

  /** Conflict resolution: write the buffer over whatever is on disk now, by choice. */
  async keepMine(): Promise<void> {
    if (this.inFlight) await this.inFlight;
    if (!this.base) return;
    try {
      const st = await this.backend.check(this.path(), this.base);
      if (st.state === "missing") {
        this.conflict("removed", null);
        return;
      }
      this.setDiskText(null);
      const exactMine = await this.materializeCurrent();
      await this.runSave(st.state === "changed" ? st.disk : this.base, exactMine);
    } catch (e) {
      this.fail(e);
    }
  }

  async showDisk(): Promise<void> {
    try {
      this.setDiskText(editorTextOf((await this.backend.read(this.path())).text));
    } catch (e) {
      this.fail(e);
    }
  }

  hideDisk(): void {
    this.setDiskText(null);
  }

  /** Reads all three versions without changing the session or its buffers. */
  async conflictSnapshot(): Promise<ConflictSnapshot> {
    if (!this.baseSource || !this.base || this.status().kind !== "conflict") {
      throw new Error("There is no open note conflict to compare.");
    }
    const generation = this.editGen;
    const base = editorTextOf(this.baseSource);
    const draft = this.text;
    const doc = await this.backend.read(this.path());
    if (doc.lossy) throw new Error("The file on disk is not valid UTF-8 and cannot be compared safely.");
    this.setDiskText(editorTextOf(doc.text));
    return {
      base,
      draft,
      disk: editorTextOf(doc.text),
      diskRevision: doc.revision,
      generation,
    };
  }

  /** Applies a confirmed three-way result only if the compared draft and disk are still
   *  current. It rebases the selected text on the disk revision and uses the normal
   *  revision-checked save path. */
  async applyConflictCompare(snapshot: ConflictSnapshot, mergedText: string): Promise<CompareApplyResult> {
    if (this.status().kind !== "conflict") return "not_conflicted";
    if (snapshot.generation !== this.editGen || snapshot.draft !== this.text) return "stale_draft";
    const doc = await this.backend.read(this.path());
    if (snapshot.generation !== this.editGen || snapshot.draft !== this.text) return "stale_draft";
    if (doc.lossy) throw new Error("The file on disk is not valid UTF-8 and cannot be compared safely.");
    if (doc.revision.hash !== snapshot.diskRevision.hash) {
      this.setDiskText(editorTextOf(doc.text));
      this.conflict("changed_on_disk", doc.revision);
      return "stale_disk";
    }

    const diskText = editorTextOf(doc.text);
    const edit = oneEditorEdit(diskText, mergedText);
    this.base = doc.revision;
    this.baseSource = doc.text;
    this.pendingEdits = [];
    this.untrackedEditGen = 0;
    this.sourceLineSeparator = lineSeparatorOf(doc.text);
    this.resetState(diskText);
    this.broadcastText("external");
    for (const buffer of this.buffers) buffer.setReadOnly(false);
    this.savedGen = this.editGen;
    this.setDiskText(null);
    this.setStatus({ kind: "clean" });
    void this.live?.reset(doc.text);
    if (edit) this.applySessionEdits([edit], "merge");
    await this.save();
    const status = this.status();
    return status.kind === "clean" ? "saved" : status.kind === "conflict" ? "stale_disk" : "save_failed";
  }

  /** Receives a CLI patch for a clean, open note. The disk compare-and-swap is still
   *  authoritative; a successful patch reloads every view and resets shared undo. */
  async applyCliPatch(batches: SourceEdit[][]): Promise<void> {
    if (this.inFlight) await this.inFlight;
    if (this.dirty || this.status().kind !== "clean" || !this.base || !this.baseSource) {
      throw new SessionDirtyError();
    }
    if (batches.every((batch) => batch.length === 0)) return;

    const generation = this.editGen;
    const path = this.path();
    const base = this.base;
    const source = await this.backend.applyEdits(this.baseSource, batches);
    if (this.editGen !== generation || this.dirty || this.status().kind !== "clean") {
      throw new SessionDirtyError();
    }

    this.cliPatchPending = true;
    this.setStatus({ kind: "saving" });
    for (const buffer of this.buffers) buffer.setReadOnly(true);
    let applied = false;
    let failure: unknown;
    const attempt = (async () => {
      try {
        const outcome = await this.backend.saveEdits(path, batches, base);
        if (outcome.outcome === "conflict") {
          this.conflict("changed_on_disk", outcome.disk);
          failure = new Error("The CLI patch conflicted with a newer disk revision.");
          return;
        }
        this.adoptDisk(source, outcome.revision, true, false, "cli");
        applied = true;
      } catch (error) {
        failure = error;
        this.fail(error);
      } finally {
        this.cliPatchPending = false;
        if (this.status().kind === "error" || this.status().kind === "conflict") {
          for (const buffer of this.buffers) buffer.setReadOnly(false);
        }
      }
    })();
    this.inFlight = attempt.then(async () => {
      this.inFlight = null;
      for (const event of this.deferred.splice(0)) await this.handleEvent(event);
      if (this.saveAgain) {
        this.saveAgain = false;
        await this.save();
      }
    });
    await this.inFlight;
    if (!applied) throw failure ?? new Error("The CLI patch could not be applied.");
  }

  /** Detaches from the view, flushes a pending save, and returns the text that is still
   *  not on disk (a conflict, or a failed save), or null when everything was saved.
   *  The view moves on to the next note at once, so every later save and reload works on
   *  a snapshot of this note's text, never on the view. */
  async close(): Promise<string | null> {
    if (this.closed) return null;
    this.closed = true;
    clearTimeout(this.timer);
    this.live?.close();
    if (this.dirty) await this.save();
    while (this.inFlight) await this.inFlight;
    return this.dirty || this.status().kind === "conflict" ? this.materializeCurrent(this.text) : null;
  }

  /** Puts back text that close() returned for this note. It is never saved on its own:
   *  when it differs from the disk, the person chooses, as in any conflict. */
  restore(mine: string): boolean {
    const kind = this.status().kind;
    if (kind === "loading" || kind === "read_only") return false;
    if (kind !== "conflict" && mine === this.text) return true;
    this.baseSource = mine;
    this.pendingEdits = [];
    this.untrackedEditGen = 0;
    this.resetState(mine);
    this.broadcastText();
    void this.live?.reset(mine);
    this.editGen++;
    if (kind !== "conflict") {
      if (this.base) this.conflict("changed_on_disk", this.base);
      else this.conflict("removed", null);
    }
    return true;
  }

  private adoptDisk(
    text: string,
    revision: Revision,
    utf8: boolean,
    vaultReadOnly = false,
    origin: "cli" | "external" = "external",
  ): void {
    const readOnly: ReadOnlyReason | null = !utf8 ? "not_utf8" : vaultReadOnly ? "vault_read_only" : null;
    this.baseSource = text;
    this.pendingEdits = [];
    this.untrackedEditGen = 0;
    this.sourceLineSeparator = lineSeparatorOf(text);
    this.resetState(text);
    this.broadcastText(origin);
    for (const buffer of this.buffers) buffer.setReadOnly(readOnly !== null);
    if (utf8) void this.live?.reset(text);
    this.base = revision;
    this.savedGen = this.editGen;
    this.setDiskText(null);
    this.setStatus(readOnly ? { kind: "read_only", reason: readOnly } : { kind: "clean" });
  }

  private async diskChanged(disk: Revision): Promise<void> {
    if (this.base && disk.hash === this.base.hash) return; // our own write, or no change
    const kind = this.status().kind;
    if (kind === "loading") return; // the load in progress reads the latest version
    if (this.dirty || kind === "conflict") {
      this.conflict("changed_on_disk", disk);
      return;
    }
    const genAtStart = this.editGen;
    try {
      const doc = await this.backend.read(this.path());
      // The person typed while the new version was being read: keep their text.
      if (this.editGen !== genAtStart) this.conflict("changed_on_disk", doc.revision);
      else this.adoptDisk(doc.text, doc.revision, !doc.lossy, doc.vault_read_only);
    } catch (e) {
      this.fail(e);
    }
  }

  private async materializeCurrent(fallbackText = this.text): Promise<string> {
    if (!this.baseSource || this.untrackedEditGen !== 0) return fallbackText;
    return this.backend.applyEdits(this.baseSource, this.pendingEdits);
  }

  private runSave(base: Revision, overwriteSource?: string): Promise<void> {
    clearTimeout(this.timer);
    const gen = this.editGen;
    const text = this.text;
    const batches = this.pendingEdits.slice();
    const batchCount = batches.length;
    const untrackedAtSnapshot = this.untrackedEditGen !== 0 && this.untrackedEditGen <= gen;
    const path = this.path();
    this.setStatus({ kind: "saving" });
    const attempt = (async () => {
      try {
        const exactSource = overwriteSource ?? (untrackedAtSnapshot || !this.baseSource
          ? text
          : await this.backend.applyEdits(this.baseSource, batches));
        const r = overwriteSource !== undefined || untrackedAtSnapshot || !this.baseSource
          ? await this.backend.save(path, exactSource, base)
          : await this.backend.saveEdits(path, batches, base);
        if (r.outcome === "saved") {
          this.base = r.revision;
          this.baseSource = exactSource;
          this.pendingEdits.splice(0, batchCount);
          if (untrackedAtSnapshot && this.untrackedEditGen <= gen) this.untrackedEditGen = 0;
          this.savedGen = gen;
          this.setStatus({ kind: this.dirty ? "dirty" : "clean" });
          if (this.dirty) this.scheduleAutosave();
        } else {
          this.conflict("save_rejected", r.disk);
        }
      } catch (e) {
        await this.saveFailed(path, base, e);
      }
    })();
    this.inFlight = attempt.then(async () => {
      this.inFlight = null;
      for (const e of this.deferred.splice(0)) await this.handleEvent(e);
      if (this.saveAgain) {
        this.saveAgain = false;
        await this.save();
      }
    });
    return this.inFlight;
  }

  private conflict(reason: ConflictReason, disk: Revision | null): void {
    clearTimeout(this.timer);
    this.setStatus({ kind: "conflict", reason, disk });
  }

  /** A failed save may mean the file is gone. The host says so with a not-found code;
   *  for any other error, ask the disk before showing a generic error. */
  private async saveFailed(path: string, base: Revision, e: unknown): Promise<void> {
    if (NOT_FOUND_CODES.has(hostErrorCode(e) ?? "")) return this.conflict("removed", null);
    try {
      if ((await this.backend.check(path, base)).state === "missing") {
        this.conflict("removed", null);
        return;
      }
    } catch {
      /* fall through to the original error */
    }
    this.fail(e);
  }

  private fail(e: unknown): void {
    if (NOT_FOUND_CODES.has(hostErrorCode(e) ?? "")) this.conflict("removed", null);
    else this.setStatus({ kind: "error", message: errorMessage(e) });
  }

  private scheduleAutosave(): void {
    if (this.closed) return;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.save(), this.autosaveMs);
  }

  /** Inspector and task transactions enter the same history as typing. */
  applySessionEdits(edits: SourceEdit[], origin: Exclude<SessionTransactionOrigin, "editor" | "external" | "cli">): void {
    if (edits.length === 0 || this.cliPatchPending) return;
    this.editGen++;
    this.pendingEdits.push(edits);
    const changes = ChangeSet.of(edits, this.state.doc.length);
    this.state = this.state.update({
      changes,
      annotations: [sessionChange.of({ source: this.path(), origin }), Transaction.userEvent.of(origin)],
    }).state;
    const change = { source: this.path(), origin };
    for (const buffer of this.buffers) buffer.applyEdits(edits, change);
    if (this.live) this.live.needsReset ? void this.live.reset(this.text) : this.live.push(edits);
    const s = this.status();
    if (s.kind === "clean" || s.kind === "dirty" || s.kind === "error") {
      this.setStatus({ kind: "dirty" });
      this.scheduleAutosave();
    }
  }

  applySessionEditsIfCurrent(
    edits: SourceEdit[],
    origin: Exclude<SessionTransactionOrigin, "editor" | "external" | "cli">,
    expectedText: string,
    expectedGeneration: number,
  ): boolean {
    if (this.cliPatchPending || this.text !== expectedText || this.editGen !== expectedGeneration || this.status().kind === "conflict") return false;
    this.applySessionEdits(edits, origin);
    return true;
  }

  undo(): boolean { return !this.cliPatchPending && this.runHistory(undo); }
  redo(): boolean { return !this.cliPatchPending && this.runHistory(redo); }

  private runHistory(command: StateCommand): boolean {
    let ran = false;
    command({
      state: this.state,
      dispatch: (tr) => {
        if (!tr.docChanged) return;
        ran = true;
        this.state = tr.state;
        const edits: SourceEdit[] = [];
        tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
          edits.push({ from, to, insert: insert.toString() });
        });
        for (const buffer of this.buffers) buffer.applyEdits(edits, { source: this.path(), origin: "editor" });
        this.recordHistoryEdit(edits);
      },
    });
    return ran;
  }

  private recordHistoryEdit(edits: SourceEdit[]): void {
    this.editGen++;
    this.pendingEdits.push(edits);
    if (this.live) this.live.needsReset ? void this.live.reset(this.text) : this.live.push(edits);
    const s = this.status();
    if (s.kind === "clean" || s.kind === "dirty" || s.kind === "error") {
      this.setStatus({ kind: "dirty" });
      this.scheduleAutosave();
    }
  }

  private resetState(source: string): void {
    this.state = EditorState.create({ doc: editorTextOf(source), extensions: [history()] });
  }

  private broadcastText(origin: "cli" | "external" = "external"): void {
    for (const buffer of this.buffers) buffer.replaceText(this.text, this.sourceLineSeparator, origin);
  }
}

function oneEditorEdit(before: string, after: string): SourceEdit | null {
  if (before === after) return null;
  const left = Array.from(before);
  const right = Array.from(after);
  let prefix = 0;
  while (prefix < left.length && prefix < right.length && left[prefix] === right[prefix]) prefix++;
  let suffix = 0;
  while (
    suffix < left.length - prefix && suffix < right.length - prefix &&
    left[left.length - suffix - 1] === right[right.length - suffix - 1]
  ) suffix++;
  const from = left.slice(0, prefix).join("").length;
  const to = before.length - left.slice(left.length - suffix).join("").length;
  return {
    from,
    to,
    insert: right.slice(prefix, right.length - suffix).join(""),
  };
}

function lineSeparatorOf(source: string): string {
  const match = source.match(/\r\n|\r|\n/);
  return match?.[0] ?? "\n";
}
