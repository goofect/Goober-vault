import { batch, createEffect, createMemo, createSignal, For, Match, onCleanup, onMount, Show, Switch } from "solid-js";
import { errorText, host, type CanvasNode, type EmbedLoad, type GraphCanvas, type SavedViewSpec } from "../../host";
import { followLink, state } from "../../state/vault";
import type { EmbedContent } from "../editor";
import { mountLiveMirror } from "../editor/mirror";
import type { MirrorOptions } from "../editor/mirror";
import { drawStaticViewBlocks, showSection, STATIC_VIEW_ROWS } from "../editor/livePreview";
import { mountStaticViewBlock } from "../editor/viewBlocks";
import { CANVAS_CARD_SCOPE_ID } from "../theme/scope";
import "./canvas.css";
import { CANVAS_CARD_OVERSCAN, canvasWorldBounds, effectiveCanvasNodes, visibleCanvasNodes } from "./viewport";

// GraphCanvas is serialized flat beside SavedViewSpec's declared fields.
type CanvasView = SavedViewSpec & GraphCanvas;

type PanelState =
  | { status: "loading" }
  | { status: "message"; message: string }
  | { status: "ready"; view: CanvasView };

export function CanvasPanel(props: { viewId: string; vaultKey: string; vaultRoot: string }) {
  const [panel, setPanel] = createSignal<PanelState>({ status: "loading" });
  const loadMessage = createMemo(() => {
    const current = panel();
    return current.status === "message" ? current.message : undefined;
  });
  const loadedView = createMemo(() => {
    const current = panel();
    return current.status === "ready" ? current.view : undefined;
  });
  let loadSequence = 0;

  createEffect(() => {
    const viewId = props.viewId;
    const vaultKey = props.vaultKey;
    const sequence = ++loadSequence;
    if (!vaultKey) {
      setPanel({ status: "message", message: "Open a vault to show this canvas." });
      return;
    }
    if (!viewId.trim()) {
      setPanel({ status: "message", message: "This canvas has no saved view ID." });
      return;
    }
    setPanel({ status: "loading" });
    void host.savedViewRead(viewId).then((document) => {
      if (sequence !== loadSequence) return;
      if (document.view.kind !== "graph") {
        setPanel({ status: "message", message: "The saved view is not a spatial canvas." });
        return;
      }
      setPanel({ status: "ready", view: document.view as CanvasView });
    }).catch((error: unknown) => {
      if (sequence === loadSequence) {
        setPanel({ status: "message", message: `Canvas could not be loaded: ${errorText(error)}` });
      }
    });
    onCleanup(() => {
      if (sequence === loadSequence) loadSequence++;
    });
  });

  return (
    <div class="spatial-canvas-panel">
      <Switch>
        <Match when={panel().status === "loading"}>
          <p class="spatial-canvas-message" role="status">Loading canvas…</p>
        </Match>
        <Match when={loadMessage()}>
          {(message) => <p class="spatial-canvas-message" role="status">{message()}</p>}
        </Match>
        <Match when={loadedView()}>
          {(view) => <CanvasViewport view={view()} vaultKey={props.vaultKey} vaultRoot={props.vaultRoot} />}
        </Match>
      </Switch>
    </div>
  );
}

