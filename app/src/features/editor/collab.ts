// Real-time collaboration for one open note (W7). The core holds the shared Yrs document
// beside the note's live parse; this class runs the sync loop for the editor:
//
// - Every request that changes the core's document goes through LiveSync.exclusive, so
//   it never interleaves with typing that has not been sent. Typing that happens while a
//   request is out is rebased over the request's edits (and the edits over it) with
//   CodeMirror's ChangeSet mapping, so both sides end on the same text.
// - Remote edits enter the session without history and with a remote origin; they never
//   go back to the core (no echo).
// - A pass that could not finish waits the delay the core chose (D118) and tries again;
//   retryNow() cancels that wait.
// - Writing the `.md` file is the core's job (one lease holder at a time); this class
//   only asks for it after edits settle, in place of the ordinary save.

import { createSignal, type Accessor } from "solid-js";
import { ChangeSet } from "@codemirror/state";
import type { CollabState, CollabSync, SourceEdit } from "../../host/types";
import type { LiveSync } from "./liveSync";

export interface CollabBackend {
  open(key: string, revision: number): Promise<CollabSync>;
  pull(key: string, revision: number): Promise<CollabSync>;
  materialize(key: string): Promise<CollabSync>;
  resolve(key: string, revision: number, text: string, diskHash: string): Promise<CollabSync>;
  undo(key: string, revision: number, redo: boolean): Promise<CollabSync>;
}

/** What the controller needs from its editor session. */
export interface SharedSession {
  readonly text: string;
  /** Applies edits that came from the shared document: no history, remote origin. */
  applyRemote(batches: SourceEdit[][]): void;
  /** The shared document changed: write it back after edits settle. */
  scheduleWrite(): void;
  /** A pass ended in this state (a pause shows as the session's conflict). */
  stateChanged(state: CollabState): void;
}

/** Edits of one ChangeSet, in the coordinates before it. */
export function editsOf(changes: ChangeSet): SourceEdit[] {
  const edits: SourceEdit[] = [];
  changes.iterChanges((from, to, _fromB, _toB, inserted) => {
    edits.push({ from, to, insert: inserted.toString() });
  });
  return edits;
}

/** Sequential batches as one ChangeSet over a document of `length`. */
export function composeBatches(batches: SourceEdit[][], length: number): ChangeSet {
  let composed = ChangeSet.empty(length);
  for (const batch of batches) {
    const next = ChangeSet.of(batch, composed.newLength);
    composed = composed.compose(next);
  }
  return composed;
}

/** Rebases a request's edits and the typing held while it ran, both made on a document
 *  of `length`. The core applies `local` after `remote`; the editor applies `remote`
 *  after `local`. Both orders end on the same text. */
export function rebase(
  remote: SourceEdit[][],
  held: SourceEdit[][],
  length: number,
): { remote: SourceEdit[][]; local: SourceEdit[][] } {
  if (held.length === 0) return { remote, local: [] };
  const r = composeBatches(remote, length);
  const h = composeBatches(held, length);
  if (r.empty) return { remote: [], local: held };
  const remoteAfterLocal = r.map(h, false);
  const localAfterRemote = h.map(r, true);
  const local = localAfterRemote.empty ? [] : [editsOf(localAfterRemote)];
  return { remote: remoteAfterLocal.empty ? [] : [editsOf(remoteAfterLocal)], local };
}

export function collabLabel(state: CollabState): string {
  switch (state.kind) {
    case "off": return "";
    case "synced": return "Shared";
    case "waiting": return "Shared: waiting to sync";
    case "paused": return "Shared: changed outside the app";
    case "unsupported": return "Not shared";
  }
}

export class SharedNote {
  readonly state: Accessor<CollabState>;
  private setState: (s: CollabState) => void;
  readonly canUndo: Accessor<boolean>;
  private setCanUndo: (v: boolean) => void;
  private retryTimer: ReturnType<typeof setTimeout> | undefined;
  private closed = false;
  private pulling: Promise<void> | null = null;
  private pullAgain = false;

