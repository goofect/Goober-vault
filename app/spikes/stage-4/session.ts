// Spike prototype (7.1, 7.2, 7.6): one canonical source session per note, owning the
// document, the revision and a single undo history, with any number of views. Not
// shipped; the build after the gate replaces it.

import { undo, redo, history } from "@codemirror/commands";
import {
  Annotation,
  ChangeSet,
  EditorState,
  MapMode,
  Transaction,
  type ChangeSpec,
  type Extension,
  type StateCommand,
} from "@codemirror/state";
import { EditorView } from "@codemirror/view";

/** Marks a transaction the session sent to a view (so the view does not send it back). */
const fromSession = Annotation.define<true>();

/** What a disk store answers to a save: the new revision, or a conflict. */
export interface Disk {
  read(): { text: string; revision: number };
  /** Revision-checked write. Returns the new revision and a write token, or null when
   *  the disk moved on (a conflict). */
  write(text: string, base: number): { revision: number; token: string } | null;
}

export type ExternalOutcome = "reloaded" | "own_write" | "conflict";

/** Where a slice of a note sits in the note's document, kept mapped through edits. */
export interface SliceBounds {
  from: number;
  to: number;
}

interface Slice {
  view: EditorView;
  bounds: SliceBounds;
  /** Rejects an edit that would make the slice more than one block (D16). */
  check: (text: string) => boolean;
  detached: boolean;
}

export class NoteSession {
  /** The authoritative state: the only one with history. */
  private state: EditorState;
  private readonly views = new Set<EditorView>();
  private readonly slices = new Set<Slice>();
  revision: number;
  /** The text at `revision`, the base of a three-way compare. */
  base: string;
  /** Set when the disk changed under unsaved edits: the draft is kept, nothing reloads. */
  conflict: { disk: string; revision: number } | null = null;
  private readonly ownTokens = new Set<string>();
  rejectedSplits = 0;

  constructor(
    readonly disk: Disk,
    private readonly sharedExtensions: Extension[] = [],
  ) {
    const { text, revision } = disk.read();
    this.state = EditorState.create({ doc: text, extensions: [history(), ...sharedExtensions] });
    this.revision = revision;
    this.base = text;
  }

  get text(): string {
    return this.state.doc.toString();
  }

  get dirty(): boolean {
    return this.text !== this.base;
  }

  /** A view of the whole note. Its selection and viewport are its own. */
  attach(parent: HTMLElement | undefined, extensions: Extension[] = []): EditorView {
    const view = new EditorView({
      parent,
      state: EditorState.create({ doc: this.state.doc, extensions: [...this.sharedExtensions, ...extensions] }),
      dispatchTransactions: (trs, view) => {
        view.update(trs);
        for (const tr of trs) {
          if (tr.docChanged && !tr.annotation(fromSession)) this.applyFrom(view, tr.changes, tr);
        }
      },
    });
    this.views.add(view);
    return view;
  }

