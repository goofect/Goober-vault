import { createDockview, type DockviewApi, type DockviewTheme, type SerializedDockview } from "dockview";
import { batch, createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, Suspense, untrack } from "solid-js";
import { render } from "solid-js/web";
import "../../styles/fonts-more.css";
import "../../styles/workspace.css";
import "../../styles/workspace-vendor.css";
import { errorText, host } from "../../host";
import type { LayoutButton, LayoutDock, LayoutLine, LayoutNode, LayoutOrnament, NotePropertiesPlace, PanelViewState, SavedViewTree, WorkspaceState } from "../../host";
import { DockArea } from "./DockArea";
import { FloatingPieces } from "./FloatingPieces";
import { LinePiece, OrnamentPiece, PicturePiece, TextPiece } from "./Pieces";
import { setState, state } from "../../state/vault";
import { Sidebar } from "../sidebar/Sidebar";
import { ButtonsPanel } from "./ButtonsPanel";
import { LinksPanel, OutlinePanel, SearchPanel, TagsPanel } from "../sidebar/StandalonePanels";
import { restoreSidebarState, setSidebarHidden, sidebarHidden, sidebarWidth, storeSidebarWidth } from "../sidebar/sidebarState";
import { NoteView } from "../note-view/NoteView";
import { RecordPanel } from "../record/RecordPanel";
import { ProblemsPanel } from "../problems/ProblemsPanel";
import { SavedViewPanel } from "../views/SavedViewPanel";
import { CanvasPanel } from "../canvas/CanvasPanel";
import { BoardPanel } from "./BoardPanel";
import { FillIcon, FoldIcon, StyleIcon, GripVerticalIcon, UnfillIcon } from "../icons";
import { docksToFold } from "./dockRoom";
import { filledSpace, setFilledSpace, toggleFill, toggleFold } from "./filledSpace";
import type { Keep } from "./fitSizes";
import { dressSpaces } from "./spaceDress";
import { FOLDED_CLASS, foldable, SpaceSizes } from "./spaceSizes";
import { lookNamed, spaceLooks, styleSpace } from "../looks/looks";
import { panelStateHashes, projectLayoutAreas, type DockAreaProjection, type FloatingProjection } from "./layoutProjection";
import { captureLayoutWeights } from "./layoutWeights";
import { publishDeviceDockSizes, publishDeviceKeptSizes, publishDeviceSplitWeights, publishWorkbenchSize } from "./deviceSplitWeights";
import { arrangeOpen } from "../arrange/arrangeState";
import { captureLayoutPanelMoves, capturePanelMoveAcrossAreas, layoutMoveTargets } from "./layoutMovement";
import { installSplitKeyboardResize } from "./splitKeyboardResize";
import { attachWorkspaceTransitionRoot, runWorkspaceTransition, skipWorkspaceTransition } from "./workspaceTransition";
import { frameTask } from "./frameTask";
import { acceptsPanelDrop, createPanelGroupDragGhost, draggedPanelId, setPanelDragPayload } from "./workspaceDnd";
import { FALLBACK_LAYOUT_KEY, FALLBACK_PANEL_IDS, fallbackLayoutDocument } from "./fallbackLayout";
import { activeLayout } from "./layoutSetting";
import { findPanel, findProblems, PROBLEMS_DOCK, PROBLEMS_PANEL, withoutProblems, withProblems } from "./problemsDock";
import { nameTabs } from "./tabHooks";

// The free-form CSS loader checks a stylesheet with the editor this chunk holds.
export { lineHeightsMove } from "../theme/heightCheck";

// `migration.run` only dispatches this event: the migration sheet and its client load from
// here on first use, so they add nothing to the entry bundle.
window.addEventListener("migrations:open", () => void import("../migrations").then((m) => m.openMigrations()));

const NOTE_PANEL = FALLBACK_PANEL_IDS.note;
const FALLBACK_EDITOR_MINIMUM_SHARE = 1 / 3;
const FILE_TREE_COMPONENT = "file-tree";
const NOTE_COMPONENT = "note";
const RECORD_COMPONENT = "record";

type PendingLayoutWrite = {
  dock: DockviewApi;
  cause: "resize" | "move";
  areaId: string | null;
  layoutId: string;
  vaultKey: string;
};

function fallbackDockSize(width: number, maximumShare = 1 / 3): number {
  return Math.max(0.05, Math.min(maximumShare, sidebarWidth() / Math.max(1, width)));
}

function firstDeclaredTabGroup(node: LayoutNode): string | null {
  if (node.node_type === "tabs") return node.panels.length > 0 ? node.id : null;
  if (node.node_type === "split") {
    for (const child of node.children) {
      const group = firstDeclaredTabGroup(child.node);
      if (group) return group;
    }
  }
  return null;
}

function hasDeclaredTabPanel(node: LayoutNode, groupId: string, panelId: string): boolean {
  if (node.node_type === "tabs") {
    return node.id === groupId && node.panels.some((panel) => panel.kind !== "placeholder" && panel.id === panelId);
  }
  return node.node_type === "split" && node.children.some((child) =>
    hasDeclaredTabPanel(child.node, groupId, panelId));
}

const theme: DockviewTheme = {
  name: "workspace",
  className: "workspace-theme",
  gap: 0,
  dndTabIndicator: "line",
};

function followsFocusedNote(params: Record<string, unknown> | undefined): boolean {
  if (!params || !Object.hasOwn(params, "followFocus")) return true;
  return params.followFocus === true;
}

function targetNoteId(target: unknown): string | null {
  return target !== null && typeof target === "object" && !Array.isArray(target)
    && typeof (target as Record<string, unknown>).note === "string"
    ? (target as Record<string, string>).note
    : null;
}

/** A note or record panel pinned to one note: the catalog ID is resolved to its current
 *  path. Focus-following panels render NoteView and RecordPanel directly, which follow
 *  the focused note themselves. */
function PinnedNotePanel(props: { target: unknown; kind: "note" | "record"; properties?: NotePropertiesPlace }) {
  const [reference, setReference] = createSignal<{ path: string | null; reason: "pinned" | "invalid" }>({
    path: null,
    reason: "invalid",
  });
  let sequence = 0;

  createEffect(() => {
    const target = props.target;
    const vaultKey = state.vaultKey;
    const identityVersion = state.noteIdentityVersion;
    const current = ++sequence;
    const noteId = targetNoteId(target);
    if (!noteId) {
      setReference({ path: null, reason: "invalid" });
      return;
    }
    setReference({ path: null, reason: "pinned" });
    void host.noteIdentityPath(noteId).then((path) => {
      if (
        current === sequence
        && state.vaultKey === vaultKey
        && state.noteIdentityVersion === identityVersion
      ) setReference({ path, reason: "pinned" });
    }).catch(() => {
      if (
        current === sequence
        && state.vaultKey === vaultKey
        && state.noteIdentityVersion === identityVersion
      ) setReference({ path: null, reason: "pinned" });
    });
  });

  return (
    <Show when={reference().path} fallback={
      <p role="status">
        {reference().reason === "pinned"
          ? "Pinned note unavailable. Relink this panel in the layout."
          : "This panel scope is invalid."}
      </p>
    }>
      {(path) => props.kind === "note"
        ? <NoteView path={path()} properties={props.properties} />
      : <RecordPanel path={path()} target={recordTarget(props.target)} />}
    </Show>
  );
}

function recordTarget(target: unknown) {
  if (target === null || typeof target !== "object" || Array.isArray(target)) return undefined;
  const scope = (target as Record<string, unknown>).scope;
  return typeof scope === "string" && scope.trim()
    ? { scope: "block" as const, block_id: scope }
    : { scope: "file" as const };
}

type PanelPreferences = Pick<PanelViewState, "fields" | "sort">;
type PanelPreferenceReader = (params: Record<string, unknown> | undefined) => PanelViewState | null;
type PanelPreferenceWriter = (params: Record<string, unknown> | undefined, value: PanelPreferences | null) => void;

