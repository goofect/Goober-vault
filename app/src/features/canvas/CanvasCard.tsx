// One card on a canvas: its header controls, and the note, text, link or group it shows.

import { batch, createEffect, createMemo, createSignal, Match, onCleanup, Show, Switch } from "solid-js";
import { errorText, host, type CanvasNode, type EmbedLoad } from "../../host";
import { followLink, state } from "../../state/vault";
import type { EmbedContent } from "../editor";
import { mountLiveMirror } from "../editor/mirror";
import { registerFlush, trackClosing } from "../editor/registry";
import type { MirrorOptions } from "../editor/mirror";
import { drawStaticViewBlocks, showSection } from "../editor/livePreview";
import { mountStaticViewBlock } from "../editor/viewBlocks";
import { type CanvasStyle } from "../rules/canvasStyle";
import { CANVAS_CARD_SCOPE_ID } from "../theme/scope";

const TITLE_LENGTH = 60;

/** A text card's first line of text, without the Markdown marks that open or wrap it. */
function firstLine(text: string): string {
  const line = text.split("\n")
    .map((raw) => raw.replace(/^\s*(?:#{1,6}\s+|>\s*|[-*+]\s+(?:\[.\]\s+)?)/, "").replace(/\*\*|`/g, "").trim())
    .find(Boolean) ?? "";
  return line.length > TITLE_LENGTH ? `${line.slice(0, TITLE_LENGTH).trimEnd()}…` : line;
}

export function canvasNodeLabel(node: CanvasNode): string {
  const kinds: Partial<Record<CanvasNode["type"], string>> = { text: "Text card", link: "Link card", group: "Group" };
  return node.label || node.file || node.url || (node.type === "text" && firstLine(node.text ?? "")) || kinds[node.type] || node.id;
}

export function CanvasCard(props: {
  node: CanvasNode;
  left: number;
  top: number;
  viewState: NonNullable<MirrorOptions["viewState"]>;
  styleForNode: (node: CanvasNode, resolvedPath: string | null) => CanvasStyle;
  styleTagsForNode: (node: CanvasNode, resolvedPath: string | null) => string | undefined;
  vaultKey: string;
  vaultRoot: string;
  canConnect: boolean;
  connectionActive: boolean;
  connectingFrom: boolean;
  writing: boolean;
  onStartConnect: (event: MouseEvent) => void;
  onStartPointerConnect: (event: PointerEvent) => void;
  onConnectTo: () => void;
  dragOffset: { x: number; y: number } | null;
  onStartMove: (event: PointerEvent) => void;
  onMoveKey: (event: KeyboardEvent) => void;
  onRemove: () => void;
  onSaveText: (text: string) => Promise<boolean>;
  removing: boolean;
}) {
  // A text card's new text while it is being written; null when it is only shown.
  const [draft, setDraft] = createSignal<string | null>(null);
  const startEditing = () => setDraft(props.node.text ?? "");
  let saving: Promise<void> | null = null;
  // A blur and a flush can both finish the same edit; the second waits for the first.
  const finishEditing = (): Promise<void> =>
    saving ??= saveDraft().finally(() => { saving = null; });
  const saveDraft = async () => {
    const text = draft()?.trim();
    if (text === undefined) return;
    // An emptied card keeps its old text; removing the card is how to delete it.
    if (!text || text === props.node.text) setDraft(null);
    // A save that fails leaves the text in the box.
    else if (await props.onSaveText(text)) setDraft(null);
  };
  // Quitting or switching vaults saves what is being typed; so does a card that scrolls
  // out of view, which may never see a blur.
  onCleanup(registerFlush(async () => {
    await finishEditing();
    if (draft() !== null) throw new Error("A canvas card's text could not be saved.");
  }));
  onCleanup(() => { if (draft() !== null) trackClosing(finishEditing()); });
  const [resolvedPath, setResolvedPath] = createSignal<string | null>(props.node.canonical_id ? null : props.node.file ?? null);
  const nodeStyle = createMemo(() => props.styleForNode(props.node, resolvedPath()));
  const label = () => canvasNodeLabel(props.node);
  const accessibleLabel = () => [label(), nodeStyle().badgeText].filter(Boolean).join(", ");
  return (
    <article
      class="spatial-canvas-card"
      data-scope-id={CANVAS_CARD_SCOPE_ID}
      data-canvas-node-id={props.node.id}
      data-canonical-id={props.node.canonical_id}
      data-style={props.styleTagsForNode(props.node, resolvedPath())}
      aria-label={accessibleLabel()}
      title={accessibleLabel()}
      style={{
        left: `${props.node.x - props.left}px`,
        top: `${props.node.y - props.top}px`,
        width: `${props.node.width}px`,
        height: `${props.node.height}px`,
        "background-color": nodeStyle().fill,
        "border-color": nodeStyle().stroke,
        "border-width": nodeStyle().strokeWidth === undefined ? undefined : `${nodeStyle().strokeWidth}px`,
        color: nodeStyle().text,
        opacity: nodeStyle().opacity,
        transform: props.dragOffset ? `translate(${props.dragOffset.x}px, ${props.dragOffset.y}px)` : undefined,
      }}
      data-moving={props.dragOffset ? "true" : undefined}
    >
      <header class="spatial-canvas-card-title" data-has-rule-badge={Boolean(nodeStyle().badgeText || nodeStyle().badgeIcon)}>
        <span
          class="spatial-canvas-card-label"
          style={{
            color: nodeStyle().text,
            "text-decoration-line": nodeStyle().strikethrough ? "line-through" : undefined,
          }}
        >
          {label()}
        </span>
        <Show when={nodeStyle().badgeText || nodeStyle().badgeIcon}>
          <span
            class="spatial-canvas-card-rule-badge"
            title={nodeStyle().badgeText}
            style={{
              color: nodeStyle().text,
              "background-color": nodeStyle().fill,
              "border-color": nodeStyle().stroke,
            }}
          >
            <Show when={nodeStyle().badgeIcon}>
              <span
                class="spatial-canvas-card-rule-icon"
                aria-hidden="true"
                style={{ "--canvas-rule-badge-icon": nodeStyle().badgeIcon }}
              />
            </Show>
            <Show when={nodeStyle().badgeText}>{nodeStyle().badgeText}</Show>
          </span>
        </Show>
        <button
          type="button"
          class="editor-action spatial-canvas-move-control"
          aria-label={`Move ${label()}. Drag, or use the arrow keys; Shift moves further.`}
          title="Move"
          onPointerDown={props.onStartMove}
          onKeyDown={props.onMoveKey}
        >
          <span aria-hidden="true">⠿</span>
        </button>
        <Show when={props.node.type === "text"}>
          <button
            type="button"
            class="editor-action spatial-canvas-edit-control"
            aria-label="Edit card text"
            title="Edit text"
            onClick={startEditing}
          >
            <span aria-hidden="true">✎</span>
          </button>
        </Show>
        <button
          type="button"
          class="editor-action spatial-canvas-remove-control"
          aria-label={`Remove ${label()} from the canvas`}
          title="Remove from canvas"
          disabled={props.removing}
          onClick={props.onRemove}
        >
          <span aria-hidden="true">×</span>
        </button>
        <Show when={props.canConnect && (!props.connectionActive || props.connectingFrom)}>
          <button
            type="button"
            class="editor-action spatial-canvas-connect-control"
            aria-label={props.connectingFrom ? `Cancel connection from ${label()}` : `Connect from ${label()}`}
            disabled={props.writing}
            onPointerDown={props.onStartPointerConnect}
            onClick={props.onStartConnect}
          >
            {props.connectingFrom ? "Cancel" : "Connect"}
          </button>
        </Show>
        <Show when={props.canConnect && props.connectionActive && !props.connectingFrom}>
          <button
            type="button"
            class="editor-action spatial-canvas-connect-control"
            aria-label={`Connect to ${label()}`}
            disabled={props.writing}
            onClick={props.onConnectTo}
          >
            Connect to
          </button>
        </Show>
      </header>
      <Switch>
        <Match when={props.node.type === "file"}>
          <CanvasFileCard
            node={props.node}
            viewState={props.viewState}
            vaultKey={props.vaultKey}
            vaultRoot={props.vaultRoot}
            onResolvedPath={setResolvedPath}
          />
        </Match>
        <Match when={props.node.type === "text"}>
          <Show when={draft() !== null} fallback={
            <pre
              class="spatial-canvas-card-body spatial-canvas-card-text"
              style={{ color: nodeStyle().text, "text-decoration-line": nodeStyle().strikethrough ? "line-through" : undefined }}
              onDblClick={startEditing}
            >
              {props.node.text ?? ""}
            </pre>
          }>
            <textarea
              class="spatial-canvas-card-body spatial-canvas-card-input"
              aria-label="Card text"
              value={draft() ?? ""}
              ref={(element) => queueMicrotask(() => element.focus())}
              onInput={(event) => setDraft(event.currentTarget.value)}
              onBlur={() => void finishEditing()}
              onKeyDown={(event) => {
                if (event.key === "Escape") setDraft(null);
                else if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) void finishEditing();
                else return;
                event.preventDefault();
                event.stopPropagation();
              }}
            />
          </Show>
        </Match>
        <Match when={props.node.type === "link"}>
          <p
            class="spatial-canvas-card-body spatial-canvas-card-text"
            style={{ color: nodeStyle().text, "text-decoration-line": nodeStyle().strikethrough ? "line-through" : undefined }}
          >
            {props.node.label ?? props.node.url ?? ""}
          </p>
        </Match>
        <Match when={props.node.type === "group"}>
          <p
            class="spatial-canvas-card-body spatial-canvas-card-text"
            style={{ color: nodeStyle().text, "text-decoration-line": nodeStyle().strikethrough ? "line-through" : undefined }}
          >
            {props.node.label ?? ""}
          </p>
        </Match>
      </Switch>
    </article>
  );
}

function CanvasFileCard(props: {
  node: CanvasNode;
  viewState: NonNullable<MirrorOptions["viewState"]>;
  vaultKey: string;
  vaultRoot: string;
  onResolvedPath: (path: string) => void;
}) {
  let body!: HTMLDivElement;
  let staticBody!: HTMLDivElement;
  let liveBody!: HTMLDivElement;
  let cancelled = false;
  let lookupPath: string | null | undefined;
  let lookupPathVersion: number | null | undefined;
  let lookupIdentityVersion: number | null | undefined;
  let lookupIndexVersion: number | null | undefined;
  let observedIdentityVersion = state.noteIdentityVersion;
  let inAppRenameChain: { from: string; to: string } | null = null;
  let loadToken = 0;
  let mountToken = 0;
  let mounting = false;
  let content: EmbedContent | null = null;
  let disposeMirror: (() => void) | undefined;
  let disposeViews: (() => void) | undefined;
  let staticMarkup: string | null = null;
  let staticPath: string | null = null;
  const [targetPath, setTargetPath] = createSignal<string | null>(props.node.canonical_id ? null : props.node.file ?? null);
  const [status, setStatus] = createSignal("Loading card…");
  const [available, setAvailable] = createSignal(false);
  const [liveError, setLiveError] = createSignal("");
  const hasFocus = () => body.contains(document.activeElement);

  const renderStatic = (resolved: EmbedContent, force = false) => {
    const nextBody = document.createElement("div");
    if (resolved.html === null) {
      nextBody.textContent = "Attachments are not shown yet.";
    } else {
      showSection(nextBody, resolved.html, resolved.line, resolved);
    }
    const markup = resolved.html === null ? nextBody.textContent ?? "" : nextBody.innerHTML;
    if (force || markup !== staticMarkup || resolved.path !== staticPath) {
      disposeViews?.();
      disposeViews = undefined;
      staticBody.replaceChildren(...Array.from(nextBody.childNodes));
      staticMarkup = markup;
      staticPath = resolved.path;
      if (resolved.html !== null) {
        disposeViews = drawStaticViewBlocks(staticBody, resolved.path, mountStaticViewBlock);
      }
    }
    staticBody.hidden = Boolean(disposeMirror || mounting);
  };

  const startLive = () => {
    if (cancelled || !content || content.html === null || !hasFocus() || mounting || disposeMirror) return;
    setLiveError("");
    const token = ++mountToken;
    mounting = true;
    staticBody.hidden = true;
    liveBody.hidden = false;
    const block = content.anchor ?? content.blockId;
    const fragment = block ? `#^${block}` : content.headingPath ? `#${content.headingPath}` : "";
    const options: MirrorOptions = {
      content,
      container: liveBody,
      viewState: props.viewState,
      ancestors: new Set([content.path, content.path + fragment.toLowerCase()]),
      vaultKey: props.vaultKey,
      scope: props.vaultRoot,
      onFollowLink: (target) => void followLink(target),
      embed: async (target, currentPath) => toEmbedContent(await host.embedLoad(target, currentPath)),
      sanitize: host.htmlSanitize,
    };
    void mountLiveMirror(options).then((dispose) => {
      if (token === mountToken) mounting = false;
      if (cancelled || token !== mountToken) {
        dispose();
        return;
      }
      disposeMirror = dispose;
      const editor = liveBody.querySelector<HTMLElement>(".cm-content");
      if (editor && body.contains(document.activeElement) && !liveBody.contains(document.activeElement)) {
        editor.focus();
      }
    }).catch((error: unknown) => {
      if (token === mountToken) mounting = false;
      if (cancelled || token !== mountToken) return;
      liveBody.replaceChildren();
      liveBody.hidden = true;
      staticBody.hidden = false;
      setLiveError(`Live card could not be loaded: ${errorText(error)}`);
    });
  };

  const stopLive = () => {
    mountToken++;
    mounting = false;
    disposeMirror?.();
    disposeMirror = undefined;
    liveBody.replaceChildren();
    liveBody.hidden = true;
    staticBody.hidden = false;
    setLiveError("");
  };

  const load = async (
    path: string | null,
    pathVersion: number | null,
    identityVersion: number | null,
    indexVersion: number | null,
  ) => {
    if (cancelled) return;
    const token = ++loadToken;
    const isCurrentLoad = () => !cancelled
      && token === loadToken
      && (path === null || (state.filePathVersion[path] ?? 0) === pathVersion)
      && (identityVersion === null || state.noteIdentityVersion === identityVersion)
      && (indexVersion === null || state.indexVersion === indexVersion);
    if (!content) setStatus("Loading card…");
    try {
      const resolved = await loadCanvasCard(props.node, (resolvedPath) => {
        if (isCurrentLoad()) props.onResolvedPath(resolvedPath);
      });
      if (!isCurrentLoad()) return;
      if (!resolved) {
        lookupPath = targetPath();
        lookupPathVersion = lookupPath ? state.filePathVersion[lookupPath] ?? 0 : null;
        lookupIdentityVersion = state.noteIdentityVersion;
        lookupIndexVersion = props.node.canonical_id ? state.indexVersion : null;
        if (content) {
          stopLive();
          disposeViews?.();
          disposeViews = undefined;
          content = null;
          staticBody.replaceChildren();
          staticMarkup = null;
          staticPath = null;
          setAvailable(false);
        }
        setStatus("The source note or block is unavailable.");
        return;
      }
      const sameTarget = content !== null && sameCanvasTarget(
        content,
        resolved,
        Boolean(props.node.canonical_id && !props.node.subpath)
          || Boolean(inAppRenameChain && inAppRenameChain.from === content.path && inAppRenameChain.to === resolved.path),
      );
      lookupPath = resolved.path;
      lookupPathVersion = state.filePathVersion[resolved.path] ?? 0;
      lookupIdentityVersion = null;
      lookupIndexVersion = null;
      if (!sameTarget && content) stopLive();
      content = resolved;
      if (inAppRenameChain?.to === resolved.path) {
        inAppRenameChain = { from: resolved.path, to: resolved.path };
      }
      renderStatic(resolved, !sameTarget);
      setStatus("");
      batch(() => {
        setTargetPath(resolved.path);
        setAvailable(true);
      });
      if (!sameTarget && hasFocus()) startLive();
    } catch (error: unknown) {
      if (!cancelled && token === loadToken) setStatus(`Card could not be loaded: ${errorText(error)}`);
    }
  };

  createEffect(() => {
    const path = targetPath();
    const pathVersion = path ? state.filePathVersion[path] ?? 0 : null;
    const latestRename = state.lastFileRename;
    let identityPathChanged = false;
    if (observedIdentityVersion !== state.noteIdentityVersion) {
      observedIdentityVersion = state.noteIdentityVersion;
      if (latestRename?.inApp && latestRename.from === inAppRenameChain?.to) {
        inAppRenameChain.to = latestRename.to;
        identityPathChanged = true;
      } else if (latestRename?.inApp && latestRename.from === content?.path) {
        inAppRenameChain = { from: latestRename.from, to: latestRename.to };
        identityPathChanged = true;
      } else if (latestRename && (
        latestRename.from === content?.path || latestRename.from === inAppRenameChain?.to
      )) {
        inAppRenameChain = null;
        identityPathChanged = true;
      }
    }
    const unresolvedIdentity = !available() && Boolean(props.node.canonical_id);
    const identityVersion = unresolvedIdentity ? state.noteIdentityVersion : null;
    const indexVersion = unresolvedIdentity ? state.indexVersion : null;
    if (
      path === lookupPath && pathVersion === lookupPathVersion
      && identityVersion === lookupIdentityVersion && indexVersion === lookupIndexVersion
      && !identityPathChanged
    ) return;
    lookupPath = path;
    lookupPathVersion = pathVersion;
    lookupIdentityVersion = identityVersion;
    lookupIndexVersion = indexVersion;
    void load(path, pathVersion, identityVersion, indexVersion);
  });

  onCleanup(() => {
    cancelled = true;
    loadToken++;
    stopLive();
    disposeViews?.();
  });

  return (
    <div
      class="spatial-canvas-card-body spatial-canvas-card-session"
      ref={body}
      tabIndex={0}
      onFocusIn={startLive}
      onFocusOut={(event) => {
        const next = event.relatedTarget;
        if (!(next instanceof Node) || !body.contains(next)) stopLive();
      }}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        const focusable = event.target instanceof Element
          ? event.target.closest("a, button, input, select, textarea, [tabindex]")
          : null;
        if (focusable && focusable !== body) return;
        body.focus();
        startLive();
      }}
    >
      <Show when={!available()}>
        <p class="spatial-canvas-message" role="status">{status()}</p>
      </Show>
      <div class="cm-lp-embed-static" ref={staticBody} hidden />
      <div class="cm-lp-embed-live" ref={liveBody} hidden />
      <Show when={liveError()}>
        {(message) => <p class="spatial-canvas-message" role="status">{message()}</p>}
      </Show>
    </div>
  );
}

