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
// - Typing that never pauses is still saved, at most AUTOSAVE_MAX_MS after it began.
// - Text that cannot be saved while the note is open goes to the draft store, not only to
//   memory, and leaves it again once it is saved or discarded (draftKeeper.ts).
// - A stored draft the session could not take in (the note is locked) is never written over
//   or removed; it is offered once the note can be written.

import { createSignal, type Accessor } from "solid-js";
import { redo, undo, history, invertedEffects, isolateHistory } from "@codemirror/commands";
import { Annotation, ChangeSet, EditorState, StateEffect, Transaction, type EditorSelection, type StateCommand } from "@codemirror/state";
import type {
  AppPropertyRestore, NoteSource, PropertyMoveOutcome, PropertyMoveRequest, PropertyTarget, SourceEdit, VaultEvent,
} from "../../host/types";
import { hostErrorCode, NOT_FOUND_CODES, type EditorBackend, type Revision } from "./contract";
import type { LiveSync } from "./liveSync";
import { boundedTimer } from "./boundedTimer";
import { DraftKeeper, type DraftSink } from "./draftKeeper";
import { SharedNote, type CollabBackend } from "./collab";
import type { CollabState } from "../../host/types";

export type ConflictReason = "save_rejected" | "changed_on_disk" | "removed" | "kept_draft";
/** Files the editor could not write back byte for byte. */
export type ReadOnlyReason = "not_utf8" | "vault_read_only" | "file_read_only";

/** Why a note that is valid UTF-8 still cannot be saved. */
const lockedBy = (doc: NoteSource): ReadOnlyReason | null =>
  doc.vault_read_only ? "vault_read_only" : doc.file_read_only ? "file_read_only" : null;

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
  /** Replaces the LF-normalized editor document. Must not be reported through noteEdit().
   *  Views never set a line separator: Rust alone maps LF edits to the file's endings. */
  replaceText(text: string, origin?: "cli" | "external"): void;
  /** Applies a session transaction to this view without recording view-local history. */
  applyEdits(edits: SourceEdit[], change?: { source: string; origin: SessionTransactionOrigin }): void;
  setReadOnly(readOnly: boolean): void;
}

export type SessionTransactionOrigin = "editor" | "inspector" | "task" | "merge" | "cli" | "external" | "remote";

/** ChangeSets identify their source note and the action that produced them (W7). */
export const sessionChange = Annotation.define<{ source: string; origin: SessionTransactionOrigin }>();
/** A peer view must not send a session transaction back to its owner. */
export const fromSession = Annotation.define<boolean>();
/** Marks transactions that load text from disk, so they are not counted as edits. */
export const fromDisk = Annotation.define<boolean>();

export const AUTOSAVE_MS = 1500;
export const AUTOSAVE_MAX_MS = 5000;

/** An app-only value as a step saw it. `present: false` means the key had no value. */
export interface AppValue { present: boolean; value: unknown }
/** The app part of a step (D98): each changed key with its value before and after, and
 *  the head event IDs the step's write produced. */
export interface AppPart {
  entity: string;
  keys: { key: string; before: AppValue; after: AppValue; heads: string[] }[];
}

/** Steps whose app part lives outside the text (D98). CodeMirror's history keeps their
 *  place among the text steps through an effect-only marker; this record keeps the rest. */
type StepRecord =
  | { kind: "app"; entity: string; keys: AppPart["keys"]; at: "after" | "before"; discarded: boolean }
  | {
    kind: "move";
    request: PropertyMoveRequest;
    /** App heads of each side after the latest run, for the next run's revision check. */
    sourceHeads: string[] | null;
    destinationHeads: string[] | null;
    at: "after" | "before";
    discarded: boolean;
  };

/** `undo` restores the step's "before" state, `redo` its "after" state. */
const stepMarker = StateEffect.define<{ id: number; to: "after" | "before" }>();
const stepHistory = invertedEffects.of((tr) => tr.effects.flatMap((effect) => effect.is(stepMarker)
  ? [stepMarker.of({ id: effect.value.id, to: effect.value.to === "after" ? "before" : "after" })]
  : []));
const sessionExtensions = () => [history(), stepHistory];

/** The undo steps of a note closed with everything saved, and the note they belong to. */
export interface KeptHistory {
  entity: string;
  state: EditorState;
  steps: Map<number, StepRecord>;
  nextStepId: number;
}
/** Where the steps of closed notes wait; `take` removes what it returns. */
export interface HistoryStore {
  put(path: string, history: KeptHistory): void;
  take(path: string): KeptHistory | undefined;
}

/** Host error codes that mean another write got there first, or a move is refused: the
 *  step is stale and is discarded (D98). Other errors leave it in place. */
const REFUSED_CODES = new Set(["catalog", "unsafe_patch"]);

type StepRun = { kind: "done" } | { kind: "refused"; notice: string } | { kind: "failed"; notice: string };

