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
  replaceText(text: string, lineSeparator: string): void;
  setReadOnly(readOnly: boolean): void;
}

export const AUTOSAVE_MS = 1500;

function errorMessage(e: unknown): string {
  return e && typeof e === "object" && "message" in e ? String((e as { message: unknown }).message) : String(e);
}

export class EditorSession {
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

  constructor(
    path: string,
    private readonly backend: EditorBackend,
    private buffer: EditorBuffer,
    private readonly autosaveMs = AUTOSAVE_MS,
    /** The core's live parse of this note (7.2), kept in step with every edit. */
    readonly live: LiveSync | null = null,
  ) {
    [this.path, this.setPath] = createSignal(path);
    [this.status, this.setStatus] = createSignal<EditorStatus>({ kind: "loading" });
    [this.diskText, this.setDiskText] = createSignal<string | null>(null);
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

  async load(): Promise<void> {
    this.setStatus({ kind: "loading" });
    try {
      const doc = await this.backend.read(this.path());
      if (this.closed) return;
      this.adoptDisk(doc.text, doc.revision, !doc.lossy, doc.vault_read_only);
    } catch (e) {
      this.fail(e);
    }
  }

  /** Called by the view for every change the person makes. */
  noteEdit(edits?: SourceEdit[]): void {
    this.editGen++;
    if (edits) this.pendingEdits.push(edits);
    else this.untrackedEditGen = this.editGen;
    if (this.live) {
      // Editor coordinates are those of the LF text, so the buffer restarts it exactly.
      if (!edits || this.live.needsReset) void this.live.reset(this.buffer.getText());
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
        this.setPath(e.to);
        this.live?.rename(e.to);
      }
      return;
    }
    if (!("path" in e) || e.path !== this.path()) return;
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

  /** Detaches from the view, flushes a pending save, and returns the text that is still
   *  not on disk (a conflict, or a failed save), or null when everything was saved.
   *  The view moves on to the next note at once, so every later save and reload works on
   *  a snapshot of this note's text, never on the view. */
  async close(): Promise<string | null> {
    if (this.closed) return null;
    this.closed = true;
    clearTimeout(this.timer);
    this.live?.close();
    let snapshot = this.buffer.getText();
    this.buffer = {
      getText: () => snapshot,
      replaceText: (text) => { snapshot = text; },
      setReadOnly: () => {},
    };
    if (this.dirty) await this.save();
    while (this.inFlight) await this.inFlight;
    return this.dirty || this.status().kind === "conflict" ? this.materializeCurrent(snapshot) : null;
  }

  /** Puts back text that close() returned for this note. It is never saved on its own:
   *  when it differs from the disk, the person chooses, as in any conflict. */
  restore(mine: string): boolean {
    const kind = this.status().kind;
    if (kind === "loading" || kind === "read_only") return false;
    if (kind !== "conflict" && mine === this.buffer.getText()) return true;
    this.baseSource = mine;
    this.pendingEdits = [];
    this.untrackedEditGen = 0;
    this.buffer.replaceText(editorTextOf(mine), "\n");
    void this.live?.reset(mine);
    this.editGen++;
    if (kind !== "conflict") {
      if (this.base) this.conflict("changed_on_disk", this.base);
      else this.conflict("removed", null);
    }
    return true;
  }

  private adoptDisk(text: string, revision: Revision, utf8: boolean, vaultReadOnly = false): void {
    const readOnly: ReadOnlyReason | null = !utf8 ? "not_utf8" : vaultReadOnly ? "vault_read_only" : null;
    this.baseSource = text;
    this.pendingEdits = [];
    this.untrackedEditGen = 0;
    this.buffer.replaceText(editorTextOf(text), "\n");
    this.buffer.setReadOnly(readOnly !== null);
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

  private async materializeCurrent(fallbackText = this.buffer.getText()): Promise<string> {
    if (!this.baseSource || this.untrackedEditGen !== 0) return fallbackText;
    return this.backend.applyEdits(this.baseSource, this.pendingEdits);
  }

  private runSave(base: Revision, overwriteSource?: string): Promise<void> {
    clearTimeout(this.timer);
    const gen = this.editGen;
    const text = this.buffer.getText();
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
}