function sameCanvasTarget(left: EmbedContent, right: EmbedContent, sameCanonicalNote: boolean): boolean {
  if (left.path !== right.path && !sameCanonicalNote) return false;
  if (left.blockId !== null || right.blockId !== null) return left.blockId === right.blockId;
  return left.anchor === right.anchor && left.headingPath === right.headingPath;
}

async function loadCanvasCard(node: CanvasNode, onResolvedPath: (path: string) => void): Promise<EmbedContent | null> {
  if (node.subpath) {
    const path = node.canonical_id
      ? await host.blockIdentityPath(node.canonical_id).catch(() => null)
      : node.file ?? null;
    if (!path) return null;
    onResolvedPath(path);
    const subpath = node.subpath.startsWith("#") ? node.subpath : `#${node.subpath}`;
    const hasCanonicalSection = Boolean(node.canonical_id && !subpath.startsWith("#^"));
    const fragment = node.canonical_id ? `#^${node.canonical_id}` : subpath;
    return toEmbedContent(
      await host.embedLoad(`${path}${fragment}`, path),
      node.canonical_id,
      hasCanonicalSection ? subpath.slice(1) : undefined,
    );
  }
  const path = node.canonical_id
    ? await host.noteIdentityPath(node.canonical_id).catch(() => null)
    : node.file ?? null;
  if (path) onResolvedPath(path);
  return path ? toEmbedContent(await host.embedLoad(path, path)) : null;
}

function toEmbedContent(loaded: EmbedLoad | null, canonicalId?: string, sectionPathFallback?: string): EmbedContent | null {
  if (!loaded || loaded.target.fragment_missing || (loaded.slice && loaded.slice.ambiguous)) return null;
  if (loaded.slice && !loaded.slice.block_id && !loaded.slice.anchor && !loaded.slice.heading_path) return null;
  return {
    path: loaded.target.path,
    html: loaded.note?.html ?? null,
    line: loaded.slice?.line ?? loaded.target.line,
    blockId: loaded.slice?.block_id ?? canonicalId ?? null,
    anchor: sectionPathFallback !== undefined ? null : loaded.slice?.anchor ?? null,
    headingPath: sectionPathFallback ?? loaded.slice?.heading_path ?? null,
    ordinal: loaded.slice?.ordinal ?? null,
    ambiguous: loaded.slice?.ambiguous ?? false,
    fragmentMissing: loaded.target.fragment_missing,
  };
}