function panelContent(
  panelId: string,
  name: string,
  readPanelPreferences: PanelPreferenceReader,
  writePanelPreferences: PanelPreferenceWriter,
  sourceAreaId: string,
  onMovePanel: (panelId: string, targetGroupId: string, targetAreaId: string, sourceAreaId: string) => void,
) {
  const element = document.createElement("div");
  element.className = "workspace-panel-content";
  element.dataset.part = "pane";
  // The keymap's `panel` variable is the declared kind (D31), not the component name.
  if (name !== "layout-placeholder") {
    element.dataset.panelKind = name === FILE_TREE_COMPONENT ? "file_tree" : name === NOTE_COMPONENT ? "editor" : name;
  }
  let dispose: (() => void) | undefined;
  return {
    element,
    init(options?: { params?: Record<string, unknown> }) {
      const params = options?.params;
      const panelName = typeof params?.panelName === "string" ? params.panelName : name;
      const moveTargets = () => {
        const layoutId = state.activeLayoutId;
        const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
        return document && !document.read_only && panelId !== PROBLEMS_PANEL ? layoutMoveTargets(document, panelId) : [];
      };
      const content = () => {
        if (name === FILE_TREE_COMPONENT) return <Sidebar />;
        if (name === NOTE_COMPONENT) {
          const properties = params?.properties as NotePropertiesPlace | undefined;
          return !followsFocusedNote(params) && targetNoteId(params?.target)
            ? <PinnedNotePanel target={params?.target} kind="note" properties={properties} />
            : <NoteView properties={properties} />;
        }
        if (name === RECORD_COMPONENT) {
          if (followsFocusedNote(params)) return <RecordPanel />;
          return targetNoteId(params?.target)
            ? <PinnedNotePanel target={params?.target} kind="record" />
            : <RecordPanel />;
        }
        if (name === "diagnostics") return <ProblemsPanel />;
        if (name === "search") return <SearchPanel />;
        if (name === "tags") return <TagsPanel />;
        if (name === "outline") return <OutlinePanel />;
        if (name === "links") return <LinksPanel />;
        if (name === "buttons") return <ButtonsPanel items={params?.items as LayoutButton[] | undefined ?? []} />;
        if (name === "text") return <TextPiece text={typeof params?.text === "string" ? params.text : ""} />;
        if (name === "picture") return <PicturePiece image={typeof params?.image === "string" ? params.image : ""} cover={params?.fit === "cover"} />;
        if (name === "line") return <LinePiece line={params?.line as LayoutLine | undefined} />;
        if (name === "ornament") {
          return <OrnamentPiece ornament={params?.ornament as LayoutOrnament} color={typeof params?.color === "string" ? params.color : undefined} />;
        }
        if (name === "heading") return <h2 class="layout-heading">{typeof params?.text === "string" ? params.text : ""}</h2>;
        if (name === "layout-placeholder") {
          const message = typeof params?.message === "string"
            ? params.message
            : "This layout entry cannot be displayed.";
          return (
            <section class="layout-placeholder" aria-label="Unavailable panel">
              <h2>Unavailable panel</h2>
              <p role="status">{message}</p>
            </section>
          );
        }
        if (name === "board") {
          const panel = params && typeof params === "object"
            ? params as { layoutId?: unknown; panelId?: unknown; followFocus?: unknown; panelName?: unknown }
            : {};
          return (
            <BoardPanel
              layoutId={typeof panel.layoutId === "string" ? panel.layoutId : ""}
              panelId={typeof panel.panelId === "string" ? panel.panelId : panelId}
              followFocus={panel.followFocus === true}
              name={typeof panel.panelName === "string" ? panel.panelName : name}
            />
          );
        }
        if (name === "list" || name === "table" || name === "tree") {
          const panel = params && typeof params === "object"
            ? params as { layoutId?: unknown; panelId?: unknown; source?: unknown; followFocus?: unknown; panelName?: unknown; target?: unknown; tree?: SavedViewTree }
            : {};
          return (
            <SavedViewPanel
              layoutId={typeof panel.layoutId === "string" ? panel.layoutId : ""}
              panelId={typeof panel.panelId === "string" ? panel.panelId : panelId}
              source={panel.source}
              followFocus={panel.followFocus === true}
              kind={name}
              name={typeof panel.panelName === "string" ? panel.panelName : name}
              target={panel.target}
              tree={panel.tree}
              getPanelPreferences={() => {
                const preferences = readPanelPreferences(params);
                return preferences ? { fields: preferences.fields, sort: preferences.sort } : null;
              }}
              onPanelPreferencesChange={(value) => writePanelPreferences(params, value)}
            />
          );
        }
        if (name === "canvas") {
          const panel = params && typeof params === "object"
            ? params as { view?: unknown }
            : {};
          return (
            <CanvasPanel
              viewId={typeof panel.view === "string" ? panel.view : ""}
              vaultKey={state.vaultKey ?? ""}
              vaultRoot={state.info?.root ?? ""}
            />
          );
        }
        return <p role="status">This panel is unavailable.</p>;
      };
      dispose = render(() => (
        <div class="workspace-panel-shell" data-panel-name={panelName}>
          <div class="workspace-panel-tools" classList={{ "workspace-panel-tools-shown": filledSpace() !== null }}>
            <button
              type="button"
              class="workspace-panel-drag"
              draggable={true}
              aria-label={`Drag ${panelName} to another area`}
              title={`Drag ${panelName} to another area`}
              onDragStart={(event) => {
                const ghost = setPanelDragPayload(event, panelId, panelName);
                ghost?.addEventListener("dragend", () => ghost.remove(), { once: true });
              }}
              onDragEnd={() => document.querySelectorAll(".workspace-drag-ghost").forEach((ghost) => ghost.remove())}
            ><GripVerticalIcon class="icon" aria-hidden="true" /></button>
            <Show when={!state.readOnly}>
              <button
                type="button"
                class="workspace-panel-style"
                aria-label={`Style the space with ${panelName}`}
                title={`Style the space with ${panelName}`}
                onClick={() => styleSpace(element.closest<HTMLElement>("[data-part='space']")?.dataset.spaceId)}
              ><StyleIcon class="icon" aria-hidden="true" /></button>
            </Show>
            <button
              type="button"
              class="workspace-panel-fold"
              aria-label={`Fold ${panelName} to a strip`}
              title={`Fold ${panelName} to a strip`}
              onClick={() => toggleFold(panelId)}
            ><FoldIcon class="icon" aria-hidden="true" /></button>
            <button
              type="button"
              class="workspace-panel-fill"
              aria-label={filledSpace() ? "Show all spaces" : `Fill the window with ${panelName}`}
              title={filledSpace() ? "Show all spaces" : `Fill the window with ${panelName}`}
              onClick={() => toggleFill(panelId)}
            >
              <Show when={filledSpace()} fallback={<FillIcon class="icon" aria-hidden="true" />}><UnfillIcon class="icon" aria-hidden="true" /></Show>
            </button>
            <Show when={moveTargets().length > 0}>
              <details class="workspace-panel-move">
                <summary>Move to</summary>
                <div role="group" aria-label={`Move ${panelName} to`}>
                  <For each={moveTargets()}>{(target) => (
                    <button type="button" onClick={() => onMovePanel(panelId, target.groupId, target.areaId, sourceAreaId)}>{target.label}</button>
                  )}</For>
                </div>
              </details>
            </Show>
          </div>
          {/* Its own boundary: a panel that waits for a reply must not blank the workspace. */}
          <div class="workspace-panel-body"><Suspense>{content()}</Suspense></div>
        </div>
      ), element);
    },
    dispose() {
      dispose?.();
    },
  };
}

function panelPreferenceKey(params: Record<string, unknown> | undefined) {
  const layoutId = params?.layoutId;
  const panelId = params?.panelId;
  const panelHash = params?.panelHash;
  return typeof layoutId === "string" && typeof panelId === "string" && typeof panelHash === "string"
    ? { layoutId, panelId, panelHash }
    : null;
}

