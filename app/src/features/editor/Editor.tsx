import { EditorState, Transaction } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { createEffect, createSignal, For, type JSX, Match, on, onCleanup, onMount, Show, Switch, untrack } from "solid-js";
import { AlertIcon, PropertiesIcon, StyleIcon } from "../icons";
import type { EditorBackend } from "./contract";
import { fromDisk, readOnly, noteEditorExtensions } from "./extensions";
import type { Suggestions } from "./completion";
import type { Sanitize } from "./sanitize";
import { type EmbedContent, type ImageSource, readOnlyReconfigured, redrawTasks, themeChanged } from "./livePreview";
import { hostCollab } from "./hostCollab";
import { acquireSession, dropDraft, keepPlace, park, placeIn, registerEditorFocus, returnParked, takeParked } from "./registry";
import { EditorSession, fromSession, sessionChange, type EditorBuffer, type EditorStatus } from "./session";
import { LiveSync, type LiveBackend } from "./liveSync";
import { collabLabel } from "./collab";
import { errorText, host, type FormulaDiagnostic, type NotePropertiesPlace, type TaskStatusDefinition } from "../../host";
import { mountLiveMirror } from "./mirror";
import { mountLiveViewBlock, mountStaticViewBlock } from "./viewBlocks";
import { coreViewBlocksChanged } from "./blocks";
import { ThreeWayCompare } from "./ThreeWayCompare";
import { createNotePages } from "../pages/notePages";
import { setCursorPosition } from "./cursor";
import { editorClosed, editorFocused } from "./followed";
import { propertiesShownBeside, type ShownPlace } from "./shownProperties";
import { readFrontMatter } from "./properties";
import { followNoteRuleStyles, followOwnRuleStyles, liveBlockEnd, type OwnRuleStyles, ruleLineStyles, setRuleLineStyles } from "../rules";
import { closeLookPanel, hasOwnColors, hasOwnFont, hasOwnPaper, lookOf, lookPanelFor, openLookPanel } from "../looks/looks";
import { RuleDiagnostics } from "./RuleDiagnostics";
import { onAppearanceChange } from "../../state/appearance";
import { isRelativeLink, setState } from "../../state/vault";
import { composing } from "../../ime";

export interface EditorProps {
  path: string;
  backend: EditorBackend;
  /** The stable device-local identity of the open vault. */
  vaultKey: string;
  /** The vault this note belongs to; keys text kept from an unsaved close. */
  scope: string;
  /** 1-based line to show, e.g. from a search hit or a link to a heading. */
  line?: number | null;
  /** The open note was renamed or moved on disk; the editor followed it. */
  onPathChange?: (path: string) => void;
  onFollowLink?: (target: string, position?: number, inNewTab?: boolean) => void;
  onInstantiate?: (schemaId: string, created: () => void) => void;
  onTag?: (tag: string) => void;
  /** Content for `![[note]]` embeds. */
  embed?: (target: string, currentPath: string) => Promise<EmbedContent | null>;
  /** Enrichment line for a link's hover preview. */
  badge?: (path: string) => Promise<string | null>;
  /** A URL for an image link, or why there is none. */
  image?: (target: string) => Promise<ImageSource>;
  /** Saves a pasted or dropped file next to the note and returns its path. */
  saveAttachment?: (notePath: string, name: string, bytes: Uint8Array) => Promise<string>;
  onAttachmentError?: (message: string) => void;
  /** Index data for link and tag suggestions while typing. */
  suggest?: Suggestions;
  /** The Rust HTML sanitiser; note HTML is drawn only through it. */
  sanitize?: Sanitize;
  /** The title was changed: rename the note's file to this name (without ".md"). */
  onRename?: (path: string, name: string) => Promise<void>;
  /** Shown under the note's text, scrolling with it (backlinks). */
  footer?: JSX.Element;
  /** Shown at the start of the bar over the note (back and forward). */
  leading?: JSX.Element;
  /** Shown after the bar's own buttons (the note's menu). */
  trailing?: JSX.Element;
  /** The note's properties, drawn for one place. A panel beside the note takes their place. */
  properties?: (place: ShownPlace, close: () => void) => JSX.Element;
  /** Where the layout puts them. Without a word from it, in a card that a button opens. */
  propertiesPlace?: NotePropertiesPlace;
  /** Put the cursor in the title with the name selected (a note just created). */
  focusTitle?: boolean;
  /** Bumps after the index publishes a saved note revision. */
  indexVersion?: number;
  /** The pages to offer, when the note is opened from a folder that shows some of them. */
  onlyPages?: readonly string[] | null;
}

