import type { DockviewApi } from "dockview";
import { batch, createEffect, createSignal, For, lazy, on, onMount, Show, Suspense } from "solid-js";
import { shownCanvas } from "../canvas/shownCanvas";
import { showRelation } from "../relations/state";
import { openSettings } from "../settings/settingsState";
import "../../styles/fonts-more.css";
import "../../styles/layers.css";
import "../../styles/workspace.css";
import "../../styles/workspace-vendor.css";
import { state } from "../../state/vault";
import { arrangeOpen } from "../arrange/arrangeState";
import { publishDeviceDockSizes, publishDeviceKeptSizes, publishDeviceSplitWeights, publishWorkbenchSize } from "./deviceSplitWeights";
import { FALLBACK_LAYOUT_KEY } from "./fallbackLayout";
import { filledSpace, setSideShown } from "./filledSpace";
import { FloatingPieces } from "./FloatingPieces";
import { activeLayout } from "./layoutSetting";
import { bringPanelForward } from "./panelsOnScreen";
import type { DockAreaProjection, FloatingProjection } from "./layoutProjection";
import { PROBLEMS_DOCK } from "./problemsDock";
import { createActivePanels } from "./shell/activePanels";
import type { Applied, Timing } from "./shell/applied";
import { followActiveLayout } from "./shell/applyLayout";
import { createSpaceCommands } from "./shell/commands";
import { createDockAreaView } from "./shell/dockAreas";
import { createDocks } from "./shell/docks";
import { createLayoutWrites } from "./shell/layoutWrites";
import { createPanelMoves } from "./shell/moves";
import { mountRootDock } from "./shell/rootDock";
import { createSavedState } from "./shell/savedState";
import { createSpaces } from "./shell/spaces";
import { firstDeclaredTabGroup } from "./shell/tabs";
import { acceptsPanelDrop, draggedPanelId } from "./workspaceDnd";

// The free-form CSS loader checks a stylesheet with the editor this chunk holds.
export { lineHeightsMove } from "../theme/heightCheck";

// `migration.run` only dispatches this event: the migration sheet and its client load from
// here on first use, so they add nothing to the entry bundle.
window.addEventListener("migrations:open", () => void import("../migrations").then((m) => m.openMigrations()));
// The layout's Relations panel when it has one, or else the same panel in Settings.
window.addEventListener("relations:open", (event) => {
  const name = (event as CustomEvent<{ name?: string } | null>).detail?.name;
  if (name) showRelation(name);
  if (!bringPanelForward("relations")) openSettings("Relations");
});
window.addEventListener("trash:open", () => void import("../trash").then((m) => m.showTrash()));

/** A layout's text, and the same without what only changes how it is drawn or where a floating
 *  piece is. */
const shapeOf = (raw: unknown) => {
  const plain = (node: unknown): unknown => {
    if (node === null || typeof node !== "object" || Array.isArray(node)) return node;
    const { look: _look, line: _line, ...rest } = node as Record<string, unknown>;
    return Array.isArray(rest.children) ? { ...rest, children: rest.children.map(plain) } : rest;
  };
  // The status bar, the theme and the note bar are drawn around the panels, so they rebuild none.
  const unplaced = (piece: unknown) => {
    if (piece === null || typeof piece !== "object") return piece;
    const { x: _x, y: _y, width: _width, height: _height, anchor: _anchor, bare: _bare, group: _group, locked: _locked, ...rest } = plain(piece) as Record<string, unknown>;
    return rest;
  };
  const { root, docks, floating, status: _status, theme: _theme, note_bar: _noteBar, ...rest } = raw as Record<string, unknown>;
  const sides = docks !== null && typeof docks === "object" ? Object.entries(docks).map(([side, dock]) => [side, plain(dock)]) : docks;
  const pieces = Array.isArray(floating) ? floating.map(unplaced) : floating;
  return { whole: JSON.stringify(raw), plain: JSON.stringify([rest, plain(root), sides, pieces]) };
};

