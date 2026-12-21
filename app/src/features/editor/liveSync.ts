// Keeps the core's LiveDoc for one editor session in step with the editor (REQ-EDT-10).
// Edits are coalesced and sent after ~150 ms of idle; one request is in flight at a time;
// an answer is kept only while it still describes the editor's current revision, so a
// stale parse is never used for ranges. Block ranges stay Rust-authoritative.

import { createSignal, type Accessor } from "solid-js";
import type { LiveParse, SourceEdit } from "../../host/types";

/** Idle time before the full-note LiveDoc sync (D44; spike: 2.5 ms WASM, 0.6 ms native). */
export const LIVE_DEBOUNCE_MS = 150;

export interface LiveBackend {
  open(key: string, path: string, revision: number, source?: string): Promise<LiveParse>;
  edit(key: string, revision: number, batches: SourceEdit[][]): Promise<LiveParse>;
  close(key: string): Promise<void>;
}

export class LiveSync {
  /** The latest parse that matches the editor's revision, or null while it is stale. */
  readonly parse: Accessor<LiveParse | null>;
  private setParse: (p: LiveParse | null) => void;
  /** The editor's revision: bumped by every edit batch and every restart. */
  private revision = 0;
  private pending: SourceEdit[][] = [];
  private timer: ReturnType<typeof setTimeout> | undefined;
  private inFlight: Promise<void> | null = null;
  private closed = false;
  /** True when the core's document must be restarted (a failed feed). */
  private broken = false;

  constructor(
    /** The core's live document key; other requests about this session name it. */
    readonly key: string,
    private path: string,
    private readonly backend: LiveBackend,
    private readonly debounceMs = LIVE_DEBOUNCE_MS,
  ) {
    [this.parse, this.setParse] = createSignal<LiveParse | null>(null);
  }

  /** (Re)starts from the file on disk, or from `source` (the session's exact text). */
  reset(source?: string): Promise<void> {
    clearTimeout(this.timer);
    this.pending = [];
    this.broken = false;
    const revision = ++this.revision;
    this.setParse(null);
    return this.run(() => this.backend.open(this.key, this.path, revision, source));
  }

  /** One editor transaction's changes, in the coordinates before it. */
  push(edits: SourceEdit[]): void {
    if (this.closed || edits.length === 0) return;
    this.pending.push(edits);
    this.revision++;
    this.setParse(null);
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.flush(), this.debounceMs);
  }

  /** The note was renamed in the app: the same session continues under the new path. */
  rename(path: string): void {
    this.path = path;
  }

  /** Sends what is pending now (also used by tests and before a slice check). */
  async flush(): Promise<void> {
    clearTimeout(this.timer);
    if (this.inFlight) await this.inFlight;
    if (this.closed || this.pending.length === 0) return;
    if (this.broken) {
      // The core's copy can no longer follow the edits: the session restarts it from the
      // text the caller supplies; until then, no parse is shown.
      this.pending = [];
      return;
    }
    const batches = this.pending;
    this.pending = [];
    const revision = this.revision;
    await this.run(() => this.backend.edit(this.key, revision, batches));
  }

  close(): void {
    this.closed = true;
    clearTimeout(this.timer);
    void this.backend.close(this.key).catch(() => {});
  }

  /** Runs one request that changes the core's document itself (a collaboration pass,
   *  W7) with nothing else in flight. Pending edits are sent first; the request gets the
   *  next revision. Edits typed while it runs are held, and `settle` rewrites them for the
   *  document the request produced (in the core's order, they come after it). */
  async exclusive<T>(
    request: (revision: number) => Promise<T>,
    settle: (result: T, held: SourceEdit[][]) => SourceEdit[][],
  ): Promise<T> {
    // Settle until the core holds exactly the editor's text: nothing pending, nothing out.
    while (this.inFlight || (this.pending.length > 0 && !this.broken && !this.closed)) {
      if (this.inFlight) await this.inFlight;
      else await this.flush();
    }
    if (this.closed) throw new Error("The live document is closed.");
    if (this.broken) throw new Error("The live document must restart first.");
    const revision = ++this.revision;
    const attempt = (async () => {
      const result = await request(revision);
      this.pending = settle(result, this.pending);
      return result;
    })();
    const done = attempt.then(() => {}, () => { this.broken = true; });
    this.inFlight = done.finally(() => {
      if (this.inFlight === guarded) this.inFlight = null;
    });
    const guarded = this.inFlight;
    return attempt;
  }

  /** Keeps a parse a collaboration pass returned, if it still describes the editor. */
  accept(parse: LiveParse | null): void {
    if (parse && !this.closed && parse.revision === this.revision) this.setParse(parse);
  }

  /** True when the core's copy needs a restart with the session's exact text. */
  get needsReset(): boolean {
    return this.broken;
  }

  private run(request: () => Promise<LiveParse>): Promise<void> {
    const attempt = (async () => {
      try {
        const parse = await request();
        // Only an answer for the editor's current revision describes what is on screen.
        if (!this.closed && parse.revision === this.revision) this.setParse(parse);
      } catch {
        this.broken = true;
        this.setParse(null);
      }
    })();
    this.inFlight = attempt.finally(() => {
      if (this.inFlight === guarded) this.inFlight = null;
    });
    const guarded = this.inFlight;
    return attempt;
  }
}
