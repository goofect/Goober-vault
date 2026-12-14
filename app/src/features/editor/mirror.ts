import { ChangeSet, EditorState, Transaction } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { createEffect, createRoot, on } from "solid-js";
import { type EmbedContent, type PreviewHooks, readOnlyReconfigured, redrawTasks, themeChanged } from "./livePreview";
import { noteEditorExtensions, readOnly as readOnlyCompartment } from "./extensions";
import { hostBackend, type EditorBackend } from "./contract";
import { acquireSession, dropDraft, park, returnParked, takeParked } from "./registry";
import { EditorSession, fromSession, sessionChange, type EditorBuffer } from "./session";
import { LiveSync, type LiveBackend } from "./liveSync";
import { host } from "../../host";
import type { LiveParse, SourceEdit } from "../../host/types";
import { acceptsSliceText, singleBlockChangeFilter } from "./splitCheck";
import { mountLiveViewBlock, mountStaticViewBlock } from "./viewBlocks";
import { coreViewBlocksChanged } from "./blocks";
import type { Sanitize } from "./sanitize";
import { onAppearanceChange } from "../../state/appearance";

export interface MirrorOptions {
  content: EmbedContent;
  container: HTMLElement;
  ancestors: ReadonlySet<string>;
  vaultKey: string;
  scope: string;
  backend?: EditorBackend;
  embed?: (target: string, currentPath: string) => Promise<EmbedContent | null>;
  image?: (target: string) => Promise<{ url: string } | { problem: string }>;
  onFollowLink?: (target: string) => void;
  onTag?: (tag: string) => void;
  sanitize?: Sanitize;
  taskStatuses?: PreviewHooks["taskStatuses"];
}

const mirrorLive: LiveBackend = {
  open: (key, path, revision, source) => host.liveOpen(key, path, revision, source),
  edit: (key, revision, batches) => host.liveEdit(key, revision, batches),
  close: (key) => host.liveClose(key),
};
let mirrorSerial = 0;

export function resolveMirrorRange(content: EmbedContent, parse: LiveParse | null, text: string): { from: number; to: number } | null {
  if (!parse) return null;
  if (content.fragmentMissing || content.ambiguous) return null;
  if (!content.anchor && !content.headingPath && !content.blockId && content.line === null) {
    return { from: 0, to: text.length };
  }
  // Exactly one match, or nothing: a duplicate is never bound to whichever comes first.
  const only = <T,>(matches: T[]) => matches.length === 1 ? matches[0]! : null;
  if (content.anchor) {
    const anchor = content.anchor.toLowerCase();
    const block = only(parse.blocks.filter((entry) => entry.anchor?.toLowerCase() === anchor));
    return block ? { from: block.from, to: block.to } : null;
  }
  if (content.headingPath) {
    const path = content.headingPath.toLowerCase();
    const heading = only(parse.blocks.filter((entry) => entry.heading_path?.toLowerCase() === path));
    return heading?.section_to == null ? null : { from: heading.from, to: heading.section_to };
  }
  return null;
}

export interface SliceEditMapping {
  from: number;
  to: number;
  local: SourceEdit[];
  requiresResolve: boolean;
}

/** Map a full-note ChangeSet through a slice's current bounds using UTF-16 positions. */
export function mapSliceEdits(from: number, to: number, sourceLength: number, edits: SourceEdit[]): SliceEditMapping {
  const changes = ChangeSet.of(edits, sourceLength);
  const local: SourceEdit[] = [];
  let requiresResolve = false;
  for (const edit of edits) {
    const inside = edit.from >= from && edit.to <= to;
    const overlaps = edit.from < to && edit.to > from;
    const touchesBoundary = edit.from <= from && edit.to >= from || edit.from <= to && edit.to >= to;
    const insertionAtBoundary = edit.from === edit.to && (edit.from === from || edit.from === to);
    if (inside && !touchesBoundary) {
      local.push({ from: edit.from - from, to: edit.to - from, insert: edit.insert });
    } else if (overlaps || insertionAtBoundary) {
      requiresResolve = true;
    }
  }
  return {
    from: changes.mapPos(from, -1),
    to: changes.mapPos(to, 1),
    local,
    requiresResolve,
  };
}

class SliceBuffer implements EditorBuffer {
  view: EditorView | undefined;
  from: number;
  to: number;
  sourceLength: number;
  valid = true;
  /** A list item or task slice may not gain a sibling (7.3). */
  listItem = false;

  constructor(
    private readonly session: EditorSession,
    private readonly content: EmbedContent,
    range: { from: number; to: number },
    private readonly onMissing: (missing: boolean) => void,
  ) {
    this.from = range.from;
    this.to = range.to;
    this.sourceLength = session.text.length;
  }

  getText() { return this.view?.state.doc.toString() ?? ""; }

  replaceText(text: string, origin: "cli" | "external" = "external"): void {
    this.sourceLength = text.length;
    const parse = this.session.live?.parse() ?? null;
    if (!parse) {
      // The new text is not parsed yet; refresh() binds it when it is.
      this.valid = false;
      this.setReadOnly(true);
      return;
    }
    const range = resolveMirrorRange(this.content, parse, text);
    if (!range) {
      this.valid = false;
      this.setReadOnly(true);
      this.onMissing(true);
      return;
    }
    this.onMissing(false);
    this.valid = true;
    this.from = range.from;
    this.to = range.to;
    this.replaceSlice(text.slice(range.from, range.to), origin);
    this.updateReadOnly();
  }