  constructor(
    private readonly live: LiveSync,
    private readonly backend: CollabBackend,
    private readonly session: SharedSession,
  ) {
    [this.state, this.setState] = createSignal<CollabState>({ kind: "off" });
    [this.canUndo, this.setCanUndo] = createSignal(false);
  }

  /** Shared notes route saves, disk events and undo here. */
  get active(): boolean {
    const kind = this.state().kind;
    return kind === "synced" || kind === "waiting" || kind === "paused";
  }

  /** Shares the note if the vault declares it shared. Safe to call again. */
  async start(): Promise<CollabState> {
    if (this.closed || this.active) return this.state();
    // A failed open leaves the core's document as it was, so the note just stays local.
    const sync = await this.run(async (revision): Promise<CollabSync> => {
      try {
        return await this.backend.open(this.live.key, revision);
      } catch {
        return { batches: [], parse: null, state: { kind: "off" }, can_undo: false, can_redo: false };
      }
    });
    return sync?.state ?? this.state();
  }

  /** One pass: other devices' new updates come in. Concurrent calls coalesce. */
  pull(): Promise<void> {
    if (this.pulling) {
      this.pullAgain = true;
      return this.pulling;
    }
    clearTimeout(this.retryTimer);
    this.pulling = (async () => {
      do {
        this.pullAgain = false;
        if (this.closed) return;
        if (!this.active) {
          // A note that waited for its logs to arrive tries to join again.
          if (this.state().kind === "waiting" || this.state().kind === "off") await this.start();
          continue;
        }
        const sync = await this.run((revision) => this.backend.pull(this.live.key, revision));
        if (sync && sync.batches.length > 0) this.session.scheduleWrite();
      } while (this.pullAgain);
    })().finally(() => { this.pulling = null; });
    return this.pulling;
  }

  /** "Retry sync": cancels the backoff wait and syncs now (D118). */
  retryNow(): Promise<void> {
    clearTimeout(this.retryTimer);
    return this.pull().then(() => this.materialize()).then(() => {});
  }

  /** Asks the core to write the shared text to the note. The local edits are already
   *  durable in this device's log, so this is not what makes them saved. */
  async materialize(): Promise<CollabState> {
    if (this.closed || !this.active) return this.state();
    await this.live.flush();
    const sync = await this.backend.materialize(this.live.key);
    this.take(sync);
    return sync.state;
  }

  /** Undo or redo of this device's own text edits, peers' edits untouched (D108). */
  async undo(redo: boolean): Promise<boolean> {
    const sync = await this.run((revision) => this.backend.undo(this.live.key, revision, redo));
    if (sync && sync.batches.length > 0) this.session.scheduleWrite();
    return !!sync && sync.batches.length > 0;
  }

  /** Finishes the three-way compare of a paused note (REQ-EDT-16). */
  async resolve(text: string, diskHash: string): Promise<CollabSync | null> {
    return this.run((revision) => this.backend.resolve(this.live.key, revision, text, diskHash));
  }

  close(): void {
    this.closed = true;
    clearTimeout(this.retryTimer);
  }

  /** Runs one request on the core's document and brings the editor along. */
  private async run(request: (revision: number) => Promise<CollabSync>): Promise<CollabSync | null> {
    if (this.closed) return null;
    let length = 0;
    const sync = await this.live.exclusive(
      (revision) => {
        // The editor and the core hold the same text here: nothing is pending.
        length = this.session.text.length;
        return request(revision);
      },
      (result, held) => {
        const { remote, local } = rebase(result.batches, held, length);
        if (remote.length > 0) this.session.applyRemote(remote);
        return local;
      },
    );
    if (sync.parse && sync.batches.length > 0) this.live.accept(sync.parse);
    this.take(sync);
    return sync;
  }

  private take(sync: CollabSync): void {
    this.setState(sync.state);
    this.setCanUndo(sync.can_undo);
    this.session.stateChanged(sync.state);
    clearTimeout(this.retryTimer);
    if (sync.state.kind === "waiting" && !this.closed) {
      this.retryTimer = setTimeout(() => void this.retryNow(), sync.state.retry_in_ms);
    }
  }
}