/** The code fallback workspace has a file tree dock, editor, and record dock. */
// Mounted here and not from App, so the editor its cards use stays in the workspace's chunk.
const CanvasDialog = lazy(() => import("../canvas/CanvasDialog").then(({ CanvasDialog: component }) => ({ default: component })));

export function Workspace() {
  let shell!: HTMLDivElement;
  let root!: HTMLDivElement;
  const [api, setApi] = createSignal<DockviewApi>();
  const [workspaceSized, setWorkspaceSized] = createSignal(false);
  const [shellDimensions, setShellDimensions] = createSignal({ width: 0, height: 0 });
  const [mainAreaVisible, setMainAreaVisible] = createSignal(true);
  const [declaredDockAreas, setDockAreas] = createSignal<DockAreaProjection[]>([]);
  /** The pieces over the window, as last drawn (REQ-WRK-43). */
  const [floatingPieces, setFloatingPieces] = createSignal<FloatingProjection[]>([]);
  const showAreas = (areas: { docks: DockAreaProjection[]; floating: FloatingProjection[] }) => batch(() => {
    setDockAreas(areas.docks);
    setFloatingPieces(areas.floating);
  });
  const clearAreas = () => showAreas({ docks: [], floating: [] });
  const [problemsShown, setProblemsShown] = createSignal(false);
  createEffect(on(() => [state.vaultKey, state.activeLayoutId], () => setProblemsShown(false), { defer: true }));
  /** The docks on screen: a layout without a right dock gets one while Problems is shown. */
  const dockAreas = () => problemsShown() && !declaredDockAreas().some(({ dock }) => dock.side === "right")
    ? [...declaredDockAreas(), PROBLEMS_DOCK]
    : declaredDockAreas();
  const [areaApis, setAreaApis] = createSignal<Record<string, DockviewApi>>({});
  const saved = createSavedState();
  const { activeTabsByLayout, recordActiveTab, splitWeightsByLayout, keptSizesByLayout, dockSizesByLayout } = saved;
  createEffect(() => publishDeviceSplitWeights(splitWeightsByLayout()));
  createEffect(() => publishDeviceKeptSizes(keptSizesByLayout()));
  createEffect(() => publishWorkbenchSize(shellDimensions()));
  createEffect(() => publishDeviceDockSizes({
    ...dockSizesByLayout(),
    [FALLBACK_LAYOUT_KEY]: docks.fallbackDockTrackSizes(),
  }));
  const panels = createActivePanels();
  const applied: Applied = { key: FALLBACK_LAYOUT_KEY, hash: null, shape: null, projection: null };
  const timing: Timing = { sizesSettleAt: 0 };
  const fallbackProtected = () => state.activeLayoutId === null || applied.key === FALLBACK_LAYOUT_KEY;
  const [redrawn, setRedrawn] = createSignal(0);
  const redraw = () => {
    applied.hash = null;
    setRedrawn((times) => times + 1);
  };
  const shellElement = () => shell;
  const spaces = createSpaces({
    shell: shellElement, saved, areaApis, setAreaApis, dockAreas, floatingPieces,
    stripWidth: () => docks.stripWidth(),
  });
  const moves = createPanelMoves(saved, areaApis);
  const docks = createDocks({
    shell: shellElement, saved, dockAreas, declaredDockAreas, shellDimensions, mainAreaVisible, setProblemsShown,
    setKeptSize: spaces.setKeptSize,
  });
  createEffect(() => setSideShown(Object.fromEntries(dockAreas().map(({ dock }) => [dock.side, !docks.isDockFolded(state.activeLayoutId ?? FALLBACK_LAYOUT_KEY, dock.id)]))));
  const writes = createLayoutWrites({
    saved, spaces, panels, applied, timing, areaApis, declaredDockAreas, shellDimensions, shapeOf,
  });
  saved.persist(clearAreas);
  followActiveLayout({
    api, saved, panels, applied, writes, shellDimensions, workspaceSized, setMainAreaVisible, showAreas, clearAreas, shapeOf, redrawn,
  });
  const commands = createSpaceCommands({
    shell: shellElement, root: () => root, saved, spaces, docks, applied, timing, areaApis, declaredDockAreas, dockAreas,
    floatingPieces, setProblemsShown, redraw,
  });
  onMount(() => mountRootDock(shell, root, {
    saved, spaces, docks, moves, writes, commands, panels, applied, fallbackProtected, setApi,
    shellDimensions, setShellDimensions, setWorkspaceSized,
  }));
  const view = createDockAreaView({ saved, docks, spaces, moves, writes, dockAreas, problemsShown, shellDimensions });
  const { dockTrack, isAway, renderDockArea } = view;
  const { createComponentFor, moveDroppedPanel } = moves;
  const activeDockDocument = () => state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId);

  return (
    <div
      data-part="shell"
      data-layer="shell"
      aria-label="Workspace"
      data-fallback={fallbackProtected() ? "" : undefined}
      data-layout={state.activeLayoutId ?? undefined}
      data-note-bar={activeLayout()?.spec.note_bar_hidden ? "hidden" : undefined}
      inert={arrangeOpen()}
      ref={shell}
      onClick={commands.openStrip}
      onContextMenu={commands.onSpaceMenu}
      onKeyDown={commands.openStrip}
      onFocusIn={(event) => commands.focusArea(event.target.closest<HTMLElement>("[data-dock-id]")?.dataset.dockId ?? "root")}
      style={{
        "grid-template-columns": `${dockTrack("left")} minmax(0, 1fr) ${dockTrack("right")}`,
        "grid-template-rows": `${dockTrack("top")} minmax(0, 1fr) ${dockTrack("bottom")}`,
        "grid-template-areas": '"left top right" "left main right" "left bottom right"',
      }}
    >
      <For each={dockAreas().filter(({ dock }) => dock.side === "top")}>{renderDockArea}</For>
      <For each={dockAreas().filter(({ dock }) => dock.side === "left")}>{renderDockArea}</For>
      <div
        data-part="main"
        data-fallback={fallbackProtected() ? "" : undefined}
        role="main"
        aria-label={fallbackProtected() ? "Editor" : "Main workspace"}
        hidden={!mainAreaVisible()}
        inert={isAway("root")}
        ref={root}
        onDragOver={(event) => {
          const transfer = event.dataTransfer;
          if (!acceptsPanelDrop(event) || !transfer) return;
          event.preventDefault();
          transfer.dropEffect = "move";
        }}
        onDrop={(event) => {
          const panelId = draggedPanelId(event);
          const document = activeDockDocument();
          const groupId = document ? firstDeclaredTabGroup(document.spec.root) : null;
          if (!panelId || !groupId) return;
          event.preventDefault();
          moveDroppedPanel(panelId, "root", groupId);
        }}
      >
        {/* The page's heading, inside the one main landmark; dockview draws after it. */}
        <h1 class="visually-hidden" hidden={!state.info}>{state.info?.name}</h1>
      </div>
      <For each={dockAreas().filter(({ dock }) => dock.side === "right")}>{renderDockArea}</For>
      <For each={dockAreas().filter(({ dock }) => dock.side === "bottom")}>{renderDockArea}</For>
      <FloatingPieces
        pieces={floatingPieces()}
        place={commands.floatingPlace}
        chosen={activeTabsByLayout()[state.activeLayoutId ?? ""] ?? {}}
        onTab={(pieceId, panelId) => state.activeLayoutId && recordActiveTab(state.activeLayoutId, pieceId, panelId)}
        create={createComponentFor("floating")}
        away={filledSpace() !== null}
      />
      <Show when={shownCanvas()} keyed>
        {(canvas) => (
          <Suspense>
            <CanvasDialog viewId={canvas.viewId} name={canvas.name} kind={canvas.kind} />
          </Suspense>
        )}
      </Show>
    </div>
  );
}