  applyEdits(edits: SourceEdit[], change?: { source: string; origin: "editor" | "inspector" | "task" | "merge" | "cli" | "external" }): void {
    // Unbound: the bounds are stale, and refresh() replaces the text anyway.
    if (!this.valid) {
      this.sourceLength = this.session.text.length;
      return;
    }
    const mapped = mapSliceEdits(this.from, this.to, this.sourceLength, edits);
    this.from = mapped.from;
    this.to = mapped.to;
    this.sourceLength = this.session.text.length;
    if (mapped.requiresResolve) {
      this.valid = false;
      this.setReadOnly(true);
    }
    if (!this.view || mapped.local.length === 0) return;
    this.view.dispatch({
      changes: mapped.local,
      annotations: [fromSession.of(true), ...(change ? [sessionChange.of(change)] : []), Transaction.addToHistory.of(false)],
    });
  }

  noteLocal(edits: SourceEdit[], userEvent?: string): void {
    if (!this.valid || edits.length === 0) return;
    const global = edits.map((edit) => ({ ...edit, from: edit.from + this.from, to: edit.to + this.from }));
    // The mirror's own edits are inside its slice by construction, its ends included.
    const delta = edits.reduce((sum, edit) => sum + edit.insert.length - (edit.to - edit.from), 0);
    this.to += delta;
    this.sourceLength += delta;
    this.session.noteEdit(global, this, undefined, userEvent);
  }

  setReadOnly(value: boolean): void {
    if (!this.view) return;
    // An unbound slice drops typing, so it stays read-only whatever the session allows.
    this.view.dispatch({ effects: [readOnlyCompartment.reconfigure(EditorState.readOnly.of(value || !this.valid)), readOnlyReconfigured.of(null)] });
  }

  refresh(parse: LiveParse): void {
    const range = resolveMirrorRange(this.content, parse, this.session.text);
    if (!range) {
      this.valid = false;
      this.setReadOnly(true);
      this.onMissing(true);
      return;
    }
    this.onMissing(false);
    this.listItem = parse.blocks.some((block) => block.from === range.from && block.kind === "list_item");
    this.from = range.from;
    this.to = range.to;
    this.sourceLength = this.session.text.length;
    this.valid = true;
    const source = this.session.text.slice(range.from, range.to);
    if (source !== this.getText()) this.replaceSlice(source);
    this.updateReadOnly();
  }

  private updateReadOnly(): void {
    const status = this.session.status();
    this.setReadOnly(!this.valid || status.kind === "read_only" || (status.kind === "conflict" && status.reason === "removed"));
  }

  refreshReadOnly(): void {
    this.updateReadOnly();
  }

  private replaceSlice(text: string, origin: "cli" | "external" = "external"): void {
    if (!this.view || this.view.state.doc.toString() === text) return;
    const selection = Math.min(this.view.state.selection.main.head, text.length);
    this.view.dispatch({
      changes: { from: 0, to: this.view.state.doc.length, insert: text },
      selection: { anchor: selection },
      annotations: [
        fromSession.of(true),
        sessionChange.of({ source: this.session.path(), origin }),
        Transaction.addToHistory.of(false),
      ],
    });
  }
}

function delay(ms: number) { return new Promise((resolve) => setTimeout(resolve, ms)); }

async function currentParse(session: EditorSession) {
  await session.live?.flush();
  for (let attempt = 0; attempt < 60; attempt++) {
    const parse = session.live?.parse() ?? null;
    if (parse) return parse;
    await delay(20);
  }
  return null;
}

/** Mounts a slice as a view over the target's canonical session; history and saves remain
 *  owned by that session. The returned cleanup is called as soon as it leaves the viewport. */