const hostLive: LiveBackend = {
  open: (key, path, revision, source) => host.liveOpen(key, path, revision, source),
  edit: (key, revision, batches) => host.liveEdit(key, revision, batches),
  close: (key) => host.liveClose(key),
};

/** One live parse per opened note session. The key names the vault and the note; until
 *  notes have catalog entity IDs (D52), the path is the note's part of it (REQ-EDT-10). */
let liveSessions = 0;

/** The note's title is its file name, without the folder and ".md". */
const titleOf = (path: string) => path.split("/").pop()!.replace(/\.md$/i, "");

function statusLabel(s: EditorStatus): string {
  switch (s.kind) {
    case "loading": return "Loading…";
    case "clean": return "Saved";
    case "dirty": return "Unsaved changes";
    case "saving": return "Saving…";
    case "read_only":
      return s.reason === "vault_read_only" ? "Read-only vault"
        : s.reason === "file_read_only" ? "Read-only file" : "Read-only: not valid UTF-8";
    case "error": return `Not saved: ${s.message}`;
    case "conflict":
      return s.reason === "removed" ? "Deleted or moved on disk" : "Changed on disk";
  }
}

function publishCursor(view: EditorView, path: string) {
  const head = view.state.selection.main.head;
  const line = view.state.doc.lineAt(head);
  setCursorPosition({ path, line: line.number, column: head - line.from + 1 });
}

const crumbs = (path: string) => path.split("/").slice(0, -1);
const fileName = (path: string) => path.split("/").pop()!;

