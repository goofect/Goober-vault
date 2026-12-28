import { ChangeSet, EditorSelection, EditorState, Transaction } from "@codemirror/state";
import { hideBlockIds } from "./blockIds";
import { EditorView } from "@codemirror/view";
import { createEffect, createRoot, on } from "solid-js";
import { showSection, type EmbedContent, type PreviewHooks, readOnlyReconfigured, redrawTasks, themeChanged } from "./livePreview";
import { noteEditorExtensions, readOnly as readOnlyCompartment } from "./extensions";
import { hostBackend, type EditorBackend } from "./contract";
import { hostCollab } from "./hostCollab";
import { acquireSession, dropDraft, park, returnParked, takeParked } from "./registry";
import { EditorSession, fromSession, sessionChange, type EditorBuffer, type EditorStatus } from "./session";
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
  viewState?: MirrorViewState;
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

export interface MirrorViewState {
  selection?: { ranges: { anchor: number; head: number }[]; mainIndex: number };
  selectionText?: string;
  scrollTop?: number;
  scrollLeft?: number;
}

function mapMirrorSelection(
  selection: MirrorViewState["selection"],
  previousText: string | undefined,
  text: string,
): MirrorViewState["selection"] | undefined {
  if (!selection || previousText === undefined) return undefined;
  if (selection.ranges.some(({ anchor, head }) =>
    anchor < 0 || head < 0 || anchor > previousText.length || head > previousText.length,
  )) return undefined;
  if (previousText === text) return selection;

  let from = 0;
  while (from < previousText.length && from < text.length && previousText.charCodeAt(from) === text.charCodeAt(from)) from++;
  let oldTo = previousText.length;
  let newTo = text.length;
  while (oldTo > from && newTo > from && previousText.charCodeAt(oldTo - 1) === text.charCodeAt(newTo - 1)) {
    oldTo--;
    newTo--;
  }
  if (selection.ranges.some(({ anchor, head }) =>
    [anchor, head].some((position) => position >= from && position <= oldTo),
  )) return undefined;

  const changes = ChangeSet.of([{ from, to: oldTo, insert: text.slice(from, newTo) }], previousText.length);
  return {
    ranges: selection.ranges.map(({ anchor, head }) => ({
      anchor: changes.mapPos(anchor, anchor < from ? -1 : 1),
      head: changes.mapPos(head, head < from ? -1 : 1),
    })),
    mainIndex: selection.mainIndex,
  };
}

const mirrorLive: LiveBackend = {
  open: (key, path, revision, source) => host.liveOpen(key, path, revision, source),
  edit: (key, revision, batches) => host.liveEdit(key, revision, batches),
  close: (key) => host.liveClose(key),
};
let mirrorSerial = 0;
const mirrorLoads = new WeakMap<EditorSession, Promise<void>>();