export async function mountLiveMirror(options: MirrorOptions): Promise<() => void> {
  const { content, container } = options;
  if (content.ambiguous || content.fragmentMissing) return () => {};
  const backend = options.backend ?? hostBackend;
  let hadDraft = false;
  const lease = acquireSession(
    options.vaultKey,
    content.path,
    () => {
      const liveSession = new LiveSync(`${options.vaultKey}\u0000${content.path}\u0000mirror-${++mirrorSerial}`, content.path, mirrorLive);
      return new EditorSession(options.vaultKey, content.path, backend, undefined, liveSession);
    },
    async (session) => {
      const left = await session.close();
      if (left !== null) await park(options.scope, session.path(), left);
      else if (hadDraft) await dropDraft(session.path());
    },
  );
  const session = lease.session;
  let closed = false;
  let view: EditorView | undefined;
  let detach: (() => void) | undefined;
  let disposeEffects: (() => void) | undefined;
  let splitMessage: HTMLParagraphElement | undefined;
  let missingMessage: HTMLParagraphElement | undefined;
  try {
    if (lease.created) {
      await lease.ready;
      const [, draft] = await Promise.all([session.load(), takeParked(options.scope, content.path).catch(() => null)]);
      if (draft !== null) {
        if (session.restore(draft)) hadDraft = true;
        else returnParked(options.scope, content.path, draft);
      }
    }
    const parse = await currentParse(session);
    if (closed) return () => {};
    const range = parse && resolveMirrorRange(content, parse, session.text);
    if (!range) throw new Error("The embedded block no longer resolves to a current source range.");

    const missing = document.createElement("p");
    missingMessage = missing;
    missing.className = "cm-lp-embed-message";
    missing.hidden = true;
    missing.textContent = "This block no longer resolves in the source note. The mirror is read-only.";
    container.append(missing);
    const buffer = new SliceBuffer(session, content, range, (isMissing) => { missing.hidden = !isMissing; });
    splitMessage = document.createElement("p");
    splitMessage.className = "cm-lp-embed-message";
    splitMessage.hidden = true;
    splitMessage.append(document.createTextNode("This edit would split the block into multiple blocks. "));
    const openSource = document.createElement("button");
    openSource.type = "button";
    openSource.className = "cm-lp-embed-open-source";
    openSource.textContent = "Open the source note";
    openSource.addEventListener("click", () => options.onFollowLink?.(content.path));
    splitMessage.append(openSource);
    splitMessage.append(document.createTextNode(" or convert the embed to its containing section."));
    container.append(splitMessage);
    const state = EditorState.create({
      doc: session.text.slice(range.from, range.to),
      extensions: [
        noteEditorExtensions({
          onEdit: (edits, _selection, userEvent) => {
            if (splitMessage) splitMessage.hidden = true;
            buffer.noteLocal(edits, userEvent);
          },
          undo: () => buffer.valid && session.undo(),
          redo: () => buffer.valid && session.redo(),
          onSave: () => void session.save(),
          onBlur: () => void session.save(),
          onFollowLink: (target) => options.onFollowLink?.(target),
          onTag: (tag) => options.onTag?.(tag),
          embed: (target) => options.embed?.(target, session.path()) ?? Promise.resolve(null),
          image: (target) => options.image?.(target) ?? Promise.resolve({ problem: target }),
          sanitize: options.sanitize,
          taskStatuses: options.taskStatuses,
          ancestorPaths: () => new Set(options.ancestors).add(session.path()),
          // A view block in a live mirror is interactive; its ordinal comes from the
          // core parse of the whole note, and "focus" is the embedded note (D99, D132).
          viewBlock: (position, body, blockContainer, changed) => session.live
            ? mountLiveViewBlock(blockContainer, {
              body,
              path: () => session.path(),
              live: session.live,
              from: () => buffer.from,
              position: () => buffer.from + position(),
              changed,
            })
            : (blockContainer.textContent = "This view is shown once the note's editor session is ready.", () => {}),
          staticViewBlock: mountStaticViewBlock,
          mountMirror: (child, childContainer, ancestors) => mountLiveMirror({
            ...options,
            content: child,
            container: childContainer,
            ancestors,
          }),
        }),
        ...(content.anchor ? [singleBlockChangeFilter((text) => acceptsSliceText(text, buffer.listItem), () => { if (splitMessage) splitMessage.hidden = false; })] : []),
      ],
    });
    view = new EditorView({ parent: container, state });
    buffer.view = view;
    detach = session.attachBuffer(buffer);
    buffer.refresh(parse);
    view.dispatch({
      effects: coreViewBlocksChanged.of({ from: buffer.from, positions: parse.view_blocks }),
    });
    let disposeRoot: (() => void) | undefined;
    createRoot((dispose) => {
      disposeRoot = dispose;
      let currentTheme = document.documentElement.dataset.theme;
      onAppearanceChange(() => {
        const nextTheme = document.documentElement.dataset.theme;
        if (nextTheme === currentTheme) return;
        currentTheme = nextTheme;
        view?.dispatch({ effects: themeChanged.of(null) });
      });
      createEffect(on(() => options.taskStatuses?.(), () => view?.dispatch({ effects: redrawTasks.of(null) })));
      createEffect(() => {
        const status = session.status();
        buffer.refreshReadOnly();
        const updated = session.live?.parse();
        // A stale parse (null) keeps the view widgets until the next one (D146).
        if (updated && !closed) {
          buffer.refresh(updated);
          view?.dispatch({
            effects: coreViewBlocksChanged.of({ from: buffer.from, positions: updated.view_blocks }),
          });
        }
        if (status.kind === "conflict" && status.reason === "removed" && missingMessage) {
          missingMessage.textContent = "The source note is missing. This mirror is read-only.";
          missingMessage.hidden = false;
        }
      });
    });
    disposeEffects = disposeRoot;
  } catch (error) {
    splitMessage?.remove();
    missingMessage?.remove();
    disposeEffects?.();
    detach?.();
    view?.destroy();
    lease.release();
    throw error;
  }

  return () => {
    if (closed) return;
    closed = true;
    disposeEffects?.();
    detach?.();
    view?.destroy();
    splitMessage?.remove();
    missingMessage?.remove();
    lease.release();
  };
}
