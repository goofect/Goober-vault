import { batch, createEffect, createMemo, createSignal, For, Match, on, onCleanup, onMount, Show, Switch } from "solid-js";
import { canvasApi } from "../../host/api/canvas";
import { errorText, host, type CanvasCardAdd, type CanvasNode, type EmbedLoad, type GraphCanvas, type PropertyTarget, type QueryRow, type RuleStyleTokens, type SavedViewEdge, type SavedViewResult, type SavedViewSpec, type SavedViewWriteBack } from "../../host";
import { followLink, state } from "../../state/vault";
import type { EmbedContent } from "../editor";
import { editorSessionFor } from "../editor/registry";
import { mountLiveMirror } from "../editor/mirror";
import type { MirrorOptions } from "../editor/mirror";
import { drawStaticViewBlocks, showSection } from "../editor/livePreview";
import { mountStaticViewBlock } from "../editor/viewBlocks";
import { safeRuleStyleTags } from "../rules";
import { CanvasStyleTable, type CanvasStyle } from "../rules/canvasStyle";
import { CANVAS_CARD_SCOPE_ID } from "../theme/scope";
import { CanvasGraphics, type CanvasRendererMode } from "./CanvasGraphics";
import "./canvas.css";
import {
  CANVAS_CARD_OVERSCAN,
  CANVAS_MOVE_STEP,
  CANVAS_ZOOM_MAX,
  CANVAS_ZOOM_MIN,
  canvasWorldBounds,
  unionCanvasBounds,
  type CanvasWorldBounds,
  clampCanvasZoom,
  effectiveCanvasNodes,
  fitCanvasZoom,
  moveCanvasNode,
  nextCanvasZoom,
  normalizeCanvasPath,
  visibleCanvasEdges,
  visibleCanvasNodes,
  zoomedScroll,
} from "./viewport";

// GraphCanvas is serialized flat beside SavedViewSpec's declared fields.
type CanvasView = SavedViewSpec & GraphCanvas;

type CanvasNodeStyleRows = {
  byEntityId: Map<string, RuleStyleTokens>;
  byNotePath: Map<string, RuleStyleTokens>;
};

const EMPTY_CANVAS_NODE_STYLES: CanvasNodeStyleRows = {
  byEntityId: new Map(),
  byNotePath: new Map(),
};

type PanelState =
  | { status: "loading" }
  | { status: "message"; message: string }
  | { status: "ready"; view: CanvasView; hash: string };