export function resolveMirrorRange(content: EmbedContent, parse: LiveParse | null, text: string): { from: number; to: number } | null {
  if (!parse) return null;
  if (content.fragmentMissing || content.ambiguous) return null;
  if (!content.anchor && !content.headingPath && !content.blockId && content.line === null) {
    return { from: 0, to: text.length };
  }
  // Exactly one match, or nothing: a duplicate is never bound to whichever comes first.
  const only = <T,>(matches: T[]) => matches.length === 1 ? matches[0]! : null;
  if (content.blockId) {
    if (content.ordinal == null) {
      if (!content.anchor) return null;
    } else {
      const block = only(parse.blocks.filter((entry) => entry.ordinal === content.ordinal));
      if (!block) return null;
      return block.kind === "heading"
        ? block.section_to == null ? null : { from: block.from, to: block.section_to }
        : { from: block.from, to: block.to };
    }
  }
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
  private mappedRange = false;
  /** A list item or task slice may not gain a sibling (REQ-EDT-11). */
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
  get hasMappedRange() { return this.mappedRange; }

  replaceText(text: string, origin: "cli" | "external" = "external"): void {
    this.mappedRange = false;
    this.sourceLength = text.length;
    const parse = this.session.live?.parse() ?? null;
    if (!parse) {
      // The new text is not parsed yet; refresh() binds it when it is.
      this.valid = false;
      this.setReadOnly(true);
      return;
    }
    if (usesLiveBlockIdentity(this.content)) {
      this.valid = false;
      this.setReadOnly(true);
      this.onMissing(true);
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
    this.mappedRange = true;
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
    this.mappedRange = true;
    this.session.noteEdit(global, this, undefined, userEvent);
  }

  setReadOnly(value: boolean): void {
    if (!this.view) return;
    // An unbound slice drops typing, so it stays read-only whatever the session allows.
    this.view.dispatch({ effects: [readOnlyCompartment.reconfigure(EditorState.readOnly.of(value || !this.valid)), readOnlyReconfigured.of(null)] });
  }

  refresh(parse: LiveParse, ordinal?: number | null): boolean {
    if (usesLiveBlockIdentity(this.content) && ordinal !== undefined) {
      this.content.ordinal = ordinal ?? undefined;
    }
    const range = usesLiveBlockIdentity(this.content) && this.content.ordinal == null && this.mappedRange
      ? exactMappedRange(parse, this.from, this.to)
      : resolveMirrorRange(this.content, parse, this.session.text);
    if (!range) {
      this.valid = false;
      this.setReadOnly(true);
      this.onMissing(true);
      return false;
    }
    this.onMissing(false);
    this.listItem = parse.blocks.some((block) => block.from === range.from && block.kind === "list_item");
    this.from = range.from;
    this.to = range.to;
    this.sourceLength = this.session.text.length;
    this.valid = true;
    this.mappedRange = true;
    const source = this.session.text.slice(range.from, range.to);
    if (source !== this.getText()) this.replaceSlice(source);
    this.updateReadOnly();
    return true;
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

function usesLiveBlockIdentity(content: EmbedContent): content is EmbedContent & { blockId: string } {
  return Boolean(content.blockId);
}

function exactMappedRange(parse: LiveParse, from: number, to: number) {
  const matches = parse.blocks.filter((block) => block.from === from && block.to === to);
  return matches.length === 1 ? { from, to } : null;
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

async function currentMirrorParse(session: EditorSession, content: EmbedContent) {
  for (let attempt = 0; attempt < 4; attempt++) {
    const parse = await currentParse(session);
    if (!parse) return null;
    if (!usesLiveBlockIdentity(content)) return { parse, ordinal: content.ordinal ?? null };
    const live = session.live;
    if (!live) return null;
    try {
      const [revision, ordinal] = await host.liveBlockOrdinal(live.key, content.path, content.blockId);
      if (revision !== parse.revision || live.parse()?.revision !== revision) continue;
      if (ordinal != null) return { parse, ordinal };
    } catch {
      if (live.parse()?.revision !== parse.revision) continue;
    }
    const ordinal = await savedBlockOrdinal(session, content, parse);
    if (live.parse()?.revision === parse.revision) return { parse, ordinal };
  }
  return null;
}

/** When an edit changes a block's fingerprint, resolve its identity in the saved source,
 *  then accept the mapped live range only if Comrak still sees one block of the same kind. */
async function savedBlockOrdinal(session: EditorSession, content: EmbedContent, parse: LiveParse): Promise<number | null> {
  const live = session.live;
  const savedText = session.savedText;
  const baseRevision = session.baseRevision;
  const blockId = content.blockId;
  if (!live || !blockId || savedText === null || !baseRevision) return null;
  const generation = session.generation;
  const savedKey = `${live.key}\u0000saved-${++mirrorSerial}`;
  try {
    const savedParse = await host.liveOpen(savedKey, content.path, 1, savedText);
    const [revision, savedOrdinal] = await host.liveBlockOrdinal(savedKey, content.path, blockId);
    if (
      revision !== savedParse.revision || savedOrdinal == null ||
      session.generation !== generation || session.baseRevision !== baseRevision || session.savedText !== savedText ||
      live.parse()?.revision !== parse.revision
    ) return null;
    const savedMatches = savedParse.blocks.filter((block) => block.ordinal === savedOrdinal);
    if (savedMatches.length !== 1) return null;
    const savedBlock = savedMatches[0]!;
    const mapped = session.mapSavedRange({ from: savedBlock.from, to: savedBlock.to });
    if (!mapped) return null;
    const matches = parse.blocks.filter((block) =>
      block.from === mapped.from && block.to === mapped.to && block.kind === savedBlock.kind,
    );
    return matches.length === 1 ? matches[0]!.ordinal : null;
  } catch {
    return null;
  } finally {
    await host.liveClose(savedKey).catch(() => {});
  }
}

function showStaticMirrorFailure(container: HTMLElement, content: EmbedContent): void {
  const preview = document.createElement("div");
  preview.className = "cm-lp-embed-static";
  if (content.html !== null) showSection(preview, content.html, content.line, content);
  const message = document.createElement("p");
  message.className = "cm-lp-embed-message";
  message.textContent = "This block's saved identity could not be matched safely to the live note. The preview is read-only.";
  container.replaceChildren(preview, message);
}

/** A conflict or failed save of the embedded note, said where the person is typing: the
 *  note itself is not on screen to say it. Choosing a version happens in the note. */
function embedNotice(open: () => void) {
  const element = document.createElement("p");
  element.className = "cm-lp-embed-message cm-lp-embed-problem";
  element.setAttribute("role", "alert");
  element.hidden = true;
  const text = document.createElement("span");
  const button = document.createElement("button");
  button.type = "button";
  button.className = "editor-action";
  button.textContent = "Open the note";
  button.addEventListener("click", open);
  element.append(text, " ", button);
  return {
    element,
    /** Stays until the note is saved or reloaded, so typing does not make it blink. */
    show(name: string, status: EditorStatus) {
      const problem = status.kind === "conflict" && status.reason !== "removed"
        ? `${name} changed on disk. Nothing has been overwritten, and your text is kept.`
        : status.kind === "error" ? `${name} — Not saved: ${status.message}. Your text is kept.` : null;
      if (problem !== null && text.textContent !== problem) text.textContent = problem;
      if (problem !== null) element.hidden = false;
      else if (status.kind === "clean" || status.kind === "read_only" || status.kind === "conflict") element.hidden = true;
    },
  };
}

/** Mounts a slice as a view over the target's canonical session; history and saves remain
 *  owned by that session. The returned cleanup is called as soon as it leaves the viewport. */
export async function mountLiveMirror(options: MirrorOptions): Promise<() => void> {
  const content = { ...options.content };
  const { container } = options;
  if (content.ambiguous || content.fragmentMissing) return () => {};
  const backend = options.backend ?? hostBackend;
  let hadDraft = false;
  const lease = acquireSession(
    options.vaultKey,
    content.path,
    () => {
      const liveSession = new LiveSync(`${options.vaultKey}\u0000${content.path}\u0000mirror-${++mirrorSerial}`, content.path, mirrorLive);
      return new EditorSession(options.vaultKey, content.path, backend, undefined, liveSession, hostCollab);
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
  let detachScroll: (() => void) | undefined;
  let disposeEffects: (() => void) | undefined;
  let splitMessage: HTMLParagraphElement | undefined;
  let missingMessage: HTMLParagraphElement | undefined;
  const notice = embedNotice(() => options.onFollowLink?.(content.path));
  try {
    if (lease.created) {
      const loading = lease.ready.then(async () => {
        const unreadable = () => (session.holdDraft(null), null); // not the same as absent
        const [, draft] = await Promise.all([session.load(), takeParked(options.scope, content.path).catch(unreadable)]);
        if (draft !== null) {
          if (session.restore(draft)) hadDraft = true;
          else session.holdDraft(draft, returnParked(options.scope, content.path, draft));
        }
      });
      mirrorLoads.set(session, loading);
      await loading;
    } else {
      await mirrorLoads.get(session);
    }
    const resolved = await currentMirrorParse(session, content);
    if (closed) return () => {};
    const parse = resolved?.parse ?? null;
    if (usesLiveBlockIdentity(content)) content.ordinal = resolved?.ordinal ?? undefined;
    const range = parse && resolveMirrorRange(content, parse, session.text);
    if (!range) {
      showStaticMirrorFailure(container, content);
      lease.release();
      return () => container.replaceChildren();
    }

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
    container.append(notice.element);
    const text = session.text.slice(range.from, range.to);
    const savedSelection = options.viewState?.selection;
    const selection = mapMirrorSelection(savedSelection, options.viewState?.selectionText, text);
    if (savedSelection && options.viewState) {
      options.viewState.selection = selection;
      options.viewState.selectionText = text;
    }
    const state = EditorState.create({
      doc: text,
      ...(selection ? {
        selection: EditorSelection.create(
          selection.ranges.map(({ anchor, head }) => EditorSelection.range(
            Math.max(0, Math.min(text.length, anchor)),
            Math.max(0, Math.min(text.length, head)),
          )),
          Math.max(0, Math.min(selection.ranges.length - 1, selection.mainIndex)),
        ),
      } : {}),
      extensions: [
        hideBlockIds,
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
            viewState: undefined,
          }),
        }),
        ...(content.anchor || (content.blockId && !content.headingPath) ? [singleBlockChangeFilter((text) => acceptsSliceText(text, buffer.listItem), () => { if (splitMessage) splitMessage.hidden = false; })] : []),
        EditorView.updateListener.of((update) => {
          const viewState = options.viewState;
          if (!viewState || (!update.selectionSet && !update.docChanged)) return;
          viewState.selection = {
            ranges: update.state.selection.ranges.map(({ anchor, head }) => ({ anchor, head })),
            mainIndex: update.state.selection.mainIndex,
          };
          viewState.selectionText = update.state.doc.toString();
        }),
      ],
    });
    view = new EditorView({ parent: container, state });
    if (options.viewState?.scrollTop !== undefined) view.scrollDOM.scrollTop = options.viewState.scrollTop;
    if (options.viewState?.scrollLeft !== undefined) view.scrollDOM.scrollLeft = options.viewState.scrollLeft;
    const saveViewport = () => {
      if (!options.viewState || !view) return;
      options.viewState.scrollTop = view.scrollDOM.scrollTop;
      options.viewState.scrollLeft = view.scrollDOM.scrollLeft;
    };
    view.scrollDOM.addEventListener("scroll", saveViewport);
    detachScroll = () => view?.scrollDOM.removeEventListener("scroll", saveViewport);
    buffer.view = view;
    detach = session.attachBuffer(buffer);
    buffer.refresh(parse, resolved?.ordinal);
    view.dispatch({
      effects: coreViewBlocksChanged.of({ from: buffer.from, positions: parse.view_blocks }),
    });
    let disposeRoot: (() => void) | undefined;
    let resolveSequence = 0;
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
        notice.show(session.path().split("/").pop()!.replace(/\.md$/i, ""), status);
        buffer.refreshReadOnly();
        const updated = session.live?.parse();
        const sequence = ++resolveSequence;
        // A stale parse (null) keeps the view widgets until the next one (D146).
        if (updated && !closed) {
          const redrawViews = () => view?.dispatch({
            effects: coreViewBlocksChanged.of({ from: buffer.from, positions: updated.view_blocks }),
          });
          if (usesLiveBlockIdentity(content) && session.live) {
            if (!buffer.hasMappedRange || !buffer.refresh(updated, null)) {
              const live = session.live;
              void host.liveBlockOrdinal(live.key, content.path, content.blockId).then(([revision, ordinal]) => {
                if (closed || sequence !== resolveSequence || revision !== updated.revision || live.parse()?.revision !== revision) return;
                buffer.refresh(updated, ordinal);
                redrawViews();
              }).catch(() => {
                if (closed || sequence !== resolveSequence || live.parse()?.revision !== updated.revision) return;
                buffer.refresh(updated, null);
                redrawViews();
              });
            }
          } else {
            buffer.refresh(updated);
          }
          redrawViews();
        }
        if (status.kind === "conflict" && status.reason === "removed" && missingMessage) {
          missingMessage.textContent = "The source note is missing. This mirror is read-only.";
          missingMessage.hidden = false;
        }
      });
    });
    disposeEffects = disposeRoot;
  } catch (error) {
    notice.element.remove();
    splitMessage?.remove();
    missingMessage?.remove();
    disposeEffects?.();
    detachScroll?.();
    detach?.();
    view?.destroy();
    lease.release();
    throw error;
  }

  return () => {
    if (closed) return;
    closed = true;
    disposeEffects?.();
    if (view && options.viewState) {
      options.viewState.scrollTop = view.scrollDOM.scrollTop;
      options.viewState.scrollLeft = view.scrollDOM.scrollLeft;
      options.viewState.selection = {
        ranges: view.state.selection.ranges.map(({ anchor, head }) => ({ anchor, head })),
        mainIndex: view.state.selection.mainIndex,
      };
      options.viewState.selectionText = view.state.doc.toString();
    }
    detachScroll?.();
    detach?.();
    view?.destroy();
    notice.element.remove();
    splitMessage?.remove();
    missingMessage?.remove();
    lease.release();
  };
}
