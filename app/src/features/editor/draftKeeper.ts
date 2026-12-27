// The copy in the draft store of an open note's text that cannot be saved just now (a
// conflict, a removed file, a failed save), so a crash or power cut does not take it.
// Drafts live in app data, never in the note's file (REQ-STO-01, INV-SAFE-01).

import { boundedTimer } from "./boundedTimer";
import type { DraftStore } from "./contract";

export type DraftSink = Pick<DraftStore, "put" | "remove">;

interface DraftedNote {
  path(): string;
  /** Whether the note's text is kept here: it is open and has text that is not on disk. */
  holdsUnsaved(): boolean;
  /** That text, with the note's own line endings. */
  text(): Promise<string>;
}

export class DraftKeeper {
  private sink: DraftSink | null = null;
  /** The path this note has a stored draft under, if it has one. */
  private at: string | null = null;
  /** Counts drops, so a write that began before one stores nothing after it. */
  private drops = 0;
  private readonly timer: ReturnType<typeof boundedTimer>;
  /** Writes and removals, one after another, so an older text never lands last. */
  private queue: Promise<void> = Promise.resolve();

  constructor(private readonly note: DraftedNote, wait: number, maxWait: number) {
    this.timer = boundedTimer(() => this.then(() => this.write()), wait, maxWait);
  }

  keepIn(sink: DraftSink): void {
    this.sink = sink;
  }

  /** Unsaved text that may not reach the file soon: store it shortly. */
  poke(): void {
    this.timer.poke();
  }

  cancel(): void {
    this.timer.cancel();
  }

  /** The store holds this note's text already (a restored draft, or a flush wrote it). */
  markStored(): void {
    this.at = this.note.path();
  }

  /** The text is on disk, or the person discarded it: the stored copy goes. */
  drop(): Promise<void> {
    this.timer.cancel();
    this.drops++;
    const at = this.at;
    this.at = null;
    if (at !== null) this.then(async () => this.sink?.remove(at));
    return this.queue;
  }

  /** The note was renamed: its draft is written under the new path, then the old one goes. */
  moved(): void {
    const old = this.at;
    if (old === null || old === this.note.path()) return;
    this.at = null;
    this.then(async () => {
      await this.write();
      await this.sink?.remove(old);
    });
  }

  private async write(): Promise<void> {
    if (!this.sink || !this.note.holdsUnsaved()) return;
    const path = this.note.path();
    const drops = this.drops;
    const text = await this.note.text();
    if (drops !== this.drops || !this.note.holdsUnsaved()) return;
    this.at = path;
    await this.sink.put(path, text);
  }

  /** A failed write leaves the text in the editor; the next edit tries again. */
  private then(step: () => Promise<unknown>): void {
    this.queue = this.queue.then(step).then(
      () => {},
      (error) => console.error("Unable to keep a draft of an unsaved note", error),
    );
  }
}