function CanvasViewport(props: { view: CanvasView; vaultKey: string; vaultRoot: string }) {
  let viewportElement!: HTMLDivElement;
  let frame: number | undefined;
  const nodes = createMemo(() => effectiveCanvasNodes(props.view.nodes ?? [], props.view.positions));
  const bounds = createMemo(() => canvasWorldBounds(nodes()));
  const [viewport, setViewport] = createSignal({ left: 0, top: 0, width: 0, height: 0 });
  const visible = createMemo(() => visibleCanvasNodes(nodes(), viewport(), bounds(), CANVAS_CARD_OVERSCAN));
  const viewStates = new Map<string, NonNullable<MirrorOptions["viewState"]>>();
  const viewStateFor = (nodeId: string) => {
    let viewState = viewStates.get(nodeId);
    if (!viewState) {
      viewState = {};
      viewStates.set(nodeId, viewState);
    }
    return viewState;
  };
  const hasViewport = () => viewport().width > 0 && viewport().height > 0;

  const measure = () => {
    if (!viewportElement) return;
    setViewport({
      left: viewportElement.scrollLeft,
      top: viewportElement.scrollTop,
      width: viewportElement.clientWidth,
      height: viewportElement.clientHeight,
    });
  };
  const scheduleMeasure = () => {
    if (frame !== undefined) return;
    if (typeof requestAnimationFrame === "undefined") {
      measure();
      return;
    }
    frame = requestAnimationFrame(() => {
      frame = undefined;
      measure();
    });
  };

  onMount(() => {
    measure();
    if (typeof ResizeObserver !== "undefined") {
      const observer = new ResizeObserver(scheduleMeasure);
      observer.observe(viewportElement);
      onCleanup(() => observer.disconnect());
    } else {
      window.addEventListener("resize", scheduleMeasure);
      onCleanup(() => window.removeEventListener("resize", scheduleMeasure));
    }
    onCleanup(() => {
      if (frame !== undefined && typeof cancelAnimationFrame !== "undefined") cancelAnimationFrame(frame);
    });
  });

  return (
    <div
      class="spatial-canvas-viewport"
      ref={viewportElement}
      role="region"
      aria-label={props.view.name}
      tabIndex={0}
      onScroll={scheduleMeasure}
    >
      <Show when={hasViewport()} fallback={<p class="spatial-canvas-message" role="status">Canvas viewport is unavailable.</p>}>
        <Show when={nodes().length > 0} fallback={<p class="spatial-canvas-message" role="status">This canvas has no cards.</p>}>
          <div class="spatial-canvas-world" style={{ width: `${bounds().width}px`, height: `${bounds().height}px` }}>
            <For each={visible()}>
              {(node) => (
                <CanvasCard
                  node={node}
                  left={bounds().left}
                  top={bounds().top}
                  viewState={viewStateFor(node.id)}
                  vaultKey={props.vaultKey}
                  vaultRoot={props.vaultRoot}
                />
              )}
            </For>
          </div>
        </Show>
      </Show>
    </div>
  );
}

function CanvasCard(props: {
  node: CanvasNode;
  left: number;
  top: number;
  viewState: NonNullable<MirrorOptions["viewState"]>;
  vaultKey: string;
  vaultRoot: string;
}) {
  const label = () => props.node.label || props.node.file || props.node.id;
  return (
    <article
      class="spatial-canvas-card"
      data-scope-id={CANVAS_CARD_SCOPE_ID}
      data-canvas-node-id={props.node.id}
      data-canonical-id={props.node.canonical_id}
      aria-label={label()}
      title={label()}
      style={{
        left: `${props.node.x - props.left}px`,
        top: `${props.node.y - props.top}px`,
        width: `${props.node.width}px`,
        height: `${props.node.height}px`,
      }}
    >
      <header class="spatial-canvas-card-title">{label()}</header>
      <Switch>
        <Match when={props.node.type === "file"}>
          <CanvasFileCard node={props.node} viewState={props.viewState} vaultKey={props.vaultKey} vaultRoot={props.vaultRoot} />
        </Match>
        <Match when={props.node.type === "text"}>
          <pre class="spatial-canvas-card-body spatial-canvas-card-text">{props.node.text ?? ""}</pre>
        </Match>
        <Match when={props.node.type === "link"}>
          <p class="spatial-canvas-card-body spatial-canvas-card-text">{props.node.label ?? props.node.url ?? ""}</p>
        </Match>
        <Match when={props.node.type === "group"}>
          <p class="spatial-canvas-card-body spatial-canvas-card-text">{props.node.label ?? ""}</p>
        </Match>
      </Switch>
    </article>
  );
}

function CanvasFileCard(props: { node: CanvasNode; viewState: NonNullable<MirrorOptions["viewState"]>; vaultKey: string; vaultRoot: string }) {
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
        disposeViews = drawStaticViewBlocks(staticBody, resolved.path, mountStaticViewBlock, STATIC_VIEW_ROWS);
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
    if (!content) setStatus("Loading card…");
    try {
      const resolved = await loadCanvasCard(props.node);
      if (
        cancelled
        || token !== loadToken
        || (path !== null && (state.filePathVersion[path] ?? 0) !== pathVersion)
        || (identityVersion !== null && state.noteIdentityVersion !== identityVersion)
        || (indexVersion !== null && state.indexVersion !== indexVersion)
      ) return;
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

async function loadCanvasCard(node: CanvasNode): Promise<EmbedContent | null> {
  if (node.subpath) {
    const path = node.canonical_id
      ? await host.blockIdentityPath(node.canonical_id).catch(() => null)
      : node.file ?? null;
    if (!path) return null;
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