function pruneFoldedDocks(
  current: NonNullable<WorkspaceState["folded_docks"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["folded_docks"]> {
  let changed = false;
  const next: NonNullable<WorkspaceState["folded_docks"]> = {};
  const docks = new Map(registry.layouts.map((layout) => [
    layout.spec.id,
    new Set(layout.spec.docks.map((dock) => dock.id)),
  ]));
  for (const [layoutId, states] of Object.entries(current)) {
    const declared = docks.get(layoutId);
    if (!declared) {
      changed = true;
      continue;
    }
    const retained: Record<string, boolean> = {};
    for (const [dockId, folded] of Object.entries(states)) {
      if (declared.has(dockId) && folded) retained[dockId] = true;
      else changed = true;
    }
    if (Object.keys(retained).length) next[layoutId] = retained;
    else if (Object.keys(states).length) changed = true;
  }
  return changed ? next : current;
}

function prunePanelPreferences(
  current: WorkspaceState["panel_views"],
  registry: NonNullable<typeof state.layoutRegistry>,
): WorkspaceState["panel_views"] {
  let changed = false;
  const next: WorkspaceState["panel_views"] = {};
  const layouts = new Map(registry.layouts.map((layout) => [layout.spec.id, layout]));
  for (const [layoutId, panels] of Object.entries(current)) {
    const layout = layouts.get(layoutId);
    if (!layout) {
      changed = true;
      continue;
    }
    const hashes = panelStateHashes(layout);
    const retained: Record<string, PanelViewState> = {};
    for (const [panelId, preferences] of Object.entries(panels)) {
      if (hashes[panelId] === preferences.panel_hash) retained[panelId] = preferences;
      else changed = true;
    }
    if (Object.keys(retained).length) next[layoutId] = retained;
    else if (Object.keys(panels).length) changed = true;
  }
  return changed ? next : current;
}

function pruneDockSizes(
  current: NonNullable<WorkspaceState["dock_sizes"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["dock_sizes"]> {
  let changed = false;
  const next: NonNullable<WorkspaceState["dock_sizes"]> = {};
  const docks = new Map(registry.layouts.map((layout) => [
    layout.spec.id,
    new Set(layout.spec.docks.map((dock) => dock.id)),
  ]));
  for (const [layoutId, sizes] of Object.entries(current)) {
    const declared = docks.get(layoutId);
    if (!declared) {
      changed = true;
      continue;
    }
    const retained = Object.fromEntries(Object.entries(sizes).filter(([dockId]) => declared.has(dockId)));
    if (Object.keys(retained).length !== Object.keys(sizes).length) changed = true;
    if (Object.keys(retained).length) next[layoutId] = retained;
  }
  return changed ? next : current;
}

/** Drops folded spaces that no layout declares any more. */
function pruneFoldedSpaces(
  current: NonNullable<WorkspaceState["folded_spaces"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["folded_spaces"]> {
  const next: NonNullable<WorkspaceState["folded_spaces"]> = {};
  for (const { spec } of registry.layouts) {
    const spaces = new Set<string>();
    const visit = (node: LayoutNode) => {
      if (node.node_type === "tabs") spaces.add(node.id);
      else if (node.node_type === "split") node.children.forEach((child) => visit(child.node));
    };
    visit(spec.root);
    spec.docks.forEach((dock) => visit(dock.root));
    spec.floating?.forEach((piece) => visit(piece.root));
    const kept = Object.entries(current[spec.id] ?? {}).filter(([id, folded]) => folded && spaces.has(id));
    if (kept.length) next[spec.id] = Object.fromEntries(kept);
  }
  const count = (all: typeof next) => Object.values(all).reduce((sum, spaces) => sum + Object.keys(spaces).length, Object.keys(all).length);
  return count(next) === count(current) ? current : next;
}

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

/** Drops this device's sizes for spaces and docks that no longer keep theirs. */
function pruneKeptSizes(
  current: NonNullable<WorkspaceState["kept_sizes"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["kept_sizes"]> {
  const next: NonNullable<WorkspaceState["kept_sizes"]> = {};
  let changed = Object.keys(current).some((id) => !registry.layouts.some((layout) => layout.spec.id === id));
  for (const { spec } of registry.layouts) {
    const own = current[spec.id];
    if (!own) continue;
    const keeping = new Set(spec.docks.filter((dock) => dock.keep).map((dock) => dock.id));
    const visit = (node: LayoutNode) => {
      if (node.node_type === "tabs" && node.keep) keeping.add(node.id);
      else if (node.node_type === "split") node.children.forEach((child) => visit(child.node));
    };
    visit(spec.root);
    const kept = Object.entries(own).filter(([id]) => keeping.has(id));
    if (kept.length !== Object.keys(own).length) changed = true;
    if (kept.length) next[spec.id] = Object.fromEntries(kept);
  }
  return changed ? next : current;
}

function pruneSplitWeights(
  current: NonNullable<WorkspaceState["split_weights"]>,
  registry: NonNullable<typeof state.layoutRegistry>,
): NonNullable<WorkspaceState["split_weights"]> {
  let changed = false;
  const next: NonNullable<WorkspaceState["split_weights"]> = {};
  const declaredByLayout = new Map<string, Map<string, Set<string>>>();
  for (const layout of registry.layouts) {
    const splits = new Map<string, Set<string>>();
    const visit = (node: LayoutNode, path: string) => {
      if (node.node_type !== "split") return;
      splits.set(node.id, new Set(node.children.map((child, index) => child.node.id ?? `${path}/children/${index}`)));
      node.children.forEach((child, index) => visit(child.node, `${path}/children/${index}`));
    };
    visit(layout.spec.root, "/root");
    layout.spec.docks.forEach((dock) => visit(dock.root, "/root"));
    declaredByLayout.set(layout.spec.id, splits);
  }

  for (const [layoutId, splitStates] of Object.entries(current)) {
    const declaredSplits = declaredByLayout.get(layoutId);
    if (!declaredSplits) {
      changed = true;
      continue;
    }
    const retainedSplits: Record<string, Record<string, number>> = {};
    for (const [splitId, weights] of Object.entries(splitStates)) {
      const declaredChildren = declaredSplits.get(splitId);
      if (!declaredChildren) {
        changed = true;
        continue;
      }
      const retained = Object.fromEntries(Object.entries(weights).filter(([childId]) => declaredChildren.has(childId)));
      if (Object.keys(retained).length !== Object.keys(weights).length) changed = true;
      if (Object.keys(retained).length) retainedSplits[splitId] = retained;
    }
    if (Object.keys(retainedSplits).length) next[layoutId] = retainedSplits;
  }
  return changed ? next : current;
}

/** A strip in a column is as high as the names on it. */
const STRIP_HEIGHT = 40;

/** The code fallback workspace has a file tree dock, editor, and record dock. */
export function Workspace() {
  let shell!: HTMLDivElement;
  let root!: HTMLDivElement;
  const [api, setApi] = createSignal<DockviewApi>();
  const [preferencesLoaded, setPreferencesLoaded] = createSignal<string | null>(null);
  const [activeTabsByLayout, setActiveTabsByLayout] = createSignal<Record<string, Record<string, string>>>({});
  const [panelViewsByLayout, setPanelViewsByLayout] = createSignal<WorkspaceState["panel_views"]>({});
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
  const [problemsDockSize, setProblemsDockSize] = createSignal(PROBLEMS_DOCK.dock.size);
  createEffect(on(() => [state.vaultKey, state.activeLayoutId], () => setProblemsShown(false), { defer: true }));
  /** The docks on screen: a layout without a right dock gets one while Problems is shown. */
  const dockAreas = () => problemsShown() && !declaredDockAreas().some(({ dock }) => dock.side === "right")
    ? [...declaredDockAreas(), PROBLEMS_DOCK]
    : declaredDockAreas();
  const [areaApis, setAreaApis] = createSignal<Record<string, DockviewApi>>({});
  const [fallbackDockSizes, setFallbackDockSizes] = createSignal<Record<string, number>>({});
  const [foldedDocksByLayout, setFoldedDocksByLayout] = createSignal<NonNullable<WorkspaceState["folded_docks"]>>({});
  const [foldedSpacesByLayout, setFoldedSpacesByLayout] = createSignal<NonNullable<WorkspaceState["folded_spaces"]>>({});
  const [keptSizesByLayout, setKeptSizesByLayout] = createSignal<NonNullable<WorkspaceState["kept_sizes"]>>({});
  const [dockSizesByLayout, setDockSizesByLayout] = createSignal<NonNullable<WorkspaceState["dock_sizes"]>>({});
  const [splitWeightsByLayout, setSplitWeightsByLayout] = createSignal<NonNullable<WorkspaceState["split_weights"]>>({});
  createEffect(() => publishDeviceSplitWeights(splitWeightsByLayout()));
  createEffect(() => publishDeviceKeptSizes(keptSizesByLayout()));
  createEffect(() => publishWorkbenchSize(shellDimensions()));
  createEffect(() => publishDeviceDockSizes({
    ...dockSizesByLayout(),
    [FALLBACK_LAYOUT_KEY]: fallbackDockTrackSizes(),
  }));
  const activePanelsByGroup = new Map<string, string>();
  const activePanelRevisionsByGroup = new Map<string, number>();
  const nextActivePanelRevision = (groupId: string) => {
    const revision = (activePanelRevisionsByGroup.get(groupId) ?? 0) + 1;
    activePanelRevisionsByGroup.set(groupId, revision);
    return revision;
  };
  const invalidateActivePanelTransitions = () => {
    for (const [groupId, revision] of activePanelRevisionsByGroup) {
      activePanelRevisionsByGroup.set(groupId, revision + 1);
    }
  };
  const rememberActivePanels = (dock: DockviewApi) => {
    invalidateActivePanelTransitions();
    activePanelsByGroup.clear();
    for (const panel of dock.panels) {
      const activePanel = panel.group.activePanel;
      if (activePanel) activePanelsByGroup.set(panel.group.id, activePanel.id);
    }
  };
  let loadSequence = 0;
  let initialLayoutChoiceResolvedFor: string | null = null;
  let lastSavedSignature: string | null = null;
  let saveQueue: Promise<void> = Promise.resolve();
  let fallbackLayout: SerializedDockview | null = null;
  let appliedLayoutKey = FALLBACK_LAYOUT_KEY;
  let appliedLayoutHash: string | null = null;
  let appliedShape: ReturnType<typeof shapeOf> | null = null;
  let activeLayoutProjection: SerializedDockview | null = null;
  let layoutWriteTimer: ReturnType<typeof setTimeout> | undefined;
  let layoutWriteMove: PendingLayoutWrite | undefined;
  let layoutWriteResize: PendingLayoutWrite | undefined;
  let layoutWriteQueue: Promise<void> = Promise.resolve();

  const fallbackProtected = () => state.activeLayoutId === null || appliedLayoutKey === FALLBACK_LAYOUT_KEY;

  const fallbackDockTrackSizes = () => {
    const leftDock = dockAreas().find(({ dock }) => dock.side === "left")?.dock;
    const rightDock = dockAreas().find(({ dock }) => dock.side === "right")?.dock;
    const left = leftDock ? fallbackDockSize(shellDimensions().width, 0.5) : 0;
    const right = rightDock ? fallbackDockSizes()[rightDock.id] ?? rightDock.size : 0;
    const total = left + right;
    const scale = total > 1 - FALLBACK_EDITOR_MINIMUM_SHARE
      ? (1 - FALLBACK_EDITOR_MINIMUM_SHARE) / total
      : 1;
    return { left: left * scale, right: right * scale };
  };

  const maximumDockSize = (layoutId: string, dock: LayoutDock) => {
    if (layoutId !== FALLBACK_LAYOUT_KEY || state.activeLayoutId !== null || (dock.side !== "left" && dock.side !== "right")) return 0.5;
    const sizes = fallbackDockTrackSizes();
    const otherSize = dock.side === "left" ? sizes.right : sizes.left;
    return Math.min(0.5, 1 - FALLBACK_EDITOR_MINIMUM_SHARE - otherSize);
  };

  const readPanelPreferences: PanelPreferenceReader = (params) => {
    const key = panelPreferenceKey(params);
    if (!key) return null;
    const preferences = panelViewsByLayout()[key.layoutId]?.[key.panelId] ?? null;
    return preferences?.panel_hash === key.panelHash ? preferences : null;
  };

  const writePanelPreferences: PanelPreferenceWriter = (params, value) => {
    const key = panelPreferenceKey(params);
    if (!key) return;
    setPanelViewsByLayout((current) => {
      const layoutPreferences = current[key.layoutId] ?? {};
      const previous = layoutPreferences[key.panelId];
      if (value === null) {
        if (!previous) return current;
        const nextPanels = { ...layoutPreferences };
        delete nextPanels[key.panelId];
        const next = { ...current };
        if (Object.keys(nextPanels).length) next[key.layoutId] = nextPanels;
        else delete next[key.layoutId];
        return next;
      }
      const nextValue: PanelViewState = {
        panel_hash: key.panelHash,
        fields: [...value.fields],
        sort: [...value.sort],
      };
      if (previous && JSON.stringify(previous) === JSON.stringify(nextValue)) return current;
      return { ...current, [key.layoutId]: { ...layoutPreferences, [key.panelId]: nextValue } };
    });
  };

  /** Until when resizes are the spaces returning to their places, not somebody resizing them. */
  let sizesSettleAt = 0;
  /** Sizes each area's strips, and its spaces that keep their size. */
  const areaSizes = new Map<string, SpaceSizes>();
  /** The width or height each space of the active layout keeps: this device's own, or the file's. */
  const keptSizes = createMemo<Record<string, Keep>>(() => {
    const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId);
    const keeps: Record<string, Keep> = {};
    if (!document) return keeps;
    const own = keptSizesByLayout()[document.spec.id] ?? {};
    const visit = (node: LayoutNode) => {
      if (node.node_type === "split") node.children.forEach((child) => visit(child.node));
      else if (node.node_type === "tabs" && node.keep) keeps[node.id] = { ...node.keep, ...own[node.id] };
    };
    visit(document.spec.root);
    return keeps;
  });
  const setKeptSize = (id: string, keep: Keep) => {
    const layoutId = state.activeLayoutId;
    if (layoutId) setKeptSizesByLayout((current) => ({ ...current, [layoutId]: { ...current[layoutId], [id]: keep } }));
  };
  const foldedSpaces = () => Object.keys(state.activeLayoutId === null ? {} : foldedSpacesByLayout()[state.activeLayoutId] ?? {});
  const applySizes = (sizes: SpaceSizes, rebuilt = false) => sizes.apply(untrack(foldedSpaces), rebuilt);
  const setSpaceFolded = (layoutId: string, groupId: string, folded: boolean) => setFoldedSpacesByLayout((current) => {
    const { [groupId]: was = false, ...others } = current[layoutId] ?? {};
    if (was === folded) return current;
    const { [layoutId]: _before, ...rest } = current;
    const spaces = folded ? { ...others, [groupId]: true } : others;
    return Object.keys(spaces).length ? { ...rest, [layoutId]: spaces } : rest;
  });
  createEffect(() => {
    foldedSpaces();
    keptSizes();
    areaApis();
    untrack(() => areaSizes.forEach((sizes) => applySizes(sizes)));
  });
  /** Each space's look and the lines between them, as the layout file and the stylesheet say. */
  const dress = () => {
    const layoutId = state.activeLayoutId;
    dressSpaces(shell, Object.values(areaApis()), {
      spec: state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId)?.spec,
      given: layoutId === null ? {} : spaceLooks(layoutId),
      look: lookNamed,
    });
  };
  createEffect(() => {
    dockAreas();
    floatingPieces();
    dress();
  });
  /** An area's layout as declared and sized, with no strip and no added Problems panel. */
  const areaPicture = (areaId: string, areaApi: DockviewApi) => withoutProblems(areaSizes.get(areaId)?.picture() ?? areaApi.toJSON());

  const registerAreaApi = (areaId: string, areaApi: DockviewApi | null) => {
    areaSizes.delete(areaId);
    if (areaApi) {
      const sizes = new SpaceSizes(areaApi, {
        strip: () => ({ width: stripWidth(), height: STRIP_HEIGHT }),
        keeps: () => untrack(keptSizes),
        onKept: setKeptSize,
      });
      areaSizes.set(areaId, sizes);
      // Both end with the area itself, when it is disposed.
      areaApi.onDidLayoutFromJSON(() => {
        applySizes(sizes, true);
        queueMicrotask(() => { if (areaSizes.get(areaId) === sizes) untrack(dress); });
      });
      areaApi.onDidAddGroup(() => queueMicrotask(() => { if (areaSizes.get(areaId) === sizes) untrack(dress); }));
      areaApi.onDidRemoveGroup(() => queueMicrotask(() => { if (areaSizes.get(areaId) === sizes) applySizes(sizes); }));
    }
    setAreaApis((current) => {
      const next = { ...current };
      if (areaApi) next[areaId] = areaApi;
      else delete next[areaId];
      return next;
    });
  };

  const persistCrossAreaMove = async (
    panelId: string,
    panelName: string,
    sourceAreaId: string,
    targetAreaId: string,
    targetGroupId: string,
  ) => {
    const layoutId = state.activeLayoutId;
    const vaultKey = state.vaultKey;
    const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
    if (!layoutId || !vaultKey || !document || state.readOnly || document.read_only) return;
    const targetLabel = layoutMoveTargets(document, panelId)
      .find((target) => target.areaId === targetAreaId && target.groupId === targetGroupId)?.label;
    const capture = capturePanelMoveAcrossAreas(document, panelId, sourceAreaId, targetAreaId, targetGroupId);
    if (!capture.ok) {
      setState("notice", capture.diagnostic.message);
      return;
    }
    try {
      const saved = await host.layoutSave({ id: document.spec.id, raw: capture.raw, expected_hash: document.hash });
      if (state.vaultKey !== vaultKey || state.activeLayoutId !== layoutId) return;
      const current = state.layoutRegistry;
      const currentDocument = current?.layouts.find((layout) => layout.spec.id === layoutId);
      if (!current || !currentDocument || currentDocument.hash !== document.hash) return;
      setState("layoutRegistry", {
        ...current,
        layouts: current.layouts.map((layout) => layout.spec.id === layoutId ? saved : layout),
      });
      recordActiveTab(layoutId, targetGroupId, panelId);
      setState("notice", targetLabel
        ? `Moved ${panelName} to ${targetLabel}.`
        : `Moved ${panelName}.`);
    } catch (error: unknown) {
      if (state.vaultKey === vaultKey && state.activeLayoutId === layoutId) {
        setState("notice", `The layout changed before the panel move could be saved: ${errorText(error)}`);
      }
    }
  };

  const movePanelTo = (
    panelId: string,
    targetGroupId: string,
    targetAreaId: string,
    sourceAreaId: string,
  ) => {
    const sourceApi = areaApis()[sourceAreaId];
    const targetApi = areaApis()[targetAreaId];
    const panel = sourceApi?.getPanel(panelId);
    const group = targetApi?.getGroup(targetGroupId);
    if (!panel || !group || (sourceAreaId === targetAreaId && panel.group.id === targetGroupId)) return;
    if (sourceAreaId !== targetAreaId) {
      void persistCrossAreaMove(panelId, panel.title ?? panelId, sourceAreaId, targetAreaId, targetGroupId);
      return;
    }
    // Dockview types getGroup as IDockviewGroupPanel, but moveTo requires the concrete
    // DockviewGroupPanel type that panel.api.group exposes at runtime.
    panel.api.moveTo({ group: group as typeof panel.api.group, position: "center" });
  };

  const moveDroppedPanel = (panelId: string, targetAreaId: string, targetGroupId: string) => {
    const sourceAreaId = Object.entries(areaApis()).find(([, areaApi]) => areaApi.getPanel(panelId))?.[0];
    if (sourceAreaId) movePanelTo(panelId, targetGroupId, targetAreaId, sourceAreaId);
  };

  const createComponentFor = (areaId: string) => ({ id, name }: { id: string; name: string }) =>
    panelContent(id, name, readPanelPreferences, writePanelPreferences, areaId, movePanelTo);

  const recordActiveTab = (layoutId: string, groupId: string, panelId: string) => {
    if (panelId === PROBLEMS_PANEL) return;
    if (layoutId === FALLBACK_LAYOUT_KEY && state.activeLayoutId === null) return;
    setActiveTabsByLayout((current) => {
      const layoutTabs = current[layoutId] ?? {};
      if (layoutTabs[groupId] === panelId) return current;
      return { ...current, [layoutId]: { ...layoutTabs, [groupId]: panelId } };
    });
  };

  const isDockFoldedByHand = (layoutId: string, dockId: string) => layoutId === FALLBACK_LAYOUT_KEY && state.activeLayoutId === null
    ? dockId === "left" && sidebarHidden()
    : foldedDocksByLayout()[layoutId]?.[dockId] ?? false;

  /** Docks opened by hand while the window is narrow. They stay open until there is room again. */
  const [keptOpen, setKeptOpen] = createSignal<ReadonlySet<string>>(new Set());
  const stripWidth = () => Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--dock-strip-size")) || 36;
  const isDockFolded = (layoutId: string, dockId: string) => isDockFoldedByHand(layoutId, dockId)
    || (foldedForRoom().includes(dockId) && !keptOpen().has(dockId));

  const setDockFolded = (layoutId: string, dockId: string, folded: boolean) => {
    if (!folded && foldedForRoom().includes(dockId)) setKeptOpen((kept) => new Set([...kept, dockId]));
    else if (keptOpen().has(dockId)) {
      // It goes back to folding by itself, so nothing is saved for this narrow window.
      setKeptOpen((kept) => new Set([...kept].filter((id) => id !== dockId)));
      return;
    }
    // The dock made for Problems closes instead of folding.
    if (dockId === PROBLEMS_DOCK.dock.id) {
      if (folded) {
        setProblemsShown(false);
        // Its button went with it; without this, focus falls to the page.
        shell.querySelector<HTMLElement>(".workspace-main .dv-active-tab")?.focus();
      }
      return;
    }
    if (layoutId === FALLBACK_LAYOUT_KEY && state.activeLayoutId === null) {
      if (dockId === "left") setSidebarHidden(folded);
      return;
    }
    setFoldedDocksByLayout((current) => {
      const layoutState = current[layoutId] ?? {};
      if (layoutState[dockId] === folded) return current;
      const next = { ...current, [layoutId]: { ...layoutState, [dockId]: folded } };
      if (!folded) delete next[layoutId][dockId];
      if (Object.keys(next[layoutId]).length === 0) delete next[layoutId];
      return next;
    });
  };

  /** The direction a dock is sized in. */
  const dockAxis = (dock: LayoutDock) => dock.side === "left" || dock.side === "right" ? "width" : "height";
  /** The share of the window that a dock's own width or height comes to now, if it keeps one. */
  const keptDockShare = (layoutId: string, dock: LayoutDock) => {
    const axis = dockAxis(dock);
    if (dock.keep?.[axis] === undefined) return null;
    const total = shellDimensions()[axis];
    const kept = keptSizesByLayout()[layoutId]?.[dock.id]?.[axis] ?? dock.keep[axis]!;
    return total > 0 ? Math.min(0.5, kept / total) : null;
  };
  const effectiveDockSize = (layoutId: string, dock: LayoutDock) => layoutId === FALLBACK_LAYOUT_KEY && state.activeLayoutId === null
    ? dock.side === "left" || dock.side === "right"
      ? fallbackDockTrackSizes()[dock.side]
      : dock.size
    : dock === PROBLEMS_DOCK.dock ? problemsDockSize() : keptDockShare(layoutId, dock) ?? dockSizesByLayout()[layoutId]?.[dock.id] ?? dock.size;

  /** Side docks that fold by themselves because the middle got too narrow to read. The right one
   *  goes first. Only the window's width decides: a dock dragged wide by hand folds nothing. */
  const foldedForRoom = createMemo<string[]>(on(() => [
    shellDimensions().width, state.activeLayoutId, preferencesLoaded(), mainAreaVisible(), dockAreas().map(({ dock }) => dock.id).join(),
  ], () => {
    const layoutId = state.activeLayoutId ?? FALLBACK_LAYOUT_KEY;
    const width = shellDimensions().width;
    if (width <= 0 || !mainAreaVisible()) return [];
    const sides = (["right", "left"] as const).flatMap((side) => dockAreas().filter(({ dock }) => dock.side === side));
    return docksToFold(width, sides.map(({ dock }) => ({
      id: dock.id,
      width: effectiveDockSize(layoutId, dock) * width,
      folded: isDockFoldedByHand(layoutId, dock.id),
    })), stripWidth());
  }));
  createEffect(() => {
    const narrow = foldedForRoom();
    setKeptOpen((kept) => [...kept].every((id) => narrow.includes(id)) ? kept : new Set([...kept].filter((id) => narrow.includes(id))));
  });

  const setDockSize = (layoutId: string, dockId: string, size: number) => {
    if (dockId === PROBLEMS_DOCK.dock.id) {
      setProblemsDockSize(size);
      return;
    }
    const dock = declaredDockAreas().find((area) => area.dock.id === dockId)?.dock;
    if (dock && keptDockShare(layoutId, dock) !== null) {
      const axis = dockAxis(dock);
      setKeptSize(dockId, { [axis]: Math.max(20, Math.round(size * shellDimensions()[axis])) });
      return;
    }
    setDockSizesByLayout((current) => ({
      ...current,
      [layoutId]: { ...(current[layoutId] ?? {}), [dockId]: size },
    }));
  };

  const cancelLayoutWrite = () => {
    if (layoutWriteTimer !== undefined) clearTimeout(layoutWriteTimer);
    layoutWriteTimer = undefined;
    layoutWriteMove = undefined;
    layoutWriteResize = undefined;
  };

  const enqueueLayoutWrite = (write: PendingLayoutWrite) => {
    const { dock, cause: writeCause, areaId: writeAreaId, layoutId, vaultKey } = write;
    layoutWriteQueue = layoutWriteQueue.catch(() => undefined).then(async () => {
      if (
        state.vaultKey !== vaultKey ||
        state.activeLayoutId !== layoutId ||
        (state.readOnly && writeCause === "move")
      ) return;
      const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
      if (!document || appliedLayoutKey !== `layout:${layoutId}` || document.hash !== appliedLayoutHash) return;

      if (writeCause === "resize" && writeAreaId === null) {
        for (const [areaId, areaApi] of Object.entries(areaApis())) {
          const expected = areaId === "root"
            ? activeLayoutProjection
            : declaredDockAreas().find((area) => area.dock.id === areaId)?.layout ?? null;
          if (!expected) continue;
          const capture = captureLayoutWeights(
            document,
            expected,
            areaPicture(areaId, areaApi),
            areaId,
            untrack(splitWeightsByLayout)[layoutId] ?? {},
          );
          if (!capture.ok) {
            setState("notice", capture.diagnostic.message);
            continue;
          }
          if (capture.changed) {
            setSplitWeightsByLayout((current) => ({ ...current, [layoutId]: capture.weights }));
          }
        }
        return;
      }

      const areaId = writeAreaId ?? "root";
      const expected = areaId === "root"
        ? activeLayoutProjection
        : declaredDockAreas().find((area) => area.dock.id === areaId)?.layout ?? null;
      if (!expected) return;
      const snapshot = areaPicture(areaId, dock);
      if (writeCause === "resize") {
        const capture = captureLayoutWeights(
          document,
          expected,
          snapshot,
          areaId,
          untrack(splitWeightsByLayout)[layoutId] ?? {},
        );
        if (!capture.ok) {
          setState("notice", capture.diagnostic.message);
          return;
        }
        if (capture.changed) {
          setSplitWeightsByLayout((current) => ({ ...current, [layoutId]: capture.weights }));
        }
        return;
      }

      if (state.readOnly || document.read_only) return;

      const capture = captureLayoutPanelMoves(document, expected, snapshot, areaId);
      if (!capture.ok) {
        setState("notice", capture.diagnostic.message);
        const restored = projectLayoutAreas(
          document,
          shellDimensions().width,
          shellDimensions().height,
          untrack(activeTabsByLayout)[layoutId] ?? {},
          untrack(splitWeightsByLayout)[layoutId] ?? {},
          untrack(dockSizesByLayout)[layoutId] ?? {},
        );
        if (restored.ok) {
          const areaLayout = areaId === "root"
            ? restored.main
            : restored.docks.find((area) => area.dock.id === areaId)?.layout;
          if (areaLayout) {
            dock.fromJSON(areaLayout, { reuseExistingPanels: false });
            if (areaId === "root") {
              rememberActivePanels(dock);
              activeLayoutProjection = areaLayout;
            }
          }
        }
        return;
      }
      if (!capture.changed) return;

      try {
        const saved = await host.layoutSave({
          id: document.spec.id,
          raw: capture.raw,
          expected_hash: document.hash,
        });
        if (state.vaultKey !== vaultKey || state.activeLayoutId !== layoutId) return;
        const current = state.layoutRegistry;
        const currentDocument = current?.layouts.find((layout) => layout.spec.id === layoutId);
        if (!current || !currentDocument || currentDocument.hash !== document.hash) return;
        appliedLayoutHash = saved.hash;
        appliedShape = shapeOf(saved.raw);
        if (areaId === "root") activeLayoutProjection = snapshot;
        setState("layoutRegistry", {
          ...current,
          layouts: current.layouts.map((layout) => layout.spec.id === layoutId ? saved : layout),
        });
      } catch (error: unknown) {
        if (state.vaultKey === vaultKey && state.activeLayoutId === layoutId) {
          setState("notice", `The layout changed before its panel move could be saved: ${errorText(error)}`);
        }
      }
    });
  };

  const scheduleLayoutWrite = (dock: DockviewApi, cause: "resize" | "move" = "resize", areaId = "root") => {
    const layoutId = state.activeLayoutId;
    const vaultKey = state.vaultKey;
    if (!layoutId || !vaultKey || (state.readOnly && cause === "move")) {
      return;
    }
    // Filling the window stretches spaces for now only. Those are not sizes the person chose.
    if (cause === "resize" && (untrack(filledSpace) || performance.now() < sizesSettleAt)) return;

    const write: PendingLayoutWrite = { dock, cause, areaId, layoutId, vaultKey };
    if (cause === "move") {
      layoutWriteMove = write;
    } else if (layoutWriteResize) {
      layoutWriteResize = {
        ...write,
        areaId: layoutWriteResize.areaId === areaId ? areaId : null,
      };
    } else {
      layoutWriteResize = write;
    }
    if (layoutWriteTimer !== undefined) clearTimeout(layoutWriteTimer);
    layoutWriteTimer = setTimeout(() => {
      layoutWriteTimer = undefined;
      const move = layoutWriteMove;
      const resize = layoutWriteResize;
      layoutWriteMove = undefined;
      layoutWriteResize = undefined;
      if (move) enqueueLayoutWrite(move);
      if (resize) enqueueLayoutWrite(resize);
    }, 220);
  };

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const sequence = ++loadSequence;
    lastSavedSignature = null;
    setPreferencesLoaded(null);
    setActiveTabsByLayout({});
    setPanelViewsByLayout({});
    setFoldedDocksByLayout({});
    setFoldedSpacesByLayout({});
    setKeptSizesByLayout({});
    setDockSizesByLayout({});
    setSplitWeightsByLayout({});
    setAreaApis({});
    clearAreas();
    setState("workspaceStateLoadedFor", null);
    restoreSidebarState(280, false);
    if (!vaultKey) return;

    void host.workspaceStateRead().then((value) => {
      if (sequence !== loadSequence || state.vaultKey !== vaultKey) return;
      batch(() => {
        restoreSidebarState(value.sidebar_width, value.sidebar_hidden);
        setActiveTabsByLayout(value.active_tabs);
        setPanelViewsByLayout(value.panel_views);
        setFoldedDocksByLayout(value.folded_docks ?? {});
        setFoldedSpacesByLayout(value.folded_spaces ?? {});
        setKeptSizesByLayout(value.kept_sizes ?? {});
        setDockSizesByLayout(value.dock_sizes ?? {});
        setSplitWeightsByLayout(value.split_weights ?? {});
        setState("activeLayoutId", value.active_layout_id);
        lastSavedSignature = `${value.sidebar_width}:${value.sidebar_hidden ? 1 : 0}:${value.active_layout_id ?? ""}:${JSON.stringify(value.active_tabs)}:${JSON.stringify(value.panel_views)}:${JSON.stringify(value.folded_docks ?? {})}:${JSON.stringify(value.folded_spaces ?? {})}:${JSON.stringify(value.kept_sizes ?? {})}:${JSON.stringify(value.dock_sizes ?? {})}:${JSON.stringify(value.split_weights ?? {})}`;
        setPreferencesLoaded(vaultKey);
        setState("workspaceStateLoadedFor", vaultKey);
      });
    }).catch((error: unknown) => {
      if (sequence !== loadSequence || state.vaultKey !== vaultKey) return;
      setPreferencesLoaded(vaultKey);
      setState("workspaceStateLoadedFor", vaultKey);
      setState("error", `Workspace state could not be read: ${errorText(error)}`);
    });
  });

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const registry = state.layoutRegistry;
    const loadedFor = state.workspaceStateLoadedFor;
    const panelViews = panelViewsByLayout();
    const foldedDocks = foldedDocksByLayout();
    const foldedSpaces = foldedSpacesByLayout();
    const dockSizes = dockSizesByLayout();
    const splitWeights = splitWeightsByLayout();
    if (!vaultKey || loadedFor !== vaultKey || registry === null) return;
    const pruned = prunePanelPreferences(panelViews, registry);
    if (pruned !== panelViews) setPanelViewsByLayout(pruned);
    const prunedDocks = pruneFoldedDocks(foldedDocks, registry);
    if (prunedDocks !== foldedDocks) setFoldedDocksByLayout(prunedDocks);
    setFoldedSpacesByLayout(pruneFoldedSpaces(foldedSpaces, registry));
    setKeptSizesByLayout(pruneKeptSizes(keptSizesByLayout(), registry));
    const prunedDockSizes = pruneDockSizes(dockSizes, registry);
    if (prunedDockSizes !== dockSizes) setDockSizesByLayout(prunedDockSizes);
    const prunedSplitWeights = pruneSplitWeights(splitWeights, registry);
    if (prunedSplitWeights !== splitWeights) setSplitWeightsByLayout(prunedSplitWeights);
  });

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const registry = state.layoutRegistry;
    if (!vaultKey || state.workspaceStateLoadedFor !== vaultKey) {
      initialLayoutChoiceResolvedFor = null;
      return;
    }
    if (registry === null || initialLayoutChoiceResolvedFor === vaultKey) return;

    const storedId = state.activeLayoutId;
    const storedLayoutExists = storedId !== null && registry.layouts.some((layout) => layout.spec.id === storedId);
    const initialId = storedLayoutExists
      ? storedId
      : registry.layouts.length === 1
        ? registry.layouts[0].spec.id
        : null;

    initialLayoutChoiceResolvedFor = vaultKey;
    if (initialId !== storedId) setState("activeLayoutId", initialId);
  });

  createEffect(() => {
    const vaultKey = state.vaultKey;
    const width = sidebarWidth();
    const hidden = sidebarHidden();
    const activeLayoutId = state.activeLayoutId;
    const activeTabs = activeTabsByLayout();
    const panelViews = panelViewsByLayout();
    const foldedDocks = foldedDocksByLayout();
    const foldedSpaces = foldedSpacesByLayout();
    const dockSizes = dockSizesByLayout();
    const splitWeights = splitWeightsByLayout();
    if (!vaultKey || preferencesLoaded() !== vaultKey || lastSavedSignature === null) return;
    const serializedActiveTabs = JSON.stringify(activeTabs);
    const serializedPanelViews = JSON.stringify(panelViews);
    const serializedFoldedDocks = JSON.stringify(foldedDocks);
    const keptByLayout = keptSizesByLayout();
    const serializedFoldedSpaces = `${JSON.stringify(foldedSpaces)}:${JSON.stringify(keptByLayout)}`;
    const serializedDockSizes = JSON.stringify(dockSizes);
    const serializedSplitWeights = JSON.stringify(splitWeights);
    const signature = `${width}:${hidden ? 1 : 0}:${activeLayoutId ?? ""}:${serializedActiveTabs}:${serializedPanelViews}:${serializedFoldedDocks}:${serializedFoldedSpaces}:${serializedDockSizes}:${serializedSplitWeights}`;
    if (signature === lastSavedSignature) return;

    const value = {
      format_version: 4,
      sidebar_width: width,
      sidebar_hidden: hidden,
      active_layout_id: activeLayoutId,
      active_tabs: activeTabs,
      panel_views: panelViews,
      ...(Object.keys(foldedDocks).length ? { folded_docks: foldedDocks } : {}),
      ...(Object.keys(keptByLayout).length ? { kept_sizes: keptByLayout } : {}),
      ...(Object.keys(foldedSpaces).length ? { folded_spaces: foldedSpaces } : {}),
      ...(Object.keys(dockSizes).length ? { dock_sizes: dockSizes } : {}),
      ...(Object.keys(splitWeights).length ? { split_weights: splitWeights } : {}),
    };
    const timer = setTimeout(() => {
      if (state.vaultKey !== vaultKey || preferencesLoaded() !== vaultKey) return;
      saveQueue = saveQueue.catch(() => undefined).then(async () => {
        if (state.vaultKey !== vaultKey || preferencesLoaded() !== vaultKey) return;
        try {
          await host.workspaceStateWrite(vaultKey, value);
          if (state.vaultKey === vaultKey) lastSavedSignature = signature;
        } catch (error: unknown) {
          if (state.vaultKey === vaultKey) {
            setState("error", `Workspace state could not be saved: ${errorText(error)}`);
          }
        }
      });
    }, 200);
    onCleanup(() => clearTimeout(timer));
  });

  createEffect(() => {
    const dock = api();
    const selectedId = state.activeLayoutId;
    const registry = state.layoutRegistry;
    const dimensions = shellDimensions();
    if (!dock || !workspaceSized() || dimensions.width <= 0 || dimensions.height <= 0) return;
    // Wait for the saved sidebar width, fold state and active layout, so the docks open once at
    // their saved size instead of at the default size and then jumping. The read settles on
    // failure too, so the code fallback always appears.
    const openVault = state.vaultKey;
    if (openVault && state.workspaceStateLoadedFor !== openVault) return;

    // Until the registry is known the code fallback stands in, as it did before state loaded.
    if (selectedId === null || !registry) {
      cancelLayoutWrite();
      activeLayoutProjection = null;
      setMainAreaVisible(true);
      const projection = projectLayoutAreas(
        fallbackLayoutDocument(untrack(() => fallbackDockSize(dimensions.width))),
        dimensions.width,
        dimensions.height,
      );
      if (!projection.ok) {
        clearAreas();
        setState("error", `The code fallback could not be projected: ${projection.diagnostic.message}`);
        return;
      }
      try {
        if (fallbackLayout && (appliedLayoutKey !== FALLBACK_LAYOUT_KEY || !dock.getPanel(NOTE_PANEL))) {
          dock.fromJSON(fallbackLayout, { reuseExistingPanels: false });
        }
        rememberActivePanels(dock);
        appliedLayoutKey = FALLBACK_LAYOUT_KEY;
        appliedLayoutHash = null;
        appliedShape = null;
        showAreas(projection);
      } catch (error: unknown) {
        clearAreas();
        setState("error", `The code fallback could not be restored: ${errorText(error)}`);
      }
      return;
    }
    if (!registry) return;
    const key = `layout:${selectedId}`;
    const document = registry.layouts.find((layout) => layout.spec.id === selectedId);
    if (!document) {
      cancelLayoutWrite();
      activeLayoutProjection = null;
      setMainAreaVisible(true);
      clearAreas();
      setState("notice", "The selected layout is no longer available. The code fallback is active.");
      setState("activeLayoutId", null);
      return;
    }
    if (appliedLayoutKey === key && appliedLayoutHash === document.hash) return;
    const shape = shapeOf(document.raw);
    if (appliedLayoutKey === key && appliedShape?.plain === shape.plain && appliedShape.whole !== shape.whole) {
      // Only looks or lines changed. The panels stay as they are, with their cursors and scrolling.
      appliedLayoutHash = document.hash;
      appliedShape = shape;
      return;
    }

    cancelLayoutWrite();
    activeLayoutProjection = null;
    const projection = projectLayoutAreas(
      document,
      dimensions.width,
      dimensions.height,
      untrack(activeTabsByLayout)[selectedId] ?? {},
      untrack(splitWeightsByLayout)[selectedId] ?? {},
      untrack(dockSizesByLayout)[selectedId] ?? {},
    );
    if (!projection.ok) {
      setMainAreaVisible(true);
      clearAreas();
      setState("notice", projection.diagnostic.message);
      setState("activeLayoutId", null);
      return;
    }
    try {
      if (projection.main) {
        setMainAreaVisible(true);
        dock.fromJSON(projection.main, { reuseExistingPanels: false });
        rememberActivePanels(dock);
      } else {
        dock.clear();
        invalidateActivePanelTransitions();
        activePanelsByGroup.clear();
        setMainAreaVisible(false);
      }
      appliedLayoutKey = key;
      appliedLayoutHash = document.hash;
      appliedShape = shape;
      activeLayoutProjection = projection.main;
      showAreas(projection);
      if (projection.diagnostics.length > 0) {
        setState("notice", projection.diagnostics[0].message);
      }
    } catch (error: unknown) {
      activeLayoutProjection = null;
      setMainAreaVisible(true);
      clearAreas();
      setState("notice", `The selected layout could not be restored: ${errorText(error)}`);
      setState("activeLayoutId", null);
    }
  });

  /** "Show problems": the panel the layout already has, or one added to the right dock. */
  const holding = (panelId: string | undefined) => panelId
    ? Object.entries(areaApis()).find(([, areaApi]) => areaApi.getPanel(panelId))
    : undefined;
  const bringForward = ([areaId, areaApi]: NonNullable<ReturnType<typeof holding>>, panelId: string) => {
    const filled = filledSpace();
    if (filled && areaApi.getPanel(panelId)?.group.id !== filled.groupId) showAll();
    if (areaId !== "root") setDockFolded(state.activeLayoutId ?? FALLBACK_LAYOUT_KEY, areaId, false);
    const layoutId = state.activeLayoutId;
    const group = areaApi.getPanel(panelId)?.group;
    if (layoutId && group) setSpaceFolded(layoutId, group.id, false);
    areaApi.getPanel(panelId)?.api.setActive();
  };
  /** The space a request is about: the one with this panel, or else the one used last. */
  const askedSpace = (event: Event) => {
    const asked = (event as CustomEvent<{ panelId?: string }>).detail?.panelId;
    const found = asked ? holding(asked) : Object.entries(areaApis()).find(([areaId]) => areaId === lastFocusedArea);
    const panel = asked ? found?.[1].getPanel(asked) : found?.[1].activePanel;
    return found && panel ? { areaId: found[0], areaApi: found[1], panel } : null;
  };
  const onFold = (event: Event) => {
    const space = askedSpace(event);
    if (!space) return;
    showAll();
    const layoutId = state.activeLayoutId;
    const { areaId, areaApi, panel } = space;
    const folded = foldedSpaces();
    if (layoutId && folded.includes(panel.group.id)) {
      setSpaceFolded(layoutId, panel.group.id, false);
    } else if (layoutId && foldable(areaApi.toJSON(), [...folded, panel.group.id]).includes(panel.group.id)) {
      setSpaceFolded(layoutId, panel.group.id, true);
      panel.group.element.querySelector<HTMLElement>(".dv-active-tab")?.focus();
    } else if (areaId !== "root") {
      setDockFolded(layoutId ?? FALLBACK_LAYOUT_KEY, areaId, true);
    } else {
      setState("notice", "This space stays open: nothing beside it could take its room.");
    }
  };
  /** A strip opens when any name on it is chosen. */
  const openStrip = (event: MouseEvent | KeyboardEvent) => {
    if (event instanceof KeyboardEvent && event.key !== "Enter" && event.key !== " ") return;
    // Only its names: the button that folded it is inside the same space.
    const strip = (event.target as Element).closest(".dv-tabs-and-actions-container")?.closest(`.${FOLDED_CLASS}`);
    const layoutId = state.activeLayoutId;
    if (!strip || !layoutId) return;
    for (const areaApi of Object.values(areaApis())) {
      const group = areaApi.groups.find((candidate) => (candidate as unknown as { element: Element }).element === strip);
      if (group) setSpaceFolded(layoutId, group.id, false);
    }
  };
  /** Brings a panel of a floating piece to the front, if one is of this kind. */
  const showFloating = (component: string) => {
    const layoutId = state.activeLayoutId;
    for (const piece of floatingPieces()) {
      const tab = piece.tabs.find((each) => each.component === component);
      if (!tab || !layoutId) continue;
      showAll();
      recordActiveTab(layoutId, piece.id, tab.id);
      return piece.id;
    }
  };
  const floatingPlace = (pieceId: string) => state.layoutRegistry?.layouts
    .find((layout) => layout.spec.id === state.activeLayoutId)?.spec.floating?.find((piece) => piece.root.id === pieceId)?.place;
  /** Brings a panel the layout holds to the front. The asker learns that there was one. */
  const onShowPanel = (event: Event) => {
    const kind = (event as CustomEvent<{ kind?: string }>).detail?.kind;
    if (!kind) return;
    for (const layout of [activeLayoutProjection, ...declaredDockAreas().map((area) => area.layout)]) {
      const panelId = findPanel(layout, kind);
      const found = holding(panelId);
      if (!found) continue;
      bringForward(found, panelId!);
      event.preventDefault();
      return;
    }
    if (showFloating(kind)) event.preventDefault();
  };
  /** The area used last, so a command from the palette still knows which space is meant. */
  let lastFocusedArea = "root";
  const showAll = () => {
    const filled = filledSpace();
    if (!filled) return;
    sizesSettleAt = performance.now() + 300;
    setFilledSpace(null);
    const areaApi = areaApis()[filled.areaId];
    if (!areaApi) return;
    // The area takes its usual size first, so the other spaces come back exactly as wide as they were.
    const area = filled.areaId === "root" ? root : [...shell.querySelectorAll<HTMLElement>("[data-dock-id]")]
      .find((dock) => dock.dataset.dockId === filled.areaId)?.querySelector(".workspace-dock-root");
    if (area && area.clientWidth > 0 && area.clientHeight > 0) areaApi.layout(area.clientWidth, area.clientHeight);
    areaApi.exitMaximizedGroup();
    if (area && area.clientWidth > 0 && area.clientHeight > 0) areaSizes.get(filled.areaId)?.layout(area.clientWidth, area.clientHeight);
  };
  const onFill = (event: Event) => {
    if (filledSpace()) {
      showAll();
      return;
    }
    const space = askedSpace(event);
    if (!space) return;
    bringForward([space.areaId, space.areaApi], space.panel.id);
    space.panel.api.maximize();
    setFilledSpace({ areaId: space.areaId, groupId: space.panel.group.id });
  };
  // Another layout, or a change to this one, starts with every space on screen.
  createEffect(on(
    () => [state.vaultKey, state.activeLayoutId, state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId)?.hash, arrangeOpen()],
    showAll,
    { defer: true },
  ));

  const showProblems = () => {
    const floating = showFloating("diagnostics");
    if (floating) {
      shell.querySelector<HTMLElement>(`[data-space-id="${floating}"] .problems-panel-filters [aria-pressed=true]`)?.focus();
      return;
    }
    let panelId = findProblems(activeLayoutProjection)
      ?? declaredDockAreas().map(({ layout }) => findProblems(layout)).find(Boolean);
    let found = holding(panelId);
    if (!found) {
      panelId = PROBLEMS_PANEL;
      found = holding(panelId);
      if (!found) {
        // Off first, so a tab the person closed is added again.
        setProblemsShown(false);
        setProblemsShown(true);
        found = holding(panelId);
      }
    }
    if (!found) return;
    bringForward(found, panelId!);
    shell.querySelector<HTMLElement>(".problems-panel-filters [aria-pressed=true]")?.focus();
  };

  onMount(() => {
    const detachTransitionRoot = attachWorkspaceTransitionRoot(shell);
    const onToggleDock = (event: Event) => {
      const detail = (event as CustomEvent<{ layoutId?: string; dockId?: string }>).detail;
      const layoutId = detail?.layoutId;
      const dockId = detail?.dockId;
      if (!layoutId || !dockId || state.activeLayoutId !== layoutId) return;
      const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
      if (!document?.spec.docks.some((dock) => dock.id === dockId)) return;
      skipWorkspaceTransition();
      setDockFolded(layoutId, dockId, !isDockFolded(layoutId, dockId));
    };
    const onForgetSizes = (event: Event) => {
      const layoutId = (event as CustomEvent<{ layoutId?: string }>).detail?.layoutId;
      if (!layoutId) return;
      cancelLayoutWrite();
      const without = <T,>(current: Record<string, T>) => {
        if (!(layoutId in current)) return current;
        const { [layoutId]: _gone, ...rest } = current;
        return rest;
      };
      setSplitWeightsByLayout(without);
      setDockSizesByLayout(without);
      // A space is named by where it is, so a redrawn layout could fold another one.
      setFoldedSpacesByLayout(without);
      setKeptSizesByLayout(without);
    };
    window.addEventListener("workspace:toggle-dock", onToggleDock);
    window.addEventListener("workspace:forget-sizes", onForgetSizes);
    window.addEventListener("problems:show", showProblems);
    window.addEventListener("panel:show", onShowPanel);
    window.addEventListener("workspace:fill", onFill);
    window.addEventListener("workspace:fold", onFold);
    const dock = createDockview(root, {
      proportionalLayout: true,
      theme,
      createComponent: createComponentFor("root"),
      createGroupDragGhostComponent: createPanelGroupDragGhost,
    });
    const detachSplitKeyboardResize = installSplitKeyboardResize(root, () => scheduleLayoutWrite(dock));
    registerAreaApi("root", dock);
    dock.addPanel({
      id: NOTE_PANEL,
      component: NOTE_COMPONENT,
      title: "Note",
      params: { followFocus: false },
    });
    rememberActivePanels(dock);
    fallbackLayout = dock.toJSON();

    let initialized = false;
    let appliedWidth = -1;
    let appliedHeight = -1;
    const applyInitialSize = () => {
      const width = root.clientWidth;
      const height = root.clientHeight;
      const shellWidth = Math.max(shell.clientWidth, width);
      const shellHeight = Math.max(shell.clientHeight, height);
      const shellSize = untrack(shellDimensions);
      if (shellSize.width !== shellWidth || shellSize.height !== shellHeight) {
        setShellDimensions({ width: shellWidth, height: shellHeight });
      }
      if (width <= 0 || height <= 0) {
        appliedWidth = -1;
        appliedHeight = -1;
        return;
      }
      if (initialized && width === appliedWidth && height === appliedHeight) return;
      appliedWidth = width;
      appliedHeight = height;
      (areaSizes.get("root") ?? dock).layout(width, height);
      if (initialized) return;
      initialized = true;
      fallbackLayout = dock.toJSON();
      setWorkspaceSized(true);
    };
    // The callback only schedules: laying out the dock inside it resizes what it observes.
    const resizeFrame = frameTask(applyInitialSize);
    const resizeObserver = new ResizeObserver(resizeFrame.schedule);
    resizeObserver.observe(root);
    applyInitialSize();

    const updateWidth = (event: { reasons: ReadonlySet<string> }) => {
      nameTabs(root);
      if (!event.reasons.has("geometry")) return;
      if (state.activeLayoutId === null) return;
      scheduleLayoutWrite(dock);
    };
    const layoutListener = dock.onDidLayoutChange(updateWidth);
    const panelMoveListener = dock.onDidMovePanel(({ panel, to }) => {
      if (state.activeLayoutId !== null) {
        const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId);
        const targetLabel = document && layoutMoveTargets(document, panel.id)
          .find((target) => target.areaId === "root" && target.groupId === to.id)?.label;
        setState("notice", targetLabel
          ? `Moved ${panel.title ?? panel.id} to ${targetLabel}.`
          : `Moved ${panel.title ?? panel.id}.`);
        scheduleLayoutWrite(dock, "move");
      }
    });
    let keyboardTabSelection = false;
    const onTabKeyDown = (event: KeyboardEvent) => {
      if (!(event.target instanceof Element)) return;
      const tab = event.target.closest<HTMLElement>(".dv-tab");
      if (!tab) return;
      keyboardTabSelection = true;
      if (event.key !== "Enter" && event.key !== " ") return;
      const panelId = tab.dataset.tabPanelId;
      const panel = panelId ? dock.getPanel(panelId) : undefined;
      if (!panel) return;
      nextActivePanelRevision(panel.group.id);
      skipWorkspaceTransition();
    };
    const onTabClick = (event: MouseEvent) => {
      if (event.detail !== 0 || !(event.target instanceof Element) || !event.target.closest(".dv-tab")) return;
      keyboardTabSelection = true;
      queueMicrotask(() => { keyboardTabSelection = false; });
    };
    const clearKeyboardTabSelection = () => { keyboardTabSelection = false; };
    const onTabKeyUp = () => { queueMicrotask(clearKeyboardTabSelection); };
    root.addEventListener("keydown", onTabKeyDown, true);
    root.addEventListener("click", onTabClick, true);
    window.addEventListener("keyup", onTabKeyUp, true);
    window.addEventListener("blur", clearKeyboardTabSelection);
    const activePanelListener = dock.onDidActivePanelChange(({ panel, origin }) => {
      if (!panel) return;
      const groupId = panel.group.id;
      const previousPanelId = activePanelsByGroup.get(groupId);
      if (origin !== "user") {
        activePanelsByGroup.set(groupId, panel.id);
        return;
      }
      const update = (activePanel = panel) => {
        const layoutId = state.activeLayoutId;
        if (!layoutId) return;
        const currentDocument = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
        if (lastSavedSignature !== null
          && currentDocument
          && hasDeclaredTabPanel(currentDocument.spec.root, activePanel.group.id, activePanel.id)) {
          recordActiveTab(layoutId, activePanel.group.id, activePanel.id);
        }
      };
      if (keyboardTabSelection) {
        nextActivePanelRevision(groupId);
        activePanelsByGroup.set(groupId, panel.id);
        skipWorkspaceTransition();
        update();
        return;
      }
      const previousPanel = previousPanelId ? dock.getPanel(previousPanelId) : undefined;
      if (!previousPanel || previousPanel.group.id !== groupId || previousPanel.id === panel.id) {
        nextActivePanelRevision(groupId);
        activePanelsByGroup.set(groupId, panel.id);
        update();
        return;
      }
      const revision = nextActivePanelRevision(groupId);
      previousPanel.api.setActive();
      runWorkspaceTransition(() => {
        if (activePanelRevisionsByGroup.get(groupId) !== revision) return;
        const activePanel = dock.getPanel(panel.id);
        if (!activePanel || activePanel.group.id !== groupId) return;
        activePanel.api.setActive();
        activePanelsByGroup.set(groupId, activePanel.id);
        update(activePanel);
      });
    });
    // Dockview closes a focused tab on Delete, and the fallback cannot reopen a panel.
    const onTabCloseKey = (event: KeyboardEvent) => {
      if (!fallbackProtected() || (event.key !== "Delete" && event.key !== "Backspace")) return;
      if (!(event.target instanceof Element) || !event.target.closest(".dv-tab")) return;
      event.preventDefault();
      event.stopPropagation();
    };
    shell.addEventListener("keydown", onTabCloseKey, true);
    setApi(dock);

    onCleanup(() => {
      detachTransitionRoot();
      detachSplitKeyboardResize();
      window.removeEventListener("workspace:toggle-dock", onToggleDock);
      window.removeEventListener("workspace:forget-sizes", onForgetSizes);
      window.removeEventListener("problems:show", showProblems);
      window.removeEventListener("panel:show", onShowPanel);
      window.removeEventListener("workspace:fill", onFill);
      window.removeEventListener("workspace:fold", onFold);
      setFilledSpace(null);
      cancelLayoutWrite();
      registerAreaApi("root", null);
      root.removeEventListener("keydown", onTabKeyDown, true);
      root.removeEventListener("click", onTabClick, true);
      window.removeEventListener("keyup", onTabKeyUp, true);
      window.removeEventListener("blur", clearKeyboardTabSelection);
      shell.removeEventListener("keydown", onTabCloseKey, true);
      resizeObserver.disconnect();
      resizeFrame.cancel();
      layoutListener.dispose();
      panelMoveListener.dispose();
      activePanelListener.dispose();
      dock.dispose();
    });
  });

  const activeDockDocument = () => state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId);
  const dockTrack = (side: LayoutDock["side"]) => {
    const layoutId = state.activeLayoutId ?? FALLBACK_LAYOUT_KEY;
    const dock = dockAreas().find((area) => area.dock.side === side)?.dock;
    if (!dock) return "0px";
    const filled = filledSpace();
    if (filled) return filled.areaId === dock.id ? "100%" : "0px";
    if (isDockFolded(layoutId, dock.id)) return "var(--dock-strip-size)";
    return `${effectiveDockSize(layoutId, dock) * 100}%`;
  };
  /** Whether another area fills the window, so this one is out of sight. */
  const isAway = (areaId: string) => filledSpace() !== null && filledSpace()!.areaId !== areaId;
  const renderDockArea = (area: DockAreaProjection) => {
    const layoutId = state.activeLayoutId ?? FALLBACK_LAYOUT_KEY;
    return (
      <DockArea
        dock={area.dock}
        layout={area.dock.side === "right" && problemsShown() ? withProblems(area.layout) : area.layout}
        folded={isDockFolded(layoutId, area.dock.id)}
        away={isAway(area.dock.id)}
        size={effectiveDockSize(layoutId, area.dock)}
        maximumSize={maximumDockSize(layoutId, area.dock)}
        workspaceWidth={shellDimensions().width}
        workspaceHeight={shellDimensions().height}
        createComponent={createComponentFor(area.dock.id)}
        onApi={registerAreaApi}
        onFoldChange={(dockId, folded) => setDockFolded(layoutId, dockId, folded)}
        onSizeChange={(dockId, size) => {
          if (layoutId !== FALLBACK_LAYOUT_KEY || state.activeLayoutId !== null) {
            setDockSize(layoutId, dockId, size);
          } else {
            const currentSizes = fallbackDockTrackSizes();
            const maximumCombinedShare = 1 - FALLBACK_EDITOR_MINIMUM_SHARE;
            const nextSizes = dockId === "left"
              ? { left: Math.min(size, maximumCombinedShare - currentSizes.right), right: currentSizes.right }
              : { left: currentSizes.left, right: Math.min(size, maximumCombinedShare - currentSizes.left) };
            storeSidebarWidth(nextSizes.left * shellDimensions().width);
            const rightDock = dockAreas().find(({ dock }) => dock.side === "right")?.dock;
            if (rightDock) {
              setFallbackDockSizes((current) => ({ ...current, [rightDock.id]: nextSizes.right }));
            }
          }
        }}
        onActivePanel={(_, groupId, panelId) => recordActiveTab(layoutId, groupId, panelId)}
        onDropPanel={(panelId, dockId, groupId) => moveDroppedPanel(panelId, dockId, groupId)}
        onChanged={(dockId, areaApi, cause, movedPanel) => {
          if (cause === "move" && movedPanel) {
            const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId);
            const targetLabel = document && layoutMoveTargets(document, movedPanel.id)
              .find((target) => target.areaId === dockId && target.groupId === movedPanel.groupId)?.label;
            setState("notice", targetLabel
              ? `Moved ${movedPanel.name} to ${targetLabel}.`
              : `Moved ${movedPanel.name}.`);
          }
          scheduleLayoutWrite(areaApi, cause, dockId);
        }}
        onDiagnostic={(message) => setState("notice", message)}
      />
    );
  };

  return (
    <div
      class="workspace workspace-shell"
      aria-label="Workspace"
      data-fallback={fallbackProtected() ? "" : undefined}
      data-layout={state.activeLayoutId ?? undefined}
      data-note-bar={activeLayout()?.spec.note_bar_hidden ? "hidden" : undefined}
      inert={arrangeOpen()}
      ref={shell}
      onClick={openStrip}
      onKeyDown={openStrip}
      onFocusIn={(event) => { lastFocusedArea = event.target.closest<HTMLElement>("[data-dock-id]")?.dataset.dockId ?? "root"; }}
      style={{
        "grid-template-columns": `${dockTrack("left")} minmax(0, 1fr) ${dockTrack("right")}`,
        "grid-template-rows": `${dockTrack("top")} minmax(0, 1fr) ${dockTrack("bottom")}`,
        "grid-template-areas": '"left top right" "left main right" "left bottom right"',
      }}
    >
      <For each={dockAreas().filter(({ dock }) => dock.side === "top")}>{renderDockArea}</For>
      <For each={dockAreas().filter(({ dock }) => dock.side === "left")}>{renderDockArea}</For>
      <div
        class="workspace-main"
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
        place={floatingPlace}
        chosen={activeTabsByLayout()[state.activeLayoutId ?? ""] ?? {}}
        onTab={(pieceId, panelId) => state.activeLayoutId && recordActiveTab(state.activeLayoutId, pieceId, panelId)}
        create={createComponentFor("floating")}
        away={filledSpace() !== null}
      />
    </div>
  );
}