export function Editor(props: EditorProps) {
  let surface!: HTMLDivElement;
  let view: EditorView | undefined;
  const [session, setSession] = createSignal<EditorSession | null>(null);
  const [titleRepeated, setTitleRepeated] = createSignal(false);
  const [ruleDiagnostics, setRuleDiagnostics] = createSignal<FormulaDiagnostic[]>([]);
  const [ownRules, setOwnRules] = createSignal<OwnRuleStyles>({ variables: {} });
  let buffer!: EditorBuffer;
  let unregisterFocus: (() => void) | undefined;
  /** The vault's status map (D15), as the index holds it. */
  const [taskStatuses, setTaskStatuses] = createSignal<readonly TaskStatusDefinition[]>();
  let missingLinks: ReadonlySet<string> = new Set();
  let currentTheme = document.documentElement.dataset.theme;
  onAppearanceChange(() => {
    view?.requestMeasure();
    const nextTheme = document.documentElement.dataset.theme;
    if (nextTheme === currentTheme) return;
    currentTheme = nextTheme;
    view?.dispatch({ effects: themeChanged.of(null) });
  });

  const pages = createNotePages({
    view: () => view,
    session,
    path: () => props.path,
    only: () => props.onlyPages ?? null,
    readOnly: () => {
      const status = session()?.status().kind;
      return !props.onRename || status === "loading" || status === "read_only" || status === "conflict";
    },
  });

  const extensions = [ruleLineStyles(), pages.extension, noteEditorExtensions({
    onEdit: (edits, selection, userEvent) => session()?.noteEdit(edits, buffer, selection, userEvent),
    undo: () => pages.history(() => session()?.undo() ?? false),
    redo: () => pages.history(() => session()?.redo() ?? false),
    onSave: () => void session()?.save(),
    onBlur: () => void session()?.save(),
    onFollowLink: (target, position, inNewTab) => props.onFollowLink?.(target, position, inNewTab),
    onInstantiate: (schemaId, created) => props.onInstantiate?.(schemaId, created),
    onTag: (tag) => props.onTag?.(tag),
    embed: (target) => props.embed?.(target, session()?.path() ?? props.path) ?? Promise.resolve(null),
    badge: props.badge,
    ancestorPaths: () => new Set([session()?.path() ?? props.path]),
    mountMirror: (content, container, ancestors) => mountLiveMirror({
      content,
      container,
      ancestors,
      vaultKey: props.vaultKey,
      scope: props.scope,
      backend: props.backend,
      embed: props.embed,
      image: props.image,
      onFollowLink: props.onFollowLink,
      onTag: props.onTag,
      sanitize: props.sanitize,
      taskStatuses,
    }),
    image: (target) => props.image?.(target) ?? Promise.resolve({ problem: target }),
    viewBlock: (position, body, container, changed) => {
      const owner = session();
      const live = owner?.live;
      if (!owner || !live) {
        container.textContent = "This view is shown once the note's editor session is ready.";
        return () => {};
      }
      return mountLiveViewBlock(container, { body, path: () => owner.path(), live, from: () => 0, position, changed });
    },
    staticViewBlock: mountStaticViewBlock,
    suggest: props.suggest ? {
      ...props.suggest,
      notes: (query, field) => props.suggest!.notes(query, field, session()?.path() ?? props.path),
      newConcept: async (field) =>
        (await props.suggest!.newConcept?.(field, session()?.path() ?? props.path)) ?? null,
      async makePortable(path, blockId) {
        const owner = session();
        const write = async () => (await props.suggest!.makePortable?.(path, blockId)) ?? null;
        return owner?.path() === path ? owner.writeOutside(write) : write();
      },
    } : undefined,
    sanitize: props.sanitize,
    images: props.saveAttachment ? {
      save: (name, bytes) => props.saveAttachment!(session()?.path() ?? props.path, name, bytes),
      failed: (message) => props.onAttachmentError?.(message),
    } : undefined,
    taskStatuses,
    missingLinks: () => missingLinks,
  })];

  function makeBuffer(): EditorBuffer {
    return {
      getText: () => view!.state.doc.toString(),
      replaceText(text, origin = "external") {
        const v = view!;
        const head = Math.min(v.state.selection.main.head, text.length);
        v.dispatch({
          changes: { from: 0, to: v.state.doc.length, insert: text },
          selection: { anchor: head },
          annotations: [
            fromDisk.of(true),
            sessionChange.of({ source: session()?.path() ?? props.path, origin }),
            Transaction.addToHistory.of(false),
          ],
        });
        checkTitle();
      },
      applyEdits(edits, change) {
        view!.dispatch({
          changes: edits,
          annotations: [
            fromSession.of(true),
            ...(change ? [sessionChange.of(change)] : []),
            Transaction.addToHistory.of(false),
          ],
        });
      },
      setReadOnly(ro) {
        view!.dispatch({ effects: [readOnly.reconfigure(EditorState.readOnly.of(ro)), readOnlyReconfigured.of(null)] });
      },
    };
  }

  /** A note that opens with its own name as a heading does not get the name a second time above it.
      Checked when text is loaded or the note is renamed, so nothing moves while a person types. */
  function checkTitle() {
    const doc = view!.state.doc;
    const front = readFrontMatter(doc);
    let line = front ? doc.lineAt(front.end).number + 1 : 1;
    while (line < doc.lines && !doc.line(line).text.trim()) line += 1;
    setTitleRepeated(line <= doc.lines && doc.line(line).text.trim() === `# ${titleOf(session()?.path() ?? props.path)}`);
  }

  function goToLine(line: number | null | undefined) {
    if (!view || !line) return;
    const doc = view.state.doc;
    const at = doc.line(Math.min(Math.max(line, 1), doc.lines)).from;
    view.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: "start" }) });
  }

  /** Notes the selection and the line at the top of the window, for when the note is opened again. */
  function rememberPlace(s: EditorSession) {
    if (s.status().kind === "loading") return;
    const { state, documentTop } = view!;
    const edge = surface.parentElement!.getBoundingClientRect().top;
    const line = view!.lineBlockAtHeight(edge - documentTop);
    const { anchor, head } = state.selection.main;
    const lineTop = view!.coordsAtPos(line.from)?.top ?? documentTop + line.top;
    keepPlace(s.vaultKey, s.path(), { anchor, head, top: line.from, margin: lineTop - edge });
  }

  /** A note opens at the line asked for, or else where it was last left. */
  function arrive(s: EditorSession, line: number | null | undefined) {
    if (line) return goToLine(line);
    const place = placeIn(s.vaultKey, s.path());
    if (!place) return;
    const within = (at: number) => Math.min(at, view!.state.doc.length); // the file may be shorter now
    view!.dispatch({
      selection: { anchor: within(place.anchor), head: within(place.head) },
      effects: EditorView.scrollIntoView(within(place.top), { y: "start", yMargin: place.margin }),
    });
  }

  /** `hadDraft`: the note was opened with parked text, whose draft is still stored. */
  let open: { s: EditorSession; detach: () => void; release: () => void } | null = null;

  /** Leaving a note never asks anything: its text is saved, or, if it cannot be (a
   *  conflict), kept as a draft and offered again when the note is reopened. */
  function closeOpen() {
    if (!open) return;
    const { s, detach, release } = open;
    rememberPlace(s);
    editorClosed(s);
    open = null;
    unregisterFocus?.();
    unregisterFocus = undefined;
    detach();
    release();
  }

  onMount(() => {
    const trackCursor = EditorView.updateListener.of((u) => {
      if (u.selectionSet || u.docChanged || u.focusChanged) publishCursor(u.view, session()?.path() ?? props.path);
    });
    view = new EditorView({ parent: surface, state: EditorState.create({ extensions: [extensions, trackCursor] }) });
    buffer = makeBuffer();
    onCleanup(() => setCursorPosition(null));
    const onFocus = () => void session()?.checkDisk();
    // Leaving the window counts as leaving the note: save now rather than on a timer.
    const onLeave = () => void session()?.save();
    const onVisibility = () => { if (document.hidden) onLeave(); };
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onLeave);
    document.addEventListener("visibilitychange", onVisibility);
    onCleanup(() => {
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onLeave);
      document.removeEventListener("visibilitychange", onVisibility);
      closeOpen(); // reads the text before the view goes
      view?.destroy();
    });
  });

  /** The card with the note's properties stays open from note to note, until it is closed. */
  const [showing, setShowing] = createSignal(false);
  let propertiesButton: HTMLButtonElement | undefined;
  const closeProperties = () => {
    setShowing(false);
    // Hidden properties have no button to go back to.
    if (propertiesButton?.isConnected) propertiesButton.focus();
    else view?.focus();
  };
  const place = () => props.propertiesPlace ?? "card";
  const inCard = () => place() === "card" || place() === "hidden";
  const onToggleProperties = (event: Event) => {
    if ((event as CustomEvent<string>).detail !== (session()?.path() ?? props.path)) return;
    if (inCard()) setShowing(!showing());
    // Always in view, so the command goes to them.
    else surface.closest(".editor")!.querySelector<HTMLElement>(".note-properties :is(input, select, button):not(:disabled)")?.focus();
  };
  const propertiesAt = (where: ShownPlace) => (
    <Show when={place() === where && !beside()}>{props.properties?.(where, closeProperties)}</Show>
  );
  window.addEventListener("note:properties", onToggleProperties);
  onCleanup(() => window.removeEventListener("note:properties", onToggleProperties));
  const beside = () => propertiesShownBeside(session()?.path() ?? props.path);
  // Visual rule custom properties on this note's blocks, kept current by a live query (W3).
  createEffect(
    on(
      () => session()?.path() ?? null,
      (path) => {
        if (!path) {
          setRuleDiagnostics([]);
          return;
        }
        const stop = followNoteRuleStyles({
          backend: host,
          path,
          apply: (entries) => view?.dispatch({ effects: setRuleLineStyles.of(entries) }),
          onDiagnostics: setRuleDiagnostics,
          blockEnd: (line, kind) => liveBlockEnd(session()?.live?.parse() ?? null, view?.state.doc, line, kind),
        });
        onCleanup(stop);
        onCleanup(followOwnRuleStyles(host, path, setOwnRules));
      },
    ),
  );

  // The note's own style tags: what rules put on it, then the look a person gave it.
  const look = () => lookOf(session()?.path() ?? props.path);
  const styleTags = () => [...new Set([...(ownRules().tags?.split(" ") ?? []), look()])].filter(Boolean).join(" ") || undefined;
  // Lines may have other heights now.
  createEffect(on(styleTags, () => view?.requestMeasure(), { defer: true }));

  // One session per note. A fresh EditorState per note keeps undo history from crossing notes.
  createEffect(
    on(
      () => [props.vaultKey, props.path] as const,
      ([vaultKey, path]) => {
        if (open && open.s.vaultKey === vaultKey && open.s.path() === path) return; // the open note was renamed: same session
        closeOpen(); // snapshots its text before the view is reset below
        view!.setState(EditorState.create({ extensions }));
        let hadDraft = false;
        const scope = props.scope;
        let createdSession: EditorSession | undefined;
        const lease = acquireSession(
          vaultKey,
          path,
          () => {
            const live = new LiveSync(`${vaultKey}\u0000${path}\u0000${++liveSessions}`, path, hostLive);
            createdSession = new EditorSession(vaultKey, path, props.backend, undefined, live, hostCollab);
            return createdSession;
          },
          async (s) => {
            const left = await s.close();
            if (left !== null) await park(scope, s.path(), left);
            else if (hadDraft) await dropDraft(s.path());
          },
        );
        const s = lease.session;
        const detach = s.attachBuffer(buffer);
        const entry = { s, detach, release: lease.release };
        open = entry;
        setSession(s);
        unregisterFocus = registerEditorFocus(s, () => view?.focus());
        const line = props.line;
        if (lease.created) {
          const unreadable = () => (s.holdDraft(null), null); // not the same as absent
          // The draft is read before the note, so it is back before anything can be typed.
          void lease.ready
            .then(() => takeParked(scope, path).catch(unreadable))
            .then((left) => {
              if (left !== null) {
                // Listed until the editor takes it in, which a failed or read-only load
                // puts off and an embed may keep the session open for.
                const unlist = returnParked(scope, path, left);
                s.holdDraft(left, () => { hadDraft = true; unlist(); });
              }
              return s.load();
            })
            .then(() => { if (open === entry) arrive(s, line); });
        } else {
          arrive(s, line);
        }
      },
    ),
  );

  createEffect(
    on(
      () => [session()?.path(), props.indexVersion] as const,
      async ([path]) => {
        if (!path) return;
        try {
          setTaskStatuses((await host.propertyInspector(path)).task_statuses);
        } catch {
          // Not indexed yet: the fallback or the last map stays until the next index pass.
        }
      },
    ),
  );
  createEffect(on(() => props.indexVersion, () => void session()?.recheckRemoved(), { defer: true }));
  createEffect(on(() => session()?.path(), () => view && checkTitle(), { defer: true }));
  createEffect(on(taskStatuses, () => view?.dispatch({ effects: redrawTasks.of(null) })));
  // Links that name no file are drawn dashed. The index says which, after each save.
  createEffect(on(() => [session()?.path(), props.indexVersion] as const, async ([path]) => {
    if (!path) return;
    let found: ReadonlySet<string> = new Set();
    try {
      found = new Set((await host.linkOutgoing(path)).filter((l) => l.missing && !isRelativeLink(l.path)).map((l) => l.target));
    } catch {
      // No answer: nothing is marked. The links panel reports a failed read.
    }
    if (session()?.path() !== path) return;
    const changed = found.size !== missingLinks.size || [...found].some((target) => !missingLinks.has(target));
    missingLinks = found;
    if (changed) view?.dispatch({ effects: redrawTasks.of(null) });
  }));
  // A stale parse (null) keeps the view widgets, mapped through the edits, until the next
  // one (D146). Only a switch to another session clears them.
  createEffect((previous: EditorSession | null) => {
    const current = session() ?? null;
    const parse = current?.live?.parse() ?? null;
    if (parse || current !== previous) {
      view?.dispatch({
        effects: coreViewBlocksChanged.of(parse ? { from: 0, positions: parse.view_blocks } : null),
      });
    }
    return current;
  }, null);

  // A new file can open before its first index pass gives it a catalog ID. Promote the
  // temporary vault+path session key when that pass publishes a revision.
  let identityLookup = 0;
  createEffect(
    on(
      () => [props.vaultKey, props.path, props.indexVersion] as const,
      ([vaultKey, path]) => {
        const current = session();
        if (!current || current.vaultKey !== vaultKey || current.path() !== path) return;
        const lookup = ++identityLookup;
        void host.noteIdentityId(path).then((id) => {
          if (
            id && lookup === identityLookup && session() === current && current.path() === path
          ) current.adoptNoteEntityId(id);
        }).catch((error) => {
          console.error("Unable to refresh the catalog identity for an open note", error);
        });
      },
      { defer: true },
    ),
  );

  // Keep every match so each D135 `schema:` keymap atom can test membership.
  const [schemaIds, setSchemaIds] = createSignal<string[]>([]);
  let schemaLookup = 0;
  createEffect(
    on(
      () => [session()?.path(), props.indexVersion] as const,
      ([path]) => {
        const lookup = ++schemaLookup;
        if (!path) return setSchemaIds([]);
        setSchemaIds([]);
        void host.noteSchemaIds(path).then((ids) => {
          if (lookup === schemaLookup && session()?.path() === path) setSchemaIds(ids);
        }).catch((error) => console.error("Unable to read the schemas of an open note", error));
      },
    ),
  );

  // A new line in the note already open (another search hit, a link to a heading).
  createEffect(
    on(
      () => props.line,
      (line) => { if (session()?.status().kind !== "loading") goToLine(line); },
      { defer: true },
    ),
  );

  // Only the open note's own path moving (a rename) is reported. Tracking props.path too
  // let a switch to another note run this before the new session, reporting the old path.
  createEffect(on(() => session()?.path(), (p) => {
    if (p && p !== untrack(() => props.path)) props.onPathChange?.(p);
  }));

  const conflict = () => {
    const s = session()?.status();
    return s?.kind === "conflict" ? s : null;
  };

  let title!: HTMLInputElement;
  /** Why the typed title was refused. The text stays in the field beside it. */
  const [titleProblem, setTitleProblem] = createSignal<{ path: string; message: string; left: boolean } | null>(null);
  let titleEntered = false;
  const notRenamed = (path: string, message: string) => setState("notice", `${titleOf(path)} was not renamed. ${message}`);
  // Another note takes the reason's place. One left by a click elsewhere may not have been read,
  // so the status bar keeps it; opening a note has just cleared it.
  createEffect(on(() => props.path, () => {
    const problem = titleProblem();
    if (problem?.left) notRenamed(problem.path, problem.message);
    setTitleProblem(null);
  }, { defer: true }));

  /** Leaving the title renames the note when its text changed. Links to it follow. */
  async function renameTo(input: HTMLInputElement) {
    const entered = titleEntered;
    titleEntered = false;
    const path = session()?.path() ?? props.path;
    const name = input.value.trim();
    if (!name || name === titleOf(path) || !props.onRename) {
      setTitleProblem(null);
      input.value = titleOf(path);
      return;
    }
    const shown = props.path;
    await session()?.save(); // the file moves with its latest text
    try {
      await props.onRename(path, name);
      setTitleProblem(null);
    } catch (e) {
      // Another note is on screen by now, so the status bar has to say it.
      if (props.path !== shown) return void notRenamed(path, errorText(e));
      setTitleProblem({ path, message: errorText(e), left: !entered });
      // Enter asked for this name, so the cursor comes back to correct it.
      if (entered) input.focus();
    }
  }

  createEffect(
    on(
      () => [props.focusTitle, props.path] as const,
      ([focus]) => {
        if (!focus) return;
        requestAnimationFrame(() => {
          title.focus();
          title.select();
        });
      },
    ),
  );

  const styling = () => {
    const styled = lookPanelFor();
    return styled?.kind === "note" && styled.path === (session()?.path() ?? props.path);
  };

  async function copyMine() {
    try {
      await navigator.clipboard.writeText(view!.state.doc.toString());
      setState({ notice: "Your text was copied.", error: null });
    } catch (error) {
      setState({ notice: null, error: `Could not copy your text: ${error}` });
    }
  }

  /** A click on the blank page under the text goes on writing at its end. */
  function writeBelow(ev: MouseEvent & { currentTarget: HTMLElement; target: Element }) {
    const page = ev.currentTarget;
    if (!view || ev.button !== 0 || (ev.target !== page && !ev.target.matches(".backlinks, .backlinks-title"))) return;
    const onScrollbar = ev.clientX >= page.getBoundingClientRect().left + page.clientLeft + page.clientWidth;
    if (onScrollbar || ev.clientY < surface.getBoundingClientRect().bottom) return;
    ev.preventDefault();
    view.focus();
    view.dispatch({ selection: { anchor: view.state.doc.length }, scrollIntoView: true });
  }

  return (
    <div
      class="editor"
      data-part="editor"
      data-style={styleTags()}
      data-look={look()}
      data-own-colors={hasOwnColors(look()) ? "" : undefined}
      data-own-paper={hasOwnPaper(look()) ? "" : undefined}
      data-own-font={hasOwnFont(look()) ? "" : undefined}
      style={ownRules().variables}
      role="group"
      aria-label="Editor"
      data-note-path={session()?.path() ?? props.path}
      onFocusIn={() => { const s = session(); if (s) editorFocused(s); }}
      data-properties-shown={props.properties || beside() ? "" : undefined}
      data-title-repeated={titleRepeated() ? "" : undefined}
      data-schema-ids={JSON.stringify(schemaIds())}
      data-schema-id={schemaIds().length === 1 ? schemaIds()[0] : undefined}
    >
      <header class="editor-bar" data-part="titlebar">
        {props.leading}
        <nav class="editor-path" aria-label="Location" title={session()?.path() ?? props.path}>
          <For each={crumbs(session()?.path() ?? props.path)}>
            {(part) => <span class="editor-crumb">{part} /</span>}
          </For>
          <span class="editor-crumb-current">{titleOf(session()?.path() ?? props.path)}<span class="note-extension">{fileName(session()?.path() ?? props.path).slice(titleOf(session()?.path() ?? props.path).length)}</span></span>
        </nav>
        <Show when={session()}>
          {(s) => (
            <>
              <span class="editor-status" data-state={s().status().kind}>
                {statusLabel(s().status())}
              </span>
              <Show when={s().collabState}>
                {(state) => (
                  <span class="editor-status" data-collab={state().kind} title={
                    state().kind === "waiting" || state().kind === "unsupported"
                      ? (state() as { reason: string }).reason
                      : undefined
                  }>
                    {collabLabel(state())}
                    <Show when={state().kind === "waiting"}>
                      {" "}
                      <button class="editor-action" data-kind="link" onClick={() => void s().shared?.retryNow()}>
                        Retry sync
                      </button>
                    </Show>
                  </span>
                )}
              </Show>
              {/* Saving is automatic and constant while typing; only states that need action are spoken. */}
              <span class="visually-hidden" role="status">
                {["read_only", "error", "conflict"].includes(s().status().kind) ? statusLabel(s().status()) : ""}
              </span>
            </>
          )}
        </Show>
        <Show when={props.properties && place() === "card" && !beside()}>
          <button
            ref={propertiesButton}
            class="editor-action"
            data-kind="icon"
            aria-label="Properties"
            title="Show this note's properties"
            aria-expanded={showing()}
            onClick={() => setShowing(!showing())}
          >
            <PropertiesIcon aria-hidden="true" />
          </button>
        </Show>
        <Show when={props.onRename}>
          <button
            class="editor-action"
            data-kind="icon"
            aria-label="Style this note"
            title="Change how this note looks"
            aria-expanded={styling()}
            onClick={() => (styling() ? closeLookPanel() : openLookPanel(session()?.path() ?? props.path))}
          >
            <StyleIcon aria-hidden="true" />
          </button>
        </Show>
        {props.trailing}
        <Show when={session()?.historyNotice()}>
          {(notice) => <span class="editor-notice" role="status">{notice()}</span>}
        </Show>
      </header>

      <Show when={showing() && inCard() && !beside()}>{props.properties?.("card", closeProperties)}</Show>

      <RuleDiagnostics diagnostics={ruleDiagnostics()} />

      <Show when={conflict()}>
        {(c) => (
          <div class="editor-banner" role="alert">
            <AlertIcon aria-hidden="true" />
            <Switch>
              <Match when={c().reason === "removed"}>
                <p>This note was deleted or moved outside the app. Your text is still here.</p>
                <div class="editor-actions">
                  <button class="editor-action" onClick={() => void copyMine()}>Copy my text</button>
                  <button class="editor-action" data-kind="link" onClick={() => void session()?.checkDisk()}>Check again</button>
                </div>
              </Match>
              <Match when={c().reason !== "removed"}>
                <p>
                  {c().reason === "save_rejected"
                    ? "Not saved: the file changed on disk since you opened it."
                    : c().reason === "kept_draft"
                      ? "Text typed here was not saved, and it differs from the file on disk."
                      : "The file changed on disk while you were editing."}{" "}
                  Nothing has been overwritten.
                </p>
                <div class="editor-actions">
                  <button class="editor-action" onClick={async () => {
                    if (await host.askYesNo("Discard what you typed and use the version on disk? This cannot be undone.", "Use the disk version?")) await session()?.reloadFromDisk();
                  }}>
                    Use the disk version
                  </button>
                  <button class="editor-action" data-kind="danger" onClick={() => void session()?.keepMine()}>
                    Keep mine and overwrite
                  </button>
                </div>
                <Show when={session()}>{(current) => <ThreeWayCompare session={current()} />}</Show>
              </Match>
            </Switch>
          </div>
        )}
      </Show>

      <div class="editor-panes">
        <div class="editor-scroll" onMouseDown={writeBelow}>
          <input
            ref={title}
            class="editor-title"
            aria-label="Title (renames the note)"
            title={titleOf(session()?.path() ?? props.path)}
            spellcheck={false}
            readOnly={!props.onRename}
            value={titleOf(session()?.path() ?? props.path)}
            onKeyDown={(ev) => {
              if (composing(ev)) return;
              if (ev.key === "Enter" || ev.key === "ArrowDown") {
                ev.preventDefault();
                titleEntered = ev.key === "Enter";
                view?.focus();
              } else if (ev.key === "Escape") {
                ev.currentTarget.value = titleOf(session()?.path() ?? props.path);
                view?.focus();
              }
            }}
            aria-invalid={titleProblem()?.path === (session()?.path() ?? props.path) ? true : undefined}
            onInput={() => setTitleProblem(null)}
            onBlur={(ev) => void renameTo(ev.currentTarget)}
          />
          <Show when={titleProblem()?.path === (session()?.path() ?? props.path) && titleProblem()}>
            {(problem) => <p class="editor-title-error" role="alert">{problem().message}</p>}
          </Show>
          {propertiesAt("above")}
          <pages.Bar />
          <div class="editor-surface" ref={surface} />
          {propertiesAt("below")}
          {props.footer}
        </div>
      </div>
      {propertiesAt("strip")}
    </div>
  );
}
