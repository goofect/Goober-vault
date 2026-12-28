import { createEffect, createMemo, createSignal, on, type Accessor, type Setter } from "solid-js";
import type { LayoutDock } from "../../../host";
import { state } from "../../../state/vault";
import { setSidebarHidden, sidebarHidden } from "../../sidebar/sidebarState";
import { docksToFold, middleNeeded } from "../dockRoom";
import { FALLBACK_LAYOUT_KEY } from "../fallbackLayout";
import type { Keep } from "../fitSizes";
import { activeLayout } from "../layoutSetting";
import type { DockAreaProjection } from "../layoutProjection";
import { PROBLEMS_DOCK } from "../problemsDock";
import { fallbackDockSize, FALLBACK_EDITOR_MINIMUM_SHARE } from "./constants";
import type { SavedState } from "./savedState";

/** How wide or high each side dock is, and whether it is folded to a strip. */
export function createDocks(deps: {
  shell: () => HTMLDivElement;
  saved: SavedState;
  dockAreas: () => DockAreaProjection[];
  declaredDockAreas: Accessor<DockAreaProjection[]>;
  shellDimensions: Accessor<{ width: number; height: number }>;
  mainAreaVisible: Accessor<boolean>;
  setProblemsShown: Setter<boolean>;
  setKeptSize: (id: string, keep: Keep) => void;
}) {
  const { shell, saved, dockAreas, declaredDockAreas, shellDimensions, mainAreaVisible, setProblemsShown, setKeptSize } = deps;
  const { preferencesLoaded, foldedDocksByLayout, setFoldedDocksByLayout, keptSizesByLayout, dockSizesByLayout, setDockSizesByLayout } = saved;
  const [problemsDockSize, setProblemsDockSize] = createSignal(PROBLEMS_DOCK.dock.size);
  const [fallbackDockSizes, setFallbackDockSizes] = createSignal<Record<string, number>>({});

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
        shell().querySelector<HTMLElement>("[data-part=main] .dv-active-tab")?.focus();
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

  /** Side docks that fold by themselves because the middle got too narrow to read, or to share
   *  between the spaces side by side. The right one goes first. Only the window's width and the
   *  layout decide: a dock dragged wide by hand folds nothing. */
  const needed = createMemo(() => middleNeeded(state.activeLayoutId === null ? null : activeLayout()?.spec.root));
  const foldedForRoom = createMemo<string[]>(on(() => [
    shellDimensions().width, state.activeLayoutId, preferencesLoaded(), mainAreaVisible(), dockAreas().map(({ dock }) => dock.id).join(), needed(),
  ], () => {
    const layoutId = state.activeLayoutId ?? FALLBACK_LAYOUT_KEY;
    const width = shellDimensions().width;
    if (width <= 0 || !mainAreaVisible()) return [];
    const sides = (["right", "left"] as const).flatMap((side) => dockAreas().filter(({ dock }) => dock.side === side));
    return docksToFold(width, sides.map(({ dock }) => ({
      id: dock.id,
      width: effectiveDockSize(layoutId, dock) * width,
      folded: isDockFoldedByHand(layoutId, dock.id),
    })), stripWidth(), needed());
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

  return { fallbackDockTrackSizes, maximumDockSize, setFallbackDockSizes, isDockFolded, setDockFolded, stripWidth, effectiveDockSize, setDockSize };
}

export type Docks = ReturnType<typeof createDocks>;