export function CanvasPanel(props: { viewId: string; vaultKey: string; vaultRoot: string }) {
  const [panel, setPanel] = createSignal<PanelState>({ status: "loading" });
  const loadMessage = createMemo(() => {
    const current = panel();
    return current.status === "message" ? current.message : undefined;
  });
  const loadedView = createMemo(() => {
    const current = panel();
    return current.status === "ready" ? current : undefined;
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
      setPanel({ status: "ready", view: document.view as CanvasView, hash: document.hash });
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
          {(loaded) => <CanvasViewport view={loaded().view} hash={loaded().hash} vaultKey={props.vaultKey} vaultRoot={props.vaultRoot} />}
        </Match>
      </Switch>
    </div>
  );
}

function CanvasViewport(props: { view: CanvasView; hash: string; vaultKey: string; vaultRoot: string }) {
  let viewportElement!: HTMLDivElement;
  let sizerElement: HTMLDivElement | undefined;
  // The canvas as last read or saved; card moves update it before the save returns.
  const [canvasView, setCanvasView] = createSignal<CanvasView>(props.view);
  let viewHash = props.hash;
  createEffect(on(() => [props.view, props.hash] as const, ([view, hash]) => {
    setCanvasView(view);
    viewHash = hash;
  }, { defer: true }));
  const [zoom, setZoom] = createSignal(1);
  const [drag, setDrag] = createSignal<{ nodeId: string; pointerId: number; startX: number; startY: number; dx: number; dy: number } | null>(null);
  const [moveStatus, setMoveStatus] = createSignal<string | null>(null);
  let pointerPreviewLine: SVGLineElement | undefined;
  let frame: number | undefined;
  let edgeRequest = 0;
  let canvasStyleTable: CanvasStyleTable | null = null;
  const [canvasStyleTableReady, setCanvasStyleTableReady] = createSignal(false);
  const [themeRevision, setThemeRevision] = createSignal(0);
  const [renamedPaths, setRenamedPaths] = createSignal<Record<string, string>>({});
  createEffect(on(() => props.vaultKey, () => setRenamedPaths({}), { defer: true }));
  createEffect(on(() => state.lastFileRename, (rename) => {
    if (!rename) return;
    setRenamedPaths((current) => {
      let next: Record<string, string> | undefined;
      for (const node of canvasView().nodes ?? []) {
        if (node.type !== "file" || !node.file) continue;
        const currentPath = current[node.id] ?? node.file;
        if (normalizeCanvasPath(currentPath) !== normalizeCanvasPath(rename.from)) continue;
        next ??= { ...current };
        next[node.id] = rename.to;
      }
      return next ?? current;
    });
  }, { defer: true }));
  const nodes = createMemo(() => {
    const paths = renamedPaths();
    return effectiveCanvasNodes(canvasView().nodes ?? [], canvasView().positions).map((node) => {
      const file = paths[node.id];
      return file ? { ...node, file } : node;
    });
  });
  // The world as far as it has reached since this canvas opened, or since the last Fit.
  const [fits, setFits] = createSignal(0);
  let reached: { key: string; bounds: CanvasWorldBounds } | undefined;
  const bounds = createMemo(() => {
    const key = `${fits()} ${canvasView().id}`;
    const tight = canvasWorldBounds(nodes());
    const next = reached?.key === key ? unionCanvasBounds(reached.bounds, tight) : tight;
    reached = nodes().length > 0 ? { key, bounds: next } : undefined;
    return reached ? next : tight;
  });
  const [viewport, setViewport] = createSignal({ left: 0, top: 0, width: 0, height: 0 });
  const [rendererMode, setRendererMode] = createSignal<CanvasRendererMode>("dom");
  const visible = createMemo(() => visibleCanvasNodes(nodes(), viewport(), bounds(), CANVAS_CARD_OVERSCAN));
  // A card's element lives as long as what it shows: a new path or identity makes a new
  // card, as before, but a new position does not.
  const cardKey = (node: CanvasNode) => [node.id, node.type, node.file ?? "", node.subpath ?? "", node.canonical_id ?? ""].join("\u0000");
  const nodeByKey = createMemo(() => new Map(nodes().map((node) => [cardKey(node), node])));
  const visibleKeys = createMemo(() => visible().map(cardKey), undefined, {
    equals: (previous, next) => previous.length === next.length && previous.every((key, index) => key === next[index]),
  });
  const [projectedEdges, setProjectedEdges] = createSignal<SavedViewEdge[]>([]);
  const [nodeRuleStyles, setNodeRuleStyles] = createSignal<CanvasNodeStyleRows>(EMPTY_CANVAS_NODE_STYLES);
  const [edgeError, setEdgeError] = createSignal<string | null>(null);
  const [connectingFrom, setConnectingFrom] = createSignal<CanvasNode | null>(null);
  const [pointerConnection, setPointerConnection] = createSignal<{ source: CanvasNode; pointerId: number } | null>(null);
  const [predicatePrompt, setPredicatePrompt] = createSignal<{
    source: CanvasNode;
    target: CanvasNode;
    predicates: string[];
    selected: string;
  } | null>(null);
  const [connectStatus, setConnectStatus] = createSignal<string | null>(null);
  const [writingConnection, setWritingConnection] = createSignal(false);
  const positionedEdges = createMemo(() => visibleCanvasEdges(
    projectedEdges(),
    nodes(),
    viewport(),
    bounds(),
    CANVAS_CARD_OVERSCAN,
  ));
  const tokensForNode = (node: CanvasNode, resolvedPath: string | null): RuleStyleTokens | undefined => {
    const styles = nodeRuleStyles();
    return (node.canonical_id ? styles.byEntityId.get(node.canonical_id) : undefined)
      ?? (resolvedPath ? styles.byNotePath.get(normalizeCanvasPath(resolvedPath)) : undefined);
  };
  const styleForNode = (node: CanvasNode, resolvedPath: string | null): CanvasStyle => {
    if (!canvasStyleTableReady()) return {};
    themeRevision();
    const tokens = tokensForNode(node, resolvedPath);
    if (!tokens || !canvasStyleTable) return {};
    try {
      return canvasStyleTable.styleFor("node", tokens);
    } catch {
      return {};
    }
  };
  const styleTagsForNode = (node: CanvasNode, resolvedPath: string | null): string | undefined =>
    safeRuleStyleTags(tokensForNode(node, resolvedPath)?.style_tag);
  const connectPredicates = () => {
    const action = props.view.on_connect;
    if (!action) return [];
    return action.predicate ? [action.predicate] : action.prompt_predicates;
  };
  const canConnect = (node: CanvasNode) => node.type === "file" && Boolean(node.canonical_id) && connectPredicates().length > 0;
  const sourceSessionNeedsSave = (path: string) => {
    const session = editorSessionFor(props.vaultKey, path);
    if (!session || session.status().kind === "clean") return false;
    setConnectStatus(`Save ${path} first before connecting cards.`);
    return true;
  };
  const feedback = () => {
    const source = connectingFrom();
    return [
      edgeError(),
      moveStatus(),
      connectStatus(),
      source
        ? `Connecting from ${canvasNodeLabel(source)}. Drag to another card or choose its Connect to action. Press Escape to cancel.`
        : null,
    ].filter(Boolean).join(" ");
  };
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

  // The viewport is kept in world units, so culling, edges and the minimap ignore zoom.
  const measure = () => {
    if (!viewportElement) return;
    const scale = zoom();
    setViewport({
      left: viewportElement.scrollLeft / scale,
      top: viewportElement.scrollTop / scale,
      width: viewportElement.clientWidth / scale,
      height: viewportElement.clientHeight / scale,
    });
  };

  /** Zooms around a point given in pixels from the viewport's top-left corner, keeping the
   *  world point under it in place. Without a point, the viewport's centre stays. */
  const zoomTo = (next: number, anchor?: { x: number; y: number }) => {
    if (!viewportElement) return;
    const previous = zoom();
    const target = clampCanvasZoom(next);
    if (target === previous) return;
    const point = anchor ?? { x: viewportElement.clientWidth / 2, y: viewportElement.clientHeight / 2 };
    const left = zoomedScroll(viewportElement.scrollLeft, point.x, previous, target);
    const top = zoomedScroll(viewportElement.scrollTop, point.y, previous, target);
    setZoom(target);
    viewportElement.scrollLeft = left;
    viewportElement.scrollTop = top;
    measure();
  };
  const zoomBy = (direction: 1 | -1) => zoomTo(nextCanvasZoom(zoom(), direction));
  const zoomToFit = () => {
    if (!viewportElement) return;
    setFits((count) => count + 1);
    sizerElement?.style.removeProperty("min-width");
    sizerElement?.style.removeProperty("min-height");
    const fitted = fitCanvasZoom(bounds(), viewportElement.clientWidth, viewportElement.clientHeight);
    setZoom(fitted);
    viewportElement.scrollLeft = 0;
    viewportElement.scrollTop = 0;
    measure();
  };
  const onWheel = (event: WheelEvent) => {
    // Pinch on a trackpad arrives as a wheel event with ctrlKey set.
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    const rect = viewportElement.getBoundingClientRect();
    const delta = event.deltaMode === 1 ? event.deltaY * 16 : event.deltaY;
    zoomTo(zoom() * Math.exp(-delta / 300), { x: event.clientX - rect.left, y: event.clientY - rect.top });
  };

  // A card moved past the top or left edge moves the world's origin; scroll by the same amount so the
  // cards that did not move stay where they are on screen.
  createEffect(on(bounds, (next, previous) => {
    // Nothing to compensate on the first run, or when the cards have only just been read.
    if (!previous || (previous.width === 0 && previous.height === 0) || !viewportElement) return;
    const dx = previous.left - next.left;
    const dy = previous.top - next.top;
    if (dx === 0 && dy === 0) return;
    const left = viewportElement.scrollLeft + dx * zoom();
    const top = viewportElement.scrollTop + dy * zoom();
    // Cards that all fit leave nothing to scroll, and the browser would ignore the scroll: make room first.
    if (sizerElement) {
      if (dx > 0) sizerElement.style.minWidth = `${left + viewportElement.clientWidth}px`;
      if (dy > 0) sizerElement.style.minHeight = `${top + viewportElement.clientHeight}px`;
    }
    viewportElement.scrollLeft = left;
    viewportElement.scrollTop = top;
    measure();
  }));

  const pendingMoves = new Map<string, { x: number; y: number }>();
  let moveTimer: ReturnType<typeof setTimeout> | undefined;
  let savingMoves = false;
  let moveDisposed = false;
  const reloadAfterFailedMove = async (message: string) => {
    pendingMoves.clear();
    setMoveStatus(message);
    try {
      const document = await host.savedViewRead(props.view.id);
      if (moveDisposed) return;
      setCanvasView(document.view as CanvasView);
      viewHash = document.hash;
    } catch (error: unknown) {
      if (!moveDisposed) setMoveStatus(`${message} The canvas could not be read again: ${errorText(error)}`);
    }
  };
  const flushMoves = async () => {
    if (moveTimer !== undefined) clearTimeout(moveTimer);
    moveTimer = undefined;
    if (savingMoves || pendingMoves.size === 0) return;
    savingMoves = true;
    const moves = Array.from(pendingMoves, ([node_id, position]) => ({ node_id, ...position }));
    pendingMoves.clear();
    try {
      const saved = await canvasApi.canvasCardsMove({ view_id: props.view.id, expected_hash: viewHash, moves });
      viewHash = saved.hash;
      // Moves made while this save ran stay on screen and are saved next.
      let view = saved.view as CanvasView;
      for (const [nodeId, position] of pendingMoves) view = moveCanvasNode(view, nodeId, position.x, position.y);
      if (!moveDisposed) {
        setCanvasView(view);
        setMoveStatus(null);
      }
    } catch (error: unknown) {
      if (moveDisposed) return;
      const stale = typeof error === "object" && error !== null && (error as { code?: unknown }).code === "stale_plan";
      await reloadAfterFailedMove(stale
        ? "The canvas changed on disk, so the move was not saved. It now shows the saved file."
        : `The card could not be moved: ${errorText(error)}`);
    } finally {
      savingMoves = false;
    }
    if (pendingMoves.size > 0) void flushMoves();
  };
  /** Shows a card at its new place now and saves it after a short pause, so a run of arrow
   *  key presses is one write. */
  const moveCard = (node: CanvasNode, x: number, y: number, immediately: boolean) => {
    const roundedX = Math.round(x);
    const roundedY = Math.round(y);
    if (roundedX === node.x && roundedY === node.y) return;
    setCanvasView((view) => moveCanvasNode(view, node.id, roundedX, roundedY));
    pendingMoves.set(node.id, { x: roundedX, y: roundedY });
    if (moveTimer !== undefined) clearTimeout(moveTimer);
    if (immediately) void flushMoves();
    else moveTimer = setTimeout(() => void flushMoves(), 400);
  };
  const beginCardDrag = (node: CanvasNode, event: PointerEvent) => {
    if (event.button !== 0 || drag()) return;
    event.preventDefault();
    setMoveStatus(null);
    setDrag({ nodeId: node.id, pointerId: event.pointerId, startX: event.clientX, startY: event.clientY, dx: 0, dy: 0 });
  };
  const updateCardDrag = (event: PointerEvent) => {
    const active = drag();
    if (!active || active.pointerId !== event.pointerId) return;
    setDrag({ ...active, dx: (event.clientX - active.startX) / zoom(), dy: (event.clientY - active.startY) / zoom() });
  };
  const finishCardDrag = (event: PointerEvent, cancelled: boolean) => {
    const active = drag();
    if (!active || active.pointerId !== event.pointerId) return;
    setDrag(null);
    const node = nodes().find((candidate) => candidate.id === active.nodeId);
    if (cancelled || !node) return;
    moveCard(node, node.x + (event.clientX - active.startX) / zoom(), node.y + (event.clientY - active.startY) / zoom(), true);
  };
  const [textDraft, setTextDraft] = createSignal<string | null>(null);
  const [editing, setEditing] = createSignal(false);
  /** Where a new card goes: centred in the view, or at the origin on an empty canvas. */
  const newCardPlace = (width: number, height: number) => {
    if (nodes().length === 0) return { x: 0, y: 0 };
    const view = viewport();
    return {
      x: Math.round(bounds().left + view.left + view.width / 2 - width / 2),
      y: Math.round(bounds().top + view.top + view.height / 2 - height / 2),
    };
  };
  /** Adds or removes cards after any waiting move is saved, so both use the same hash. */
  const editCards = async (request: { add?: CanvasCardAdd[]; remove?: string[] }, done: string) => {
    if (editing()) return false;
    setEditing(true);
    try {
      await flushMoves();
      const saved = await canvasApi.canvasCardsEdit({ view_id: props.view.id, expected_hash: viewHash, add: request.add ?? [], remove: request.remove ?? [] });
      viewHash = saved.hash;
      if (!moveDisposed) {
        setCanvasView(saved.view as CanvasView);
        setMoveStatus(done);
      }
      return true;
    } catch (error: unknown) {
      if (moveDisposed) return false;
      const stale = typeof error === "object" && error !== null && (error as { code?: unknown }).code === "stale_plan";
      await reloadAfterFailedMove(stale
        ? "The canvas changed on disk, so the change was not saved. It now shows the saved file."
        : `The canvas could not be changed: ${errorText(error)}`);
      return false;
    } finally {
      setEditing(false);
    }
  };
  const addCurrentNote = () => {
    const path = state.current;
    if (!path) return;
    void editCards({ add: [{ kind: "note", path, ...newCardPlace(400, 400) }] }, `Added ${path} to the canvas.`);
  };
  const addTextCard = async () => {
    const text = textDraft()?.trim();
    if (!text) return;
    if (await editCards({ add: [{ kind: "text", text, ...newCardPlace(260, 120) }] }, "Added a text card.")) setTextDraft(null);
  };
  const removeCard = async (node: CanvasNode) => {
    const question = node.type === "text"
      ? "Remove this text card? Its text is deleted with it."
      : `Remove ${canvasNodeLabel(node)} from this canvas? The note stays in the vault.`;
    if (!await host.askYesNo(question, "Remove card?")) return;
    await editCards({ remove: [node.id] }, `Removed ${canvasNodeLabel(node)} from the canvas.`);
  };
  const exportCanvas = async () => {
    if (editing()) return;
    setEditing(true);
    try {
      await flushMoves();
      const path = await canvasApi.canvasExport(props.view.id);
      if (!moveDisposed) setMoveStatus(`Exported to ${path}.`);
    } catch (error: unknown) {
      if (!moveDisposed) setMoveStatus(`The canvas could not be exported: ${errorText(error)}`);
    } finally {
      setEditing(false);
    }
  };

  const moveCardByKey = (node: CanvasNode, event: KeyboardEvent) => {
    const step = event.shiftKey ? CANVAS_MOVE_STEP * 4 : CANVAS_MOVE_STEP;
    const offsets: Record<string, [number, number]> = {
      ArrowLeft: [-step, 0],
      ArrowRight: [step, 0],
      ArrowUp: [0, -step],
      ArrowDown: [0, step],
    };
    const offset = offsets[event.key];
    if (!offset) return;
    event.preventDefault();
    event.stopPropagation();
    moveCard(node, node.x + offset[0], node.y + offset[1], false);
    // The view follows a card moved past its top or left edge.
    const left = (node.x + offset[0] - bounds().left) * zoom();
    const top = (node.y + offset[1] - bounds().top) * zoom();
    if (left < viewportElement.scrollLeft) viewportElement.scrollLeft = left;
    if (top < viewportElement.scrollTop) viewportElement.scrollTop = top;
    measure();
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

  // The notes the view's source matches, offered to a canvas that has no cards yet.
  const [matched, setMatched] = createSignal<string[]>([]);
  const addMatched = () => {
    // shortcut: the first 50 in a four-wide grid; page or lay out properly when views need more.
    const add = matched().slice(0, 50).map((path, index) => (
      { kind: "note" as const, path, x: (index % 4) * 440, y: Math.floor(index / 4) * 440 }
    ));
    void editCards({ add }, `Added ${add.length} of ${matched().length} matching notes.`);
  };

  const refreshEdges = async () => {
    const sequence = ++edgeRequest;
    setEdgeError(null);
    let firstResult: SavedViewResult | null = null;
    try {
      const rows: QueryRow[] = [];
      const seenCursors = new Set<string>();
      let cursor: string | null = null;
      while (true) {
        const result = await host.savedViewRun({
          id: props.view.id,
          focused_note: null,
          cursor,
          page_size: 1000,
        });
        if (sequence !== edgeRequest) return;
        firstResult ??= result;
        rows.push(...(result.page?.rows ?? []));
        const nextCursor = result.page?.next_cursor ?? null;
        if (!nextCursor) break;
        if (nextCursor === cursor || seenCursors.has(nextCursor)) {
          throw new Error("The saved view did not advance to its next page.");
        }
        seenCursors.add(nextCursor);
        cursor = nextCursor;
      }
      if (sequence === edgeRequest && firstResult) {
        setProjectedEdges(firstResult.edges);
        setNodeRuleStyles(canvasNodeStyleRows(rows));
        setMatched([...new Set(rows.map((row) => row.note))]);
      }
    } catch (error: unknown) {
      if (sequence === edgeRequest) {
        setNodeRuleStyles(EMPTY_CANVAS_NODE_STYLES);
        if (firstResult) {
          setProjectedEdges(firstResult.edges);
          setEdgeError(`Canvas styles could not be loaded: ${errorText(error)}`);
        } else {
          setProjectedEdges([]);
          setEdgeError(`Canvas connections could not be loaded: ${errorText(error)}`);
        }
      }
    }
  };

  createEffect(on(() => state.indexVersion, () => { void refreshEdges(); }));

  const writeConnection = async (source: CanvasNode, target: CanvasNode, predicate: string) => {
    if (writingConnection()) return;
    setWritingConnection(true);
    setConnectStatus(null);
    try {
      const sourceLocation = await connectionLocation(source);
      const targetLocation = await connectionLocation(target);
      if (!sourceLocation || !targetLocation) {
        throw new Error("A selected card no longer resolves to its canonical note or block.");
      }
      const note = await host.noteRead(sourceLocation.path);
      let request: Extract<SavedViewWriteBack, { action: "connect" }> = {
        action: "connect",
        view_id: props.view.id,
        source_path: sourceLocation.path,
        target_path: targetLocation.path,
        base: note.revision,
        target: sourceLocation.target,
        predicate,
        replace_of: null,
        replace_app_revision: null,
      };
      if (sourceSessionNeedsSave(sourceLocation.path)) return;
      let outcome = await host.savedViewWriteBack(request);
      while (outcome.outcome === "domain_range_confirmation_required" || outcome.outcome === "confirmation_required") {
        if (outcome.outcome === "domain_range_confirmation_required") {
          const failedSides = outcome.failed_sides.map((side) => side === "domain"
            ? "the source note is outside the declared domain"
            : "the target note is outside the declared range");
          const confirmed = await host.askYesNo(
            `${failedSides.join(" and ")} for ${predicate}. Connect anyway?`,
            "Confirm connection?",
          );
          if (!confirmed) {
            setConnectStatus("Connection cancelled.");
            return;
          }
          request = { ...request, confirmed_domain_range: outcome.failed_sides };
        } else {
          const value = describeExistingValue(outcome.existing);
          const confirmed = await host.askYesNo(
            `The current value for ${predicate} is ${value}. Replace it with a link to ${canvasNodeLabel(target)}?`,
            "Replace existing value?",
          );
          if (!confirmed) {
            setConnectStatus("Connection cancelled.");
            return;
          }
          request = {
            ...request,
            replace_of: outcome.existing,
            replace_app_revision: outcome.app_revision,
          };
        }
        if (sourceSessionNeedsSave(sourceLocation.path)) return;
        outcome = await host.savedViewWriteBack(request);
      }
      if (outcome.outcome === "conflict") {
        setConnectStatus(outcome.reason
          ? `Connection was not saved: ${outcome.reason}`
          : "Connection was not saved because the source note changed. Try again from the current view.");
        return;
      }
      setConnectStatus("Connection saved.");
      await refreshEdges();
    } catch (error: unknown) {
      setConnectStatus(`Connection could not be saved: ${errorText(error)}`);
    } finally {
      setWritingConnection(false);
      setConnectingFrom(null);
      setPredicatePrompt(null);
      setPointerConnection(null);
    }
  };

  const chooseTarget = (source: CanvasNode, target: CanvasNode) => {
    if (!canConnect(source) || !canConnect(target)) {
      setConnectStatus("Connections need file cards with resolved note or block identities.");
      return;
    }
    const predicates = connectPredicates();
    setConnectingFrom(null);
    setConnectStatus(null);
    if (predicates.length === 1) {
      void writeConnection(source, target, predicates[0]!);
    } else if (predicates.length > 1) {
      setPredicatePrompt({ source, target, predicates, selected: predicates[0]! });
    }
  };

  const beginKeyboardConnection = (node: CanvasNode) => {
    if (writingConnection()) return;
    setConnectStatus(null);
    setPredicatePrompt(null);
    setConnectingFrom((current) => current?.id === node.id ? null : node);
  };

  const beginPointerConnection = (node: CanvasNode, event: PointerEvent) => {
    if (event.button !== 0 || !canConnect(node) || writingConnection()) return;
    event.preventDefault();
    setConnectStatus(null);
    setPredicatePrompt(null);
    setConnectingFrom(node);
    setPointerConnection({ source: node, pointerId: event.pointerId });
  };

  const updatePointerPreview = (event: PointerEvent) => {
    const active = pointerConnection();
    if (!active || active.pointerId !== event.pointerId || !pointerPreviewLine || !viewportElement) return;
    const rect = viewportElement.getBoundingClientRect();
    const sourceX = active.source.x - bounds().left + active.source.width / 2;
    const sourceY = active.source.y - bounds().top + active.source.height / 2;
    const targetX = (event.clientX - rect.left + viewportElement.scrollLeft) / zoom();
    const targetY = (event.clientY - rect.top + viewportElement.scrollTop) / zoom();
    pointerPreviewLine.setAttribute("x1", String(sourceX));
    pointerPreviewLine.setAttribute("y1", String(sourceY));
    pointerPreviewLine.setAttribute("x2", String(targetX));
    pointerPreviewLine.setAttribute("y2", String(targetY));
  };

  const finishPointerConnection = (event: PointerEvent) => {
    const active = pointerConnection();
    if (!active || active.pointerId !== event.pointerId) return;
    setPointerConnection(null);
    const pointElement = typeof document.elementFromPoint === "function"
      ? document.elementFromPoint(event.clientX, event.clientY)
      : null;
    const targetElement = pointElement?.closest<HTMLElement>("[data-canvas-node-id]")
      ?? (event.target instanceof Element ? event.target.closest<HTMLElement>("[data-canvas-node-id]") : null);
    const targetId = targetElement?.dataset.canvasNodeId;
    if (!targetId) {
      setConnectingFrom(null);
      setConnectStatus("Connection cancelled.");
      return;
    }
    const target = nodes().find((node) => node.id === targetId);
    if (!target) {
      setConnectingFrom(null);
      setConnectStatus("Connection cancelled.");
      return;
    }
    if (target.id === active.source.id) {
      setConnectingFrom(active.source);
      return;
    }
    chooseTarget(active.source, target);
  };

  const cancelPointerConnection = (event: PointerEvent) => {
    const active = pointerConnection();
    if (!active || active.pointerId !== event.pointerId) return;
    setPointerConnection(null);
    setConnectingFrom(null);
    setConnectStatus("Connection cancelled.");
  };

  onMount(() => {
    measure();
    if (typeof MutationObserver !== "undefined") {
      const observer = new MutationObserver(() => {
        canvasStyleTable?.clear();
        setThemeRevision((revision) => revision + 1);
      });
      observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-active-theme"] });
      onCleanup(() => observer.disconnect());
    }
    window.addEventListener("pointermove", updatePointerPreview);
    window.addEventListener("pointerup", finishPointerConnection);
    window.addEventListener("pointercancel", cancelPointerConnection);
    const dragMove = (event: PointerEvent) => updateCardDrag(event);
    const dragEnd = (event: PointerEvent) => finishCardDrag(event, false);
    const dragCancel = (event: PointerEvent) => finishCardDrag(event, true);
    window.addEventListener("pointermove", dragMove);
    window.addEventListener("pointerup", dragEnd);
    window.addEventListener("pointercancel", dragCancel);
    viewportElement.addEventListener("wheel", onWheel, { passive: false });
    onCleanup(() => {
      window.removeEventListener("pointermove", updatePointerPreview);
      window.removeEventListener("pointerup", finishPointerConnection);
      window.removeEventListener("pointercancel", cancelPointerConnection);
      window.removeEventListener("pointermove", dragMove);
      window.removeEventListener("pointerup", dragEnd);
      window.removeEventListener("pointercancel", dragCancel);
      viewportElement.removeEventListener("wheel", onWheel);
    });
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
  onCleanup(() => {
    edgeRequest++;
    // A move still waiting for its pause is saved now rather than lost.
    moveDisposed = true;
    void flushMoves();
    canvasStyleTable?.clear();
    canvasStyleTable = null;
  });

  return (
    <div
      class="spatial-canvas-stage"
      onKeyDown={(event) => {
        if (event.key !== "Escape" || writingConnection()) return;
        if (!connectingFrom() && !predicatePrompt()) return;
        event.preventDefault();
        event.stopPropagation();
        setConnectingFrom(null);
        setPointerConnection(null);
        setPredicatePrompt(null);
        setConnectStatus("Connection cancelled.");
      }}
    >
      <div
        class="spatial-canvas-viewport"
        ref={(element) => {
          viewportElement = element;
          canvasStyleTable = new CanvasStyleTable(element);
          setCanvasStyleTableReady(true);
        }}
        role="region"
        aria-label={props.view.name}
        tabIndex={0}
        onScroll={scheduleMeasure}
        onKeyDown={(event) => {
          // Only the viewport itself: a card's editor keeps its own keys.
          if (event.target !== event.currentTarget || event.altKey) return;
          if (event.key === "+" || event.key === "=") zoomBy(1);
          else if (event.key === "-" || event.key === "_") zoomBy(-1);
          else if (event.key === "0") zoomTo(1);
          else return;
          event.preventDefault();
        }}
      >
        <Show when={hasViewport()} fallback={<p class="spatial-canvas-message" role="status">Canvas viewport is unavailable.</p>}>
          <Show when={nodes().length > 0} fallback={
            <div class="spatial-canvas-message" role="status">
              <p>This canvas has no cards.</p>
              <Show when={matched().length}>
                <button type="button" class="editor-action" disabled={editing()} onClick={addMatched}>
                  Add matching notes
                </button>
              </Show>
            </div>
          }>
            <div
              ref={sizerElement}
              class="spatial-canvas-sizer"
              style={{ width: `${bounds().width * zoom()}px`, height: `${bounds().height * zoom()}px` }}
            >
            <div
              class="spatial-canvas-world"
              data-edge-renderer={rendererMode()}
              data-zoom={zoom()}
              style={{
                width: `${bounds().width}px`,
                height: `${bounds().height}px`,
                transform: zoom() === 1 ? undefined : `scale(${zoom()})`,
              }}
            >
              <CanvasGraphics
                edges={positionedEdges()}
                nodes={nodes()}
                bounds={bounds()}
                viewport={viewport()}
                zoom={zoom()}
                onRendererMode={setRendererMode}
                onNavigate={(left, top) => {
                  viewportElement.scrollLeft = left * zoom();
                  viewportElement.scrollTop = top * zoom();
                  measure();
                }}
              />
              <Show when={positionedEdges().length > 0 || pointerConnection()}>
                <svg
                  class="spatial-canvas-edges"
                  viewBox={`0 0 ${bounds().width} ${bounds().height}`}
                  style={{ width: `${bounds().width}px`, height: `${bounds().height}px` }}
                  role="group"
                  aria-label="Canvas connections"
                >
                  <defs>
                    <marker id={`spatial-canvas-arrow-${props.view.id}`} markerWidth="4" markerHeight="4" refX="4" refY="2" orient="auto" markerUnits="strokeWidth">
                      <path d="M 0 0 L 4 2 L 0 4 z" />
                    </marker>
                  </defs>
                  <Show when={pointerConnection()}>
                    <line
                      class="spatial-canvas-edge-preview"
                      ref={(element) => { pointerPreviewLine = element; }}
                      marker-end={`url(#spatial-canvas-arrow-${props.view.id})`}
                    />
                  </Show>
                  <For each={positionedEdges()}>
                    {(positioned) => (
                      <g
                        data-canvas-edge-predicate={positioned.edge.predicate}
                        role="img"
                        aria-label={`${positioned.edge.predicate} from ${canvasNodeLabel(positioned.source)} to ${canvasNodeLabel(positioned.target)}`}
                      >
                        <title>{positioned.edge.predicate}</title>
                        <line
                          class="spatial-canvas-edge"
                          x1={positioned.x1}
                          y1={positioned.y1}
                          x2={positioned.x2}
                          y2={positioned.y2}
                          marker-end={`url(#spatial-canvas-arrow-${props.view.id})`}
                        />
                        <text class="spatial-canvas-edge-label" x={positioned.labelX} y={positioned.labelY}>
                          {positioned.edge.predicate}
                        </text>
                      </g>
                    )}
                  </For>
                </svg>
              </Show>
              <For each={visibleKeys()}>
                {(key) => {
                  // Keyed by identity, so moving a card keeps its element, focus and editor.
                  // The last node seen covers the moment between its removal and the card's.
                  let last = nodeByKey().get(key)!;
                  const node = () => (last = nodeByKey().get(key) ?? last);
                  return (
                  <CanvasCard
                    node={node()}
                    left={bounds().left}
                    top={bounds().top}
                    viewState={viewStateFor(node().id)}
                    styleForNode={styleForNode}
                    styleTagsForNode={styleTagsForNode}
                    vaultKey={props.vaultKey}
                    vaultRoot={props.vaultRoot}
                    canConnect={canConnect(node())}
                    connectionActive={Boolean(connectingFrom())}
                    connectingFrom={connectingFrom()?.id === node().id}
                    writing={writingConnection()}
                    onStartConnect={(event) => {
                      if (event.detail !== 0) return;
                      beginKeyboardConnection(node());
                    }}
                    onStartPointerConnect={(event) => beginPointerConnection(node(), event)}
                    onConnectTo={() => {
                      const source = connectingFrom();
                      if (source) chooseTarget(source, node());
                    }}
                    dragOffset={drag()?.nodeId === node().id ? { x: drag()!.dx, y: drag()!.dy } : null}
                    onStartMove={(event) => beginCardDrag(node(), event)}
                    onMoveKey={(event) => moveCardByKey(node(), event)}
                    onRemove={() => void removeCard(node())}
                    removing={editing()}
                  />
                  );
                }}
              </For>
            </div>
            </div>
          </Show>
        </Show>
      </div>
      <div class="spatial-canvas-toolbar">
      <div class="spatial-canvas-edit" role="toolbar" aria-label="Canvas cards">
        <button
          type="button"
          class="editor-action"
          disabled={editing() || !state.current}
          title={state.current ? `Add ${state.current}` : "Open a note to add it"}
          onClick={addCurrentNote}
        >
          Add open note
        </button>
        <button type="button" class="editor-action" disabled={editing()} onClick={() => setTextDraft((draft) => draft ?? "")}>Add text</button>
        <button type="button" class="editor-action" disabled={editing()} aria-label="Export as an Obsidian canvas" onClick={() => void exportCanvas()}>Export</button>
      </div>
      <Show when={hasViewport() && nodes().length > 0}>
        <div class="spatial-canvas-zoom" role="toolbar" aria-label="Canvas zoom">
          <button type="button" class="editor-action" aria-label="Zoom out" disabled={zoom() <= CANVAS_ZOOM_MIN} onClick={() => zoomBy(-1)}>−</button>
          <button type="button" class="editor-action" aria-label={`Zoom ${Math.round(zoom() * 100)}%, reset to 100%`} onClick={() => zoomTo(1)}>
            {Math.round(zoom() * 100)}%
          </button>
          <button type="button" class="editor-action" aria-label="Zoom in" disabled={zoom() >= CANVAS_ZOOM_MAX} onClick={() => zoomBy(1)}>+</button>
          <button type="button" class="editor-action" aria-label="Zoom to fit every card" onClick={zoomToFit}>Fit</button>
        </div>
      </Show>
      </div>
      <Show when={textDraft() !== null}>
        <form
          class="spatial-canvas-text-form"
          aria-label="New text card"
          onSubmit={(event) => {
            event.preventDefault();
            void addTextCard();
          }}
        >
          <label>
            Text card (Markdown)
            <textarea
              value={textDraft() ?? ""}
              rows={3}
              ref={(element) => queueMicrotask(() => element.focus())}
              onInput={(event) => setTextDraft(event.currentTarget.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.preventDefault();
                  event.stopPropagation();
                  setTextDraft(null);
                }
              }}
            />
          </label>
          <div>
            <button type="submit" class="editor-action" disabled={editing() || !textDraft()?.trim()}>Add</button>
            <button type="button" class="editor-action" onClick={() => setTextDraft(null)}>Cancel</button>
          </div>
        </form>
      </Show>
      <Show when={feedback() || predicatePrompt()}>
        <div class="spatial-canvas-feedback">
          <Show when={feedback()}>
            {(message) => <p role="status" aria-live="polite">{message()}</p>}
          </Show>
          <Show when={predicatePrompt()}>
            {(prompt) => (
              <div class="spatial-canvas-predicate-prompt" role="group" aria-label="Choose a relation">
                <label>
                  Relation
                  <select
                    aria-label="Relation"
                    value={prompt().selected}
                    disabled={writingConnection()}
                    onChange={(event) => setPredicatePrompt((current) => current
                      ? { ...current, selected: event.currentTarget.value }
                      : current)}
                  >
                    <For each={prompt().predicates}>{(predicate) => <option value={predicate}>{predicate}</option>}</For>
                  </select>
                </label>
                <button
                  type="button"
                  class="editor-action spatial-canvas-connect-control"
                  aria-label="Connect cards"
                  disabled={writingConnection()}
                  onClick={() => void writeConnection(prompt().source, prompt().target, prompt().selected)}
                >
                  Connect
                </button>
                <button
                  type="button"
                  class="editor-action spatial-canvas-connect-control"
                  disabled={writingConnection()}
                  onClick={() => {
                    setPredicatePrompt(null);
                    setConnectStatus("Connection cancelled.");
                  }}
                >
                  Cancel
                </button>
              </div>
            )}
          </Show>
        </div>
      </Show>
    </div>
  );
}

async function connectionLocation(node: CanvasNode): Promise<{ path: string; target: PropertyTarget } | null> {
  const canonicalId = node.canonical_id;
  if (!canonicalId) return null;
  const notePath = await host.noteIdentityPath(canonicalId);
  if (notePath) return { path: notePath, target: { scope: "file" } };
  const blockPath = await host.blockIdentityPath(canonicalId);
  return blockPath ? { path: blockPath, target: { scope: "block", block_id: canonicalId } } : null;
}

function canvasNodeLabel(node: CanvasNode): string {
  return node.label || node.file || node.id;
}

function canvasNodeStyleRows(rows: readonly QueryRow[]): CanvasNodeStyleRows {
  const byEntityId = new Map<string, RuleStyleTokens>();
  const byNotePath = new Map<string, RuleStyleTokens>();
  for (const row of rows) {
    const tokens = row.rules?.styles.find((style) => style.target === "node")?.set;
    if (!tokens) continue;
    byEntityId.set(row.entity_id, tokens);
    if (row.block_id) byEntityId.set(row.block_id, tokens);
    if (row.block_id == null) byNotePath.set(normalizeCanvasPath(row.note), tokens);
  }
  return { byEntityId, byNotePath };
}

function describeExistingValue(value: unknown): string {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
}

function CanvasCard(props: {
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
  removing: boolean;
}) {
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
          <pre
            class="spatial-canvas-card-body spatial-canvas-card-text"
            style={{ color: nodeStyle().text, "text-decoration-line": nodeStyle().strikethrough ? "line-through" : undefined }}
          >
            {props.node.text ?? ""}
          </pre>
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