  /** A view of one block's text, bound to `bounds` in this note (7.3). Its edits are
   *  mapped into the note; edits elsewhere move the bounds. */
  attachSlice(
    parent: HTMLElement | undefined,
    bounds: SliceBounds,
    check: (text: string) => boolean = () => true,
    extensions: Extension[] = [],
  ): { view: EditorView; bounds: SliceBounds; detached: () => boolean } {
    const slice: Slice = { view: undefined as unknown as EditorView, bounds: { ...bounds }, check, detached: false };
    slice.view = new EditorView({
      parent,
      state: EditorState.create({
        doc: this.state.sliceDoc(bounds.from, bounds.to),
        extensions: [...this.sharedExtensions, ...extensions],
      }),
      dispatchTransactions: (trs, view) => {
        for (const tr of trs) {
          if (!tr.docChanged || tr.annotation(fromSession) || slice.detached) {
            view.update([tr]);
            continue;
          }
          // Reject an edit that splits the block before it reaches the note (D16).
          if (!slice.check(tr.newDoc.toString())) {
            this.rejectedSplits++;
            continue;
          }
          view.update([tr]);
          const offset = slice.bounds.from;
          const mapped: ChangeSpec[] = [];
          tr.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
            mapped.push({ from: fromA + offset, to: toA + offset, insert: inserted });
          });
          const changes = ChangeSet.of(mapped, this.state.doc.length);
          // The slice's own edits stay inside it, even at its edges.
          slice.bounds = { from: slice.bounds.from, to: slice.bounds.to + (tr.newDoc.length - tr.startState.doc.length) };
          this.applyFrom(view, changes, tr, slice);
        }
      },
    });
    this.slices.add(slice);
    return { view: slice.view, get bounds() { return slice.bounds; }, detached: () => slice.detached };
  }

  detach(view: EditorView): void {
    this.views.delete(view);
    for (const slice of this.slices) if (slice.view === view) this.slices.delete(slice);
    view.destroy();
  }

  /** One edit from `origin`, recorded once in the shared history and sent to every
   *  other view. */
  private applyFrom(origin: EditorView, changes: ChangeSet, tr?: Transaction, originSlice?: Slice): void {
    const userEvent = tr?.annotation(Transaction.userEvent);
    this.state = this.state.update({
      changes,
      annotations: userEvent ? [Transaction.userEvent.of(userEvent)] : [],
    }).state;
    this.broadcast(changes, origin, originSlice);
  }

  /** Sends note-level changes to every view but `except`, mapping slice bounds. */
  private broadcast(changes: ChangeSet, except?: EditorView, exceptSlice?: Slice, extra: Annotation<unknown>[] = []): void {
    for (const view of this.views) {
      if (view === except) continue;
      view.dispatch({ changes, annotations: [fromSession.of(true), ...extra] });
    }
    for (const slice of this.slices) {
      if (slice === exceptSlice || slice.detached) continue;
      this.mapSlice(slice, changes, extra);
    }
  }

  private mapSlice(slice: Slice, changes: ChangeSet, extra: Annotation<unknown>[]): void {
    const { from, to } = slice.bounds;
    // Edits that delete the whole slice detach it (the block is gone or moved).
    const start = changes.mapPos(from, 1, MapMode.TrackDel);
    const end = changes.mapPos(to, -1, MapMode.TrackDel);
    if (start === null || end === null || end < start) {
      slice.detached = true;
      return;
    }
    // Outside edits at the edges stay outside: start sticks right, end sticks left.
    const local: ChangeSpec[] = [];
    let crossesEdge = false;
    changes.iterChanges((fromA, toA, fromB, toB, inserted) => {
      if (toA <= from || fromA >= to) return;
      if (fromA < from || toA > to) crossesEdge = true;
      else local.push({ from: fromA - from, to: toA - from, insert: inserted });
      void fromB;
      void toB;
    });
    slice.bounds = { from: start, to: end };
    const annotations = [fromSession.of(true), ...extra];
    if (crossesEdge) {
      // An edit across the slice's edge: show the block's new text whole.
      const next = this.state.sliceDoc(start, end);
      slice.view.dispatch({ changes: { from: 0, to: slice.view.state.doc.length, insert: next }, annotations });
    } else if (local.length > 0) {
      slice.view.dispatch({ changes: local, annotations });
    }
  }

  /** Undo or redo in the shared history, from any view. */
  private runHistory(command: StateCommand): boolean {
    let ran = false;
    command({
      state: this.state,
      dispatch: (tr) => {
        ran = true;
        this.state = tr.state;
        this.broadcast(tr.changes);
      },
    });
    return ran;
  }

  undo(): boolean {
    return this.runHistory(undo);
  }

  redo(): boolean {
    return this.runHistory(redo);
  }

  /** Saves through the revision-checked path. A stale base is a conflict, never an
   *  overwrite. */
  save(): "saved" | "conflict" | "clean" {
    if (!this.dirty) return "clean";
    const text = this.text;
    const result = this.disk.write(text, this.revision);
    if (!result) return "conflict";
    this.ownTokens.add(result.token);
    this.revision = result.revision;
    this.base = text;
    return "saved";
  }

  /** The watcher saw the note change on disk (7.6). Own writes are recognised by their
   *  token; a clean session reloads in every view; a dirty one keeps its draft and
   *  reports a conflict. */
  onDiskChange(text: string, revision: number, token?: string): ExternalOutcome {
    if (token && this.ownTokens.delete(token)) return "own_write";
    if (this.dirty) {
      this.conflict = { disk: text, revision };
      return "conflict";
    }
    // Only the changed middle is replaced, so selections outside it stay where they are.
    const changes = ChangeSet.of(minimalChange(this.text, text), this.state.doc.length);
    this.state = this.state.update({ changes, annotations: [Transaction.addToHistory.of(false)] }).state;
    this.revision = revision;
    this.base = text;
    this.broadcast(changes, undefined, undefined, [Transaction.addToHistory.of(false)]);
    return "reloaded";
  }
}

/** The one change that turns `before` into `after`: common prefix and suffix kept. */
export function minimalChange(before: string, after: string): ChangeSpec {
  let start = 0;
  const max = Math.min(before.length, after.length);
  while (start < max && before.charCodeAt(start) === after.charCodeAt(start)) start++;
  let end = 0;
  while (
    end < max - start &&
    before.charCodeAt(before.length - 1 - end) === after.charCodeAt(after.length - 1 - end)
  ) end++;
  return { from: start, to: before.length - end, insert: after.slice(start, after.length - end) };
}

/** An in-memory disk with revisions and write tokens, standing in for the core's
 *  revision-checked save path. */
export class MemoryDisk implements Disk {
  private revision = 1;
  private tokens = 0;
  constructor(private text: string) {}
  read() {
    return { text: this.text, revision: this.revision };
  }
  write(text: string, base: number) {
    if (base !== this.revision) return null;
    this.text = text;
    this.revision++;
    return { revision: this.revision, token: `w${++this.tokens}` };
  }
  /** A change made outside the app. */
  external(text: string) {
    this.text = text;
    this.revision++;
    return { text, revision: this.revision };
  }
}