function entityOf(path: string, target: PropertyTarget): string {
  return target.scope === "block" ? target.block_id : path;
}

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
  private state = EditorState.create({ extensions: sessionExtensions() });
  private steps = new Map<number, StepRecord>();
  private nextStepId = 1;
  /** An app or move step is being written; further undo and redo wait for it. */
  private stepPending = false;
  /** A move is writing this note; its own disk write is absorbed, not reloaded. */
  private movePending = false;
  private readonly buffers = new Set<EditorBuffer>();
  readonly path: Accessor<string>;
  readonly status: Accessor<EditorStatus>;
  /** The disk version, while the person is comparing it with theirs. */
  readonly diskText: Accessor<string | null>;
  /** Why the last undo or redo did nothing, naming the key (D98). */
  readonly historyNotice: Accessor<string | null>;
  private setHistoryNotice: (notice: string | null) => void;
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
  private readonly autosave: ReturnType<typeof boundedTimer>;
  private readonly drafts: DraftKeeper;
  private closed = false;
  private histories: HistoryStore | null = null;
  /** A restored draft not yet resolved: only an explicit choice may write it. */
  private restored = false;
  /** A stored draft this session has not taken in; `text` is null if it could not be read. */
  private held: { text: string | null; taken?: () => void } | null = null;
  private cliPatchPending = false;
  private noteEntityId: string | null = null;
  private noteIdentityRegistrar: ((id: string) => boolean) | null = null;
  /** The note's real-time collaboration, when the session can take part in it (W7). */
  readonly shared: SharedNote | null;
  /** The conflict on screen is a paused shared note (REQ-EDT-16), not a local save conflict. */
  private sharedPause = false;

  constructor(
    readonly vaultKey: string,
    path: string,
    private readonly backend: EditorBackend,
    autosaveMs = AUTOSAVE_MS,
    /** The core's live parse of this note (REQ-EDT-10), kept in step with every edit. */
    readonly live: LiveSync | null = null,
    /** Real-time collaboration (W7); the note is shared only if the vault declares it. */
    collab: CollabBackend | null = null,
  ) {
    const self = this;
    const maxWait = Math.max(autosaveMs, AUTOSAVE_MAX_MS);
    this.autosave = boundedTimer(() => void this.save(), autosaveMs, maxWait);
    this.drafts = new DraftKeeper({
      path: () => this.path(),
      // A shared note's text is already durable in this device's log.
      holdsUnsaved: () => !this.closed && !this.shared?.active && this.holdsUnsaved,
      text: () => this.materializeCurrent(),
    }, autosaveMs, maxWait);
    this.shared = live && collab ? new SharedNote(live, collab, {
      get text() { return self.text; },
      applyRemote: (batches) => this.applyRemote(batches),
      scheduleWrite: () => this.scheduleAutosave(),
      stateChanged: (state) => this.sharedStateChanged(state),
    }) : null;
    [this.path, this.setPath] = createSignal(path);
    const [status, setStatus] = createSignal<EditorStatus>({ kind: "loading" });
    this.status = status;
    this.setStatus = (next) => {
      setStatus(next);
      if (next.kind === "conflict" || next.kind === "error") this.drafts.poke();
      // Looked at again a moment later: a merge is "clean" just before its edit lands.
      else if (next.kind === "clean" || next.kind === "read_only") queueMicrotask(() => {
        const kind = this.status().kind;
        if (!this.dirty && (kind === "clean" || kind === "read_only")) void this.drafts.drop();
      });
    };
    [this.diskText, this.setDiskText] = createSignal<string | null>(null);
    [this.historyNotice, this.setHistoryNotice] = createSignal<string | null>(null);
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

  /** LF-normalized text at the saved base, unavailable for a restored draft. */
  get savedText(): string | null {
    return this.restored || this.baseSource === null ? null : editorTextOf(this.baseSource);
  }

  /** Maps a saved source range through the tracked edits since that revision. */
  mapSavedRange(range: { from: number; to: number }): { from: number; to: number } | null {
    const source = this.savedText;
    if (source === null || this.untrackedEditGen !== 0 || range.from < 0 || range.to < range.from || range.to > source.length) {
      return null;
    }
    let from = range.from;
    let to = range.to;
    let sourceLength = source.length;
    for (const edits of this.pendingEdits) {
      const changes = ChangeSet.of(edits, sourceLength);
      from = changes.mapPos(from, -1);
      to = changes.mapPos(to, 1);
      sourceLength = changes.newLength;
    }
    return sourceLength === this.text.length && from <= to ? { from, to } : null;
  }

  /** Adds a pane to this note's canonical session. The returned function detaches it. */
  attachBuffer(buffer: EditorBuffer): () => void {
    this.buffers.add(buffer);
    buffer.replaceText(this.text);
    buffer.setReadOnly(this.status().kind === "read_only" || this.baseSource === null);
    return () => this.buffers.delete(buffer);
  }

  get dirty(): boolean {
    return this.editGen !== this.savedGen;
  }

  /** Text here that is not on disk: unsaved edits, or a conflict with a note that was
   *  loaded (one that never opened has nothing to keep). */
  private get holdsUnsaved(): boolean {
    // Beside a held draft, only new typing counts: the file's own text must not replace it.
    return this.dirty || (!this.held && this.status().kind === "conflict" && this.base !== null);
  }

  /** Where this note's unsaved text is kept while it cannot be saved. */
  keepDraftsIn(sink: DraftSink): void {
    this.drafts.keepIn(sink);
  }

  /** Where this note's undo steps wait between closing it and opening it again. */
  keepHistoryIn(store: HistoryStore): void {
    this.histories = store;
  }

  /** Takes back the steps of the last time this note was open. They fit only the text they
   *  were made on, so a file that changed since, or another note at this path, drops them. */
  private resumeHistory(): void {
    const kept = this.histories?.take(this.path());
    if (!kept || this.status().kind !== "clean" || kept.entity !== this.noteEntityId || !kept.state.doc.eq(this.state.doc)) return;
    this.state = kept.state;
    this.steps = kept.steps;
    this.nextStepId = kept.nextStepId;
  }

  /** The store holds this note's text; it goes once the text is saved or discarded. */
  draftStored(): void {
    this.drafts.markStored();
  }

  /** The store has a draft of this note that the editor does not show: leave it there. */
  holdDraft(text: string | null, taken?: () => void): void {
    this.held = { text, taken };
  }

  /** The text that is not on disk (edits not yet saved, or a conflict), or null. */
  async unsavedText(): Promise<string | null> {
    return this.holdsUnsaved ? this.materializeCurrent() : null;
  }

  get baseRevision(): Revision | null {
    return this.base;
  }

  get generation(): number { return this.editGen; }

  async load(): Promise<void> {
    this.setStatus({ kind: "loading" });
    // Until the text is here a view holds nothing: typing would be overwritten or kept as the whole note.
    if (this.baseSource === null) for (const buffer of this.buffers) buffer.setReadOnly(true);
    try {
      const doc = await this.readListed();
      if (this.closed) return;
      if (doc.note_entity_id && !this.adoptNoteEntityId(doc.note_entity_id)) {
        this.fail(new Error("This note identity is already open at another path. Close that session before reopening it here."));
        return;
      }
      this.adoptDisk(doc.text, doc.revision, !doc.lossy, lockedBy(doc));
      this.resumeHistory();
      if (this.shared && this.status().kind === "clean") await this.startSharing();
    } catch (e) {
      this.fail(e);
    }
  }

  /** Joins the note's shared document if the vault shares it. A failure leaves the
   *  note a local session; the reason shows in the collaboration state. */
  private async startSharing(): Promise<void> {
    try {
      await this.shared?.start();
    } catch {
      /* stays local: the live document restarts on the next edit */
    }
  }

  /** Edits from the shared document (W7): another device's, or an undo the core ran.
   *  They never enter this session's history and never go back to the core. */
  applyRemote(batches: SourceEdit[][]): void {
    for (const edits of batches) {
      if (edits.length === 0) continue;
      this.editGen++;
      // Saved-range mapping cannot follow edits that did not start from the saved base.
      this.untrackedEditGen = this.editGen;
      const changes = ChangeSet.of(edits, this.state.doc.length);
      this.state = this.state.update({
        changes,
        annotations: [
          sessionChange.of({ source: this.path(), origin: "remote" }),
          Transaction.addToHistory.of(false),
          Transaction.remote.of(true),
        ],
      }).state;
      const change = { source: this.path(), origin: "remote" as const };
      for (const buffer of this.buffers) buffer.applyEdits(edits, change);
    }
    const s = this.status();
    if (s.kind === "clean" || s.kind === "dirty" || s.kind === "error") this.setStatus({ kind: "dirty" });
  }

  /** The collaboration state as the status bar shows it, or null for a local note. */
  get collabState(): CollabState | null {
    const state = this.shared?.state();
    return state && state.kind !== "off" ? state : null;
  }

  private sharedStateChanged(state: CollabState): void {
    if (state.kind === "paused") {
      this.sharedPause = true;
      this.conflict("changed_on_disk", { size: 0, mtime_ms: null, hash: state.disk_hash });
    } else if (this.sharedPause && (state.kind === "synced" || state.kind === "waiting")) {
      this.sharedPause = false;
      this.setDiskText(null);
      this.setStatus({ kind: this.dirty ? "dirty" : "clean" });
    }
  }

  /** The shared note's save: the core writes it if this device holds the lease. */
  private runSharedWrite(): Promise<void> {
    this.autosave.cancel();
    const gen = this.editGen;
    this.setStatus({ kind: "saving" });
    const attempt = (async () => {
      try {
        const state = await this.shared!.materialize();
        if (state.kind === "paused") return; // the pause shows as a conflict
        this.savedGen = Math.max(this.savedGen, gen);
        this.setStatus({ kind: this.dirty ? "dirty" : "clean" });
        if (this.dirty) this.scheduleAutosave();
      } catch (e) {
        this.fail(e);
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

  /** A note the app has just created is missing from the vault's file list until the next
   *  index pass lists it (about a second), so `not_in_vault` is retried briefly on load. */
  private async readListed() {
    for (let attempt = 1; ; attempt++) {
      try {
        return await this.backend.read(this.path());
      } catch (e) {
        if (hostErrorCode(e) !== "not_in_vault" || attempt > 5 || this.closed) throw e;
        await new Promise((resolve) => setTimeout(resolve, 100 * attempt));
      }
    }
  }

  /** Called by the view for every change the person makes. */
  noteEdit(
    edits?: SourceEdit[],
    source?: EditorBuffer,
    selection?: EditorSelection,
    userEvent?: string,
  ): void {
    if (this.cliPatchPending || this.movePending || this.baseSource === null) return;
    this.setHistoryNotice(null);
    this.editGen++;
    if (edits) this.pendingEdits.push(edits);
    else this.untrackedEditGen = this.editGen;
    if (edits) {
      const changes = ChangeSet.of(edits, this.state.doc.length);
      const origin = userEvent === "task.toggle" ? "task" as const : "editor" as const;
      const annotations: Annotation<unknown>[] = [sessionChange.of({ source: this.path(), origin })];
      // A task toggle is a step of its own; typing never joins it (D98).
      if (origin === "task") annotations.push(isolateHistory.of("full"));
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
    this.afterEdit();
  }

  /** Saves if dirty. Does nothing while loading, read-only or in conflict. */
  save(): Promise<void> {
    if (this.inFlight) {
      this.saveAgain = true;
      return this.inFlight;
    }
    const kind = this.status().kind;
    if (this.shared?.active) {
      if (!this.dirty || kind === "loading" || kind === "read_only" || kind === "conflict") return Promise.resolve();
      return this.runSharedWrite();
    }
    if (!this.base || !this.dirty || kind === "loading" || kind === "read_only" || kind === "conflict") {
      return Promise.resolve();
    }
    // An error may have replaced the conflict; the draft still needs a choice.
    if (this.restored) {
      this.conflict("changed_on_disk", this.base);
      return Promise.resolve();
    }
    return this.runSave(this.base);
  }

  async handleEvent(e: VaultEvent): Promise<void> {
    if (e.type === "collab_changed") {
      if (!this.shared || this.closed) return;
      const entity = this.noteEntityId;
      if (e.config || entity === null || e.entities.includes(entity) || !this.shared.active) {
        if (this.shared.active || this.status().kind === "clean") await this.shared.pull();
        if (this.shared.active) {
          // A lease release or a peer's write may let this device write, or end a pause.
          await this.shared.materialize();
          if (this.dirty) this.scheduleAutosave();
        }
      }
      return;
    }
    if (this.shared?.active && "path" in e && e.path === this.path()
      && (e.type === "file_changed" || e.type === "note_saved" || e.type === "file_created")) {
      // A shared note's file is written by one lease holder; the core tells a peer's
      // write from an external edit (REQ-EDT-16). Nothing here reloads it.
      if (this.inFlight) this.deferred.push(e);
      else await this.shared.materialize();
      return;
    }
    if (e.type === "file_renamed") {
      if (e.from === this.path()) {
        if (e.in_app) {
          this.setPath(e.to);
          this.live?.rename(e.to);
          this.drafts.moved();
        } else {
          this.conflict("removed", null);
        }
      }
      return;
    }
    if (!("path" in e) || e.path !== this.path()) return;
    if (this.cliPatchPending || this.movePending) {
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
    if (this.inFlight || this.status().kind === "loading") return;
    if (!this.base) return this.findReturned();
    try {
      const st = await this.backend.check(this.path(), this.base);
      if (st.state === "changed") await this.diskChanged(st.disk);
      else if (st.state === "missing") this.conflict("removed", null);
      else {
        // The file is back as it was. Any other conflict stays until the person chooses.
        const status = this.status();
        if (status.kind !== "conflict" || status.reason !== "removed") return;
        if (this.restored) this.conflict("changed_on_disk", this.base);
        else {
          this.setStatus({ kind: this.dirty ? "dirty" : "clean" });
          if (this.dirty) this.scheduleAutosave();
        }
      }
    } catch (e) {
      this.fail(e);
    }
  }

  /** After an index pass: a note the app has just created is missing from the vault's file
   *  list until that pass lists it, so a "removed" note is read or checked again then. */
  async recheckRemoved(): Promise<void> {
    const status = this.status();
    if (status.kind !== "conflict" || status.reason !== "removed") return;
    if (this.base || this.restored || this.dirty) await this.checkDisk();
    else await this.load();
  }

  /** A note that was gone when it was opened (a kept draft) has no revision to check
   *  against. Once its file is back the person chooses, as in any conflict. */
  private async findReturned(): Promise<void> {
    const status = this.status();
    if (status.kind !== "conflict" || status.reason !== "removed" || !(this.restored || this.dirty)) return;
    let doc: NoteSource;
    try {
      doc = await this.backend.read(this.path());
    } catch (e) {
      // Still "removed": with no revision, an error banner could offer no working choice.
      if (!NOT_FOUND_CODES.has(hostErrorCode(e) ?? "")) console.error("Unable to read the returned note", e);
      return;
    }
    if (this.base) return; // another event got here first
    if (!this.restored) {
      this.restored = true;
      this.baseSource = this.text;
      this.pendingEdits = [];
      this.untrackedEditGen = 0;
    }
    const gen = this.editGen;
    if (await this.materializeCurrent() === doc.text && this.editGen === gen) {
      this.adoptDisk(doc.text, doc.revision, !doc.lossy, lockedBy(doc));
    } else {
      this.base = doc.revision;
      this.conflict("changed_on_disk", doc.revision);
    }
  }

  /** Runs a write made outside this session (make portable) on a settled note, then takes
   *  the result in as any disk change, so typing meanwhile is never replaced. Null when
   *  the note could not be settled before or after. */
  async writeOutside<T>(write: () => Promise<T | null>): Promise<T | null> {
    const settled = () => !this.dirty && this.status().kind === "clean";
    await this.save();
    if (!settled()) return null;
    const result = await write();
    if (result === null) return null;
    await this.checkDisk();
    return settled() ? result : null;
  }

  /** Conflict resolution: discard the buffer and take the disk version. */
  async reloadFromDisk(): Promise<void> {
    if (this.inFlight) await this.inFlight;
    if (this.shared?.active && this.sharedPause) {
      // Shared: the disk version becomes the shared text for every device.
      const snapshot = await this.conflictSnapshot();
      await this.resolveSharedCompare(snapshot, snapshot.disk);
      return;
    }
    try {
      const doc = await this.backend.read(this.path());
      this.adoptDisk(doc.text, doc.revision, !doc.lossy, lockedBy(doc));
    } catch (e) {
      this.fail(e);
    }
  }

  /** Conflict resolution: write the buffer over whatever is on disk now, by choice. */
  async keepMine(): Promise<void> {
    if (this.inFlight) await this.inFlight;
    if (this.shared?.active && this.sharedPause) {
      // Shared: the shared text is written over the external version, by choice.
      const snapshot = await this.conflictSnapshot();
      await this.resolveSharedCompare(snapshot, snapshot.draft);
      return;
    }
    if (!this.base) return;
    try {
      const st = await this.backend.check(this.path(), this.base);
      if (st.state === "missing") {
        this.conflict("removed", null);
        return;
      }
      this.setDiskText(null);
      await this.runSave(st.state === "changed" ? st.disk : this.base, true);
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
    if (this.baseSource === null || !this.base || this.status().kind !== "conflict") {
      throw new Error("There is no open note conflict to compare.");
    }
    const generation = this.editGen;
    // A restored draft has no known ancestor: an empty base makes the person choose.
    const base = this.restored ? "" : editorTextOf(this.baseSource);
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
    if (this.shared?.active && this.sharedPause) return this.resolveSharedCompare(snapshot, mergedText);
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
    this.restored = false;
    this.pendingEdits = [];
    this.untrackedEditGen = 0;
    this.resetState(diskText);
    void this.live?.reset(doc.text); // first: views must not read the old parse
    this.broadcastText("external");
    for (const buffer of this.buffers) buffer.setReadOnly(false);
    this.savedGen = this.editGen;
    this.setDiskText(null);
    this.setStatus({ kind: "clean" });
    if (edit) this.applySessionEdits([edit], "merge");
    await this.save();
    const status = this.status();
    return status.kind === "clean" ? "saved" : status.kind === "conflict" ? "stale_disk" : "save_failed";
  }

  /** A paused shared note: the confirmed text becomes a shared edit, and the core
   *  writes it over the external version it was compared with (REQ-EDT-16). */
  private async resolveSharedCompare(snapshot: ConflictSnapshot, mergedText: string): Promise<CompareApplyResult> {
    if (snapshot.generation !== this.editGen || snapshot.draft !== this.text) return "stale_draft";
    try {
      const sync = await this.shared!.resolve(mergedText, snapshot.diskRevision.hash);
      if (!sync) return "save_failed";
      this.savedGen = this.editGen;
      this.sharedPause = false;
      this.setDiskText(null);
      this.setStatus({ kind: "clean" });
      return "saved";
    } catch (e) {
      if (hostErrorCode(e) === "stale_disk") return "stale_disk";
      this.fail(e);
      return "save_failed";
    }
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
        this.adoptDisk(source, outcome.revision, true, null, "cli");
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
    this.autosave.cancel();
    this.drafts.cancel();
    if (this.shared?.active) {
      // Shared text is durable in this device's log; write it back if this device may,
      // then let the core release the lease when the live document closes.
      // Typing still waiting for the debounce goes first; a broken live document cannot
      // take it, so it is handed back to be kept as a draft.
      await this.live?.flush();
      if (this.live?.needsReset && this.dirty) {
        const mine = await this.materializeCurrent(this.text);
        this.closed = true;
        this.shared.close();
        this.live.close();
        return mine;
      }
      if (this.dirty && this.status().kind !== "conflict") await this.save();
      while (this.inFlight) await this.inFlight;
      this.closed = true;
      this.shared.close();
      this.live?.close();
      return null;
    }
    this.closed = true;
    this.shared?.close();
    this.live?.close();
    if (this.dirty) await this.save();
    while (this.inFlight) await this.inFlight;
    if (this.holdsUnsaved) return this.materializeCurrent(this.text);
    if (this.status().kind === "clean" && this.noteEntityId !== null) {
      const { state, steps, nextStepId } = this;
      this.histories?.put(this.path(), { entity: this.noteEntityId, state, steps, nextStepId });
    }
    await this.drafts.drop();
    return null;
  }

  /** Stops all writing without saving: the vault this note belongs to is no longer open. */
  retire(): void {
    this.closed = true;
    this.autosave.cancel();
    this.drafts.cancel();
    this.shared?.close();
    this.live?.close();
  }

  /** Puts back text that close() returned for this note. It is never saved on its own:
   *  when it differs from the disk, the person chooses, as in any conflict. */
  restore(mine: string): boolean {
    const kind = this.status().kind;
    if (kind === "loading" || kind === "read_only") {
      this.holdDraft(mine);
      return false;
    }
    // Typed since the load: that text stays, and the draft waits.
    if (kind === "dirty" || kind === "saving") {
      this.holdDraft(mine);
      return false;
    }
    const held = this.held;
    this.held = null;
    held?.taken?.();
    if (kind !== "conflict" && (mine === this.text || mine === this.baseSource)) return true;
    this.restored = true;
    this.drafts.markStored();
    this.baseSource = mine;
    for (const buffer of this.buffers) buffer.setReadOnly(false);
    this.pendingEdits = [];
    this.untrackedEditGen = 0;
    this.resetState(mine);
    void this.live?.reset(mine);
    this.broadcastText();
    this.editGen++;
    if (kind !== "conflict") {
      if (this.base) this.conflict("kept_draft", this.base);
      else this.conflict("removed", null);
    }
    return true;
  }

  private adoptDisk(
    text: string,
    revision: Revision,
    utf8: boolean,
    locked: ReadOnlyReason | null = null,
    origin: "cli" | "external" = "external",
  ): void {
    const readOnly: ReadOnlyReason | null = !utf8 ? "not_utf8" : locked;
    this.baseSource = text;
    this.restored = false;
    this.pendingEdits = [];
    this.untrackedEditGen = 0;
    this.resetState(text);
    if (utf8) void this.live?.reset(text); // first: views must not read the old parse
    this.broadcastText(origin);
    for (const buffer of this.buffers) buffer.setReadOnly(readOnly !== null);
    this.base = revision;
    this.savedGen = this.editGen;
    this.setDiskText(null);
    this.setStatus(readOnly ? { kind: "read_only", reason: readOnly } : { kind: "clean" });
    const held = this.held?.text;
    if (!readOnly && held != null) this.restore(held);
  }

  private async diskChanged(disk: Revision): Promise<void> {
    if (this.base && disk.hash === this.base.hash) return; // our own write, or no change
    const kind = this.status().kind;
    if (kind === "loading") return; // the load in progress reads the latest version
    if (!this.base && kind === "conflict") return this.findReturned();
    if (this.dirty || kind === "conflict") {
      this.conflict("changed_on_disk", disk);
      return;
    }
    const genAtStart = this.editGen;
    try {
      const doc = await this.backend.read(this.path());
      // The person typed while the new version was being read: keep their text.
      if (this.editGen !== genAtStart) this.conflict("changed_on_disk", doc.revision);
      else this.adoptDisk(doc.text, doc.revision, !doc.lossy, lockedBy(doc));
    } catch (e) {
      this.fail(e);
    }
  }

  private async materializeCurrent(fallbackText = this.text): Promise<string> {
    if (!this.baseSource || this.untrackedEditGen !== 0) return fallbackText;
    return this.backend.applyEdits(this.baseSource, this.pendingEdits);
  }

  /** `overwrite` writes the whole text rather than patching what is on disk. The text and
   *  the edits it covers are one snapshot, so later typing stays unsaved. */
  private runSave(base: Revision, overwrite = false): Promise<void> {
    this.autosave.cancel();
    const gen = this.editGen;
    const text = this.text;
    const batches = this.pendingEdits.slice();
    const batchCount = batches.length;
    const untrackedAtSnapshot = this.untrackedEditGen !== 0 && this.untrackedEditGen <= gen;
    const path = this.path();
    this.setStatus({ kind: "saving" });
    const attempt = (async () => {
      try {
        const exactSource = untrackedAtSnapshot || !this.baseSource
          ? text
          : await this.backend.applyEdits(this.baseSource, batches);
        const r = overwrite || untrackedAtSnapshot || !this.baseSource
          ? await this.backend.save(path, exactSource, base)
          : await this.backend.saveEdits(path, batches, base);
        if (r.outcome === "saved") {
          this.base = r.revision;
          this.baseSource = exactSource;
          this.restored = false;
          this.pendingEdits.splice(0, batchCount);
          if (untrackedAtSnapshot && this.untrackedEditGen <= gen) this.untrackedEditGen = 0;
          this.savedGen = gen;
          this.setStatus({ kind: this.dirty ? "dirty" : "clean" });
          if (this.dirty) {
            this.scheduleAutosave();
            void this.drafts.drop(); // a stored copy would now be older than the file
          }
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
    this.autosave.cancel();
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

  /** A changed buffer is saved soon; one in conflict is kept as a draft instead. */
  private afterEdit(): void {
    const s = this.status();
    if (s.kind === "clean" || s.kind === "dirty" || s.kind === "error") {
      this.setStatus({ kind: "dirty" });
      this.scheduleAutosave();
    } else if (s.kind === "conflict") {
      this.drafts.poke();
    }
  }

  private scheduleAutosave(): void {
    if (!this.closed) this.autosave.poke();
  }

  /** Inspector and task transactions enter the same history as typing. */
  applySessionEdits(edits: SourceEdit[], origin: Exclude<SessionTransactionOrigin, "editor" | "external" | "cli">): void {
    if (edits.length === 0 || this.cliPatchPending || this.movePending) return;
    this.setHistoryNotice(null);
    this.editGen++;
    this.pendingEdits.push(edits);
    const changes = ChangeSet.of(edits, this.state.doc.length);
    this.state = this.state.update({
      changes,
      annotations: [
        sessionChange.of({ source: this.path(), origin }),
        Transaction.userEvent.of(origin),
        // Each inspector, task or transition action is one step (D98).
        isolateHistory.of("full"),
      ],
    }).state;
    const change = { source: this.path(), origin };
    for (const buffer of this.buffers) buffer.applyEdits(edits, change);
    if (this.live) this.live.needsReset ? void this.live.reset(this.text) : this.live.push(edits);
    this.afterEdit();
  }

  applySessionEditsIfCurrent(
    edits: SourceEdit[],
    origin: Exclude<SessionTransactionOrigin, "editor" | "external" | "cli">,
    expectedText: string,
    expectedGeneration: number,
  ): boolean {
    if (this.cliPatchPending || this.movePending || this.text !== expectedText || this.editGen !== expectedGeneration || this.status().kind === "conflict") return false;
    this.applySessionEdits(edits, origin);
    return true;
  }

  undo(): boolean {
    if (this.shared?.active) return this.sharedUndo(false);
    return !this.cliPatchPending && !this.movePending && this.runHistory(undo);
  }
  redo(): boolean {
    if (this.shared?.active) return this.sharedUndo(true);
    return !this.cliPatchPending && !this.movePending && this.runHistory(redo);
  }

  /** On a shared note, undo is Yrs's, scoped to this device's own text edits (D108).
   *  App-value steps are not undone from here while the note is shared. */
  private sharedUndo(redo: boolean): boolean {
    if (!this.shared) return false;
    void this.shared.undo(redo).then((changed) => {
      if (!changed) this.setHistoryNotice(redo ? "Nothing of yours to redo." : "Nothing of yours to undo.");
    }, (e) => this.fail(e));
    return true;
  }

  /** Records an app part the inspector has already written as one step (D98). */
  recordAppStep(part: AppPart): void {
    if (this.cliPatchPending || this.movePending || part.keys.length === 0) return;
    this.pushStep({ kind: "app", entity: part.entity, keys: part.keys, at: "after", discarded: false });
  }

  /** A move value, promote or demote within this note, as one step (D52, D62, D98). The
   *  draft is saved first; the move's own write to the file is absorbed without a reload,
   *  so the history below it stays. */
  async moveProperty(request: PropertyMoveRequest): Promise<PropertyMoveOutcome> {
    const app = this.backend.app;
    if (!app) throw new Error("This editor cannot move property values.");
    if (request.source_path !== this.path() || request.destination_path !== this.path()) {
      throw new Error("Only a move within this note can be undone from its editor.");
    }
    const base = await this.settledBase();
    if (!base) throw new SessionDirtyError();
    const forward = { ...request, source_revision: base, destination_revision: base };
    const outcome = await this.runMove(forward);
    if (outcome.outcome === "saved") {
      const heads = await this.moveHeads(forward);
      this.pushStep({ kind: "move", request: forward, ...heads, at: "after", discarded: false });
    }
    return outcome;
  }

  private pushStep(step: StepRecord): void {
    const id = this.nextStepId++;
    this.steps.set(id, step);
    this.setHistoryNotice(null);
    this.state = this.state.update({
      effects: stepMarker.of({ id, to: "after" }),
      annotations: [isolateHistory.of("full"), Transaction.userEvent.of("inspector")],
    }).state;
  }

  private runHistory(command: StateCommand): boolean {
    if (this.stepPending) return true;
    this.setHistoryNotice(null);
    // Discarded steps, and steps already in the wanted state, are passed over (D98).
    for (;;) {
      let next: Transaction | null = null;
      command({ state: this.state, dispatch: (tr) => { next = tr; } });
      const tr = next as Transaction | null;
      if (!tr) return false;
      const marker = tr.effects.find((effect) => effect.is(stepMarker))?.value as
        { id: number; to: "after" | "before" } | undefined;
      if (marker) {
        const step = this.steps.get(marker.id);
        if (!step || step.discarded || step.at === marker.to) {
          this.state = tr.state;
          continue;
        }
        this.stepPending = true;
        void this.runStep(tr, step, marker.to).finally(() => { this.stepPending = false; });
        return true;
      }
      if (!tr.docChanged) return false;
      this.state = tr.state;
      const edits: SourceEdit[] = [];
      tr.changes.iterChanges((from, to, _fromB, _toB, insert) => {
        edits.push({ from, to, insert: insert.toString() });
      });
      for (const buffer of this.buffers) buffer.applyEdits(edits, { source: this.path(), origin: "editor" });
      this.recordHistoryEdit(edits);
      return true;
    }
  }

  /** Writes a step's app part, or its reverse move, before the history moves; the text
   *  of a move arrives from the file only if the write succeeded. */
  private async runStep(tr: Transaction, step: StepRecord, to: "after" | "before"): Promise<void> {
    const run = step.kind === "app" ? await this.runAppStep(step, to) : await this.runMoveStep(step, to);
    if (run.kind === "failed") {
      this.setHistoryNotice(run.notice);
      return;
    }
    if (run.kind === "refused") {
      step.discarded = true;
      this.setHistoryNotice(run.notice);
    } else {
      step.at = to;
    }
    // If the person acted meanwhile, the step's state is tracked by `at` instead.
    if (this.state === tr.startState) this.state = tr.state;
  }

  private async runAppStep(step: Extract<StepRecord, { kind: "app" }>, to: "after" | "before"): Promise<StepRun> {
    const app = this.backend.app;
    if (!app) return { kind: "failed", notice: "App values cannot be changed from this editor." };
    const restores: AppPropertyRestore[] = step.keys.map((key) => ({
      key: key.key,
      value: key[to].present ? key[to].value ?? null : null,
      retire: !key[to].present,
      expected_heads: key.heads,
    }));
    try {
      const states = await app.restore(step.entity, restores);
      step.keys.forEach((key, index) => { key.heads = states[index]?.heads ?? key.heads; });
      return { kind: "done" };
    } catch (error) {
      return this.stepError(error, step.keys.map((key) => key.key), to);
    }
  }

  private async runMoveStep(step: Extract<StepRecord, { kind: "move" }>, to: "after" | "before"): Promise<StepRun> {
    const base = await this.settledBase();
    const key = step.request.key;
    if (!base) return { kind: "failed", notice: `Save or resolve this note before ${to === "before" ? "undoing" : "redoing"} the move of ${key}.` };
    const forward = step.request;
    const request: PropertyMoveRequest = to === "after"
      ? {
        ...forward,
        source_revision: base,
        destination_revision: base,
        source_app_revision: forward.source_storage === "app" ? step.sourceHeads : null,
        destination_app_revision: forward.destination_storage === "app" ? step.destinationHeads : null,
      }
      : {
        source_path: forward.destination_path,
        source_revision: base,
        source_target: forward.destination_target,
        source_storage: forward.destination_storage,
        source_app_revision: forward.destination_storage === "app" ? step.destinationHeads : null,
        destination_path: forward.source_path,
        destination_revision: base,
        destination_target: forward.source_target,
        destination_storage: forward.source_storage,
        destination_app_revision: forward.source_storage === "app" ? step.sourceHeads : null,
        key,
      };
    try {
      const outcome = await this.runMove(request);
      if (outcome.outcome === "conflict") {
        return { kind: "refused", notice: `${verb(to)} skipped: the note changed on disk since ${key} was moved.` };
      }
      Object.assign(step, await this.moveHeads(forward));
      return { kind: "done" };
    } catch (error) {
      return this.stepError(error, [key], to);
    }
  }

  private stepError(error: unknown, keys: string[], to: "after" | "before"): StepRun {
    const names = keys.join(", ");
    if (REFUSED_CODES.has(hostErrorCode(error) ?? "")) {
      return { kind: "refused", notice: `${verb(to)} skipped: ${names} changed since this step, so the step was discarded.` };
    }
    return { kind: "failed", notice: `${verb(to)} of ${names} failed: ${errorMessage(error)}` };
  }

  /** Flushes the draft; returns the disk revision when the session is clean on it. */
  private async settledBase(): Promise<Revision | null> {
    if (this.dirty) await this.save();
    while (this.inFlight) await this.inFlight;
    return !this.dirty && this.status().kind === "clean" ? this.base : null;
  }

  /** Runs one move with the buffers read-only, then takes the resulting file text as a
   *  change outside history, so the steps around it keep their positions. */
  private async runMove(request: PropertyMoveRequest): Promise<PropertyMoveOutcome> {
    const app = this.backend.app;
    if (!app) throw new Error("This editor cannot move property values.");
    this.movePending = true;
    this.autosave.cancel();
    for (const buffer of this.buffers) buffer.setReadOnly(true);
    let settle: () => void = () => {};
    this.inFlight = new Promise<void>((resolve) => { settle = resolve; });
    try {
      const outcome = await app.move(request);
      if (outcome.outcome === "saved") this.absorbOwnWrite(await this.backend.read(this.path()));
      return outcome;
    } finally {
      this.movePending = false;
      for (const buffer of this.buffers) buffer.setReadOnly(this.status().kind === "read_only");
      this.inFlight = null;
      settle();
      for (const event of this.deferred.splice(0)) await this.handleEvent(event);
      if (this.saveAgain) {
        this.saveAgain = false;
        await this.save();
      }
    }
  }

  private absorbOwnWrite(doc: NoteSource): void {
    const edit = oneEditorEdit(this.text, editorTextOf(doc.text));
    if (edit) {
      this.state = this.state.update({
        changes: ChangeSet.of([edit], this.state.doc.length),
        annotations: [
          Transaction.addToHistory.of(false),
          sessionChange.of({ source: this.path(), origin: "inspector" }),
        ],
      }).state;
      for (const buffer of this.buffers) buffer.applyEdits([edit], { source: this.path(), origin: "inspector" });
    }
    this.base = doc.revision;
    this.baseSource = doc.text;
    this.pendingEdits = [];
    this.untrackedEditGen = 0;
    this.savedGen = this.editGen;
    this.setStatus({ kind: "clean" });
    void this.live?.reset(doc.text);
  }

  private async moveHeads(request: PropertyMoveRequest): Promise<{ sourceHeads: string[] | null; destinationHeads: string[] | null }> {
    const app = this.backend.app;
    const read = async (storage: PropertyMoveRequest["source_storage"], path: string, target: PropertyTarget) =>
      storage === "app" && app ? (await app.read(entityOf(path, target), request.key)).heads : null;
    return {
      sourceHeads: await read(request.source_storage, request.source_path, request.source_target),
      destinationHeads: await read(request.destination_storage, request.destination_path, request.destination_target),
    };
  }

  private recordHistoryEdit(edits: SourceEdit[]): void {
    this.editGen++;
    this.pendingEdits.push(edits);
    if (this.live) this.live.needsReset ? void this.live.reset(this.text) : this.live.push(edits);
    this.afterEdit();
  }

  private resetState(source: string): void {
    this.state = EditorState.create({ doc: editorTextOf(source), extensions: sessionExtensions() });
    this.steps.clear();
  }

  private broadcastText(origin: "cli" | "external" = "external"): void {
    for (const buffer of this.buffers) buffer.replaceText(this.text, origin);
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

function verb(to: "after" | "before"): string {
  return to === "before" ? "Undo" : "Redo";
}
