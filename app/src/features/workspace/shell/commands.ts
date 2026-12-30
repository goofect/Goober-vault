import type { DockviewApi } from "dockview";
import { createEffect, on, type Accessor, type Setter } from "solid-js";
import { setState, state } from "../../../state/vault";
import { arrangeOpen } from "../../arrange/arrangeState";
import { FALLBACK_LAYOUT_KEY } from "../fallbackLayout";
import { openMenu, type MenuItem } from "../../file-tree/ContextMenu";
import { FillIcon, FoldIcon, StyleIcon, UndoIcon, UnfillIcon } from "../../icons";
import { styleSpace } from "../../looks/looks";
import { filledSpace, setFilledSpace, toggleFill, toggleFold } from "../filledSpace";
import type { DockAreaProjection, FloatingProjection } from "../layoutProjection";
import { panelsClosed, reopenPanels } from "../panelsOnScreen";
import { findPanel, findProblems, PROBLEMS_PANEL } from "../problemsDock";
import { FOLDED, foldable } from "../spaceSizes";
import type { Applied, Timing } from "./applied";
import type { Docks } from "./docks";
import type { SavedState } from "./savedState";
import type { Spaces } from "./spaces";

/** Where the web view's or the content's own right-click menu is the useful one. */
const KEEPS_ITS_MENU = "input, textarea, select, [contenteditable]:not([contenteditable='false']), .cm-editor, a[href], img, video, audio";

/** What the rest of the app asks of the spaces: show a panel or Problems, fold, fill the window. */
export function createSpaceCommands(deps: {
  shell: () => HTMLDivElement;
  root: () => HTMLDivElement;
  saved: SavedState;
  spaces: Spaces;
  docks: Docks;
  applied: Applied;
  timing: Timing;
  areaApis: Accessor<Record<string, DockviewApi>>;
  declaredDockAreas: Accessor<DockAreaProjection[]>;
  /** Every dock on screen, the one made for Problems included. */
  dockAreas: Accessor<DockAreaProjection[]>;
  floatingPieces: Accessor<FloatingProjection[]>;
  setProblemsShown: Setter<boolean>;
  redraw: () => void;
}) {
  const { shell, root, applied, timing, areaApis, declaredDockAreas, dockAreas, floatingPieces, setProblemsShown, redraw } = deps;
  const { recordActiveTab } = deps.saved;
  const { areaSizes, foldedSpaces, setSpaceFolded } = deps.spaces;
  const { isDockFolded, setDockFolded } = deps.docks;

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
    const found = asked ? holding(asked) : Object.entries(areaApis()).find(([areaId]) => areaId === focus.area);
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
  const onSide = (event: Event) => {
    const side = (event as CustomEvent<{ side: "left" | "right" | "bottom" }>).detail.side;
    const area = dockAreas().find(({ dock }) => dock.side === side);
    if (!area) {
      setState("notice", `This layout has nothing ${side === "bottom" ? "along the bottom" : `on the ${side}`}.`);
      return;
    }
    showAll();
    const layoutId = state.activeLayoutId ?? FALLBACK_LAYOUT_KEY;
    setDockFolded(layoutId, area.dock.id, !isDockFolded(layoutId, area.dock.id));
  };
  /** A right click on a space's tabs, buttons or background offers what its buttons do
   * (REQ-WRK-54). Text, links, pictures and anything with a menu of its own keep theirs. */
  const onSpaceMenu = (event: MouseEvent) => {
    const target = event.target as HTMLElement;
    if (event.defaultPrevented || target.closest(KEEPS_ITS_MENU) || window.getSelection()?.toString()) return;
    const group = Object.values(areaApis()).flatMap((areaApi) => areaApi.groups)
      .find((candidate) => (candidate as unknown as { element: HTMLElement }).element.contains(target));
    const panelId = group?.activePanel?.id;
    const spaceId = target.closest<HTMLElement>("[data-part='space']")?.dataset.spaceId;
    const folded = group !== undefined && foldedSpaces().includes(group.id);
    const items: MenuItem[] = !panelId ? [] : [
      { label: filledSpace() ? "Show all spaces" : "Fill the window", icon: filledSpace() ? UnfillIcon : FillIcon, run: () => toggleFill(panelId) },
      { label: folded ? "Open this space" : "Fold to a strip", icon: FoldIcon, run: () => toggleFold(panelId) },
      ...(state.readOnly ? [] : [{ label: "Style this space", icon: StyleIcon, run: () => styleSpace(spaceId) }]),
    ];
    if (panelsClosed()) items.push({ label: "Reopen closed panels", icon: UndoIcon, run: reopenPanels });
    if (items.length === 0) return;
    event.preventDefault();
    openMenu(event.clientX, event.clientY, items, target.closest<HTMLElement>("[tabindex], button"));
  };
  /** A strip opens when any name on it is chosen. */
  const openStrip = (event: MouseEvent | KeyboardEvent) => {
    if (event instanceof KeyboardEvent && event.key !== "Enter" && event.key !== " ") return;
    // Only its names: the button that folded it is inside the same space.
    const strip = (event.target as Element).closest(".dv-tabs-and-actions-container")?.closest(`[${FOLDED}]`);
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
    for (const layout of [applied.projection, ...declaredDockAreas().map((area) => area.layout)]) {
      const panelId = findPanel(layout, kind);
      const found = holding(panelId);
      if (!found) continue;
      bringForward(found, panelId!);
      event.preventDefault();
      return;
    }
    if (showFloating(kind)) event.preventDefault();
  };
  /** The asker learns that the layout has a panel its area no longer holds. */
  const onPanelsClosed = (event: Event) => {
    const gone = (areaId: string, layout: Applied["projection"]) =>
      Object.keys(layout?.panels ?? {}).some((panelId) => !areaApis()[areaId]?.getPanel(panelId));
    if (gone("root", applied.projection) || declaredDockAreas().some(({ dock, layout }) => gone(dock.id, layout))) event.preventDefault();
  };
  const onReopen = () => {
    showAll();
    redraw();
  };
  /** The area used last, so a command from the palette still knows which space is meant. */
  const focus = { area: "root" };
  const showAll = () => {
    const filled = filledSpace();
    if (!filled) return;
    timing.sizesSettleAt = performance.now() + 300;
    setFilledSpace(null);
    const areaApi = areaApis()[filled.areaId];
    if (!areaApi) return;
    // The area takes its usual size first, so the other spaces come back exactly as wide as they were.
    const area = filled.areaId === "root" ? root() : [...shell().querySelectorAll<HTMLElement>("[data-dock-id]")]
      .find((dock) => dock.dataset.dockId === filled.areaId)?.querySelector("[data-part=dock-root]");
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
      shell().querySelector<HTMLElement>(`[data-space-id="${floating}"] .problems-panel-filters [aria-pressed=true]`)?.focus();
      return;
    }
    let panelId = findProblems(applied.projection)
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
    shell().querySelector<HTMLElement>(".problems-panel-filters [aria-pressed=true]")?.focus();
  };

  /** Remembers the area used last. */
  const focusArea = (areaId: string) => { focus.area = areaId; };

  return { openStrip, onSpaceMenu, onFold, onSide, onShowPanel, onPanelsClosed, onReopen, onFill, showProblems, floatingPlace, focusArea };
}

export type SpaceCommands = ReturnType<typeof createSpaceCommands>;
