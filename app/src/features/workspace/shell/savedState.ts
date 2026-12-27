import { batch, createEffect, createSignal, onCleanup } from "solid-js";
import { errorText, host, type PanelViewState, type WorkspaceState } from "../../../host";
import { setState, state } from "../../../state/vault";
import { restoreSidebarState, sidebarHidden, sidebarWidth } from "../../sidebar/sidebarState";
import { FALLBACK_LAYOUT_KEY } from "../fallbackLayout";
import { PROBLEMS_PANEL } from "../problemsDock";
import type { PanelPreferenceReader, PanelPreferenceWriter } from "./panelContent";
import { panelPreferenceKey, pruneDockSizes, pruneFoldedDocks, pruneFoldedSpaces, pruneKeptSizes, prunePanelPreferences, pruneSplitWeights } from "./prune";

/** What this device remembers about the workspace, read when a folder opens and written back. */
export function createSavedState() {
  const [preferencesLoaded, setPreferencesLoaded] = createSignal<string | null>(null);
  const [activeTabsByLayout, setActiveTabsByLayout] = createSignal<Record<string, Record<string, string>>>({});
  const [panelViewsByLayout, setPanelViewsByLayout] = createSignal<WorkspaceState["panel_views"]>({});
  const [foldedDocksByLayout, setFoldedDocksByLayout] = createSignal<NonNullable<WorkspaceState["folded_docks"]>>({});
  const [foldedSpacesByLayout, setFoldedSpacesByLayout] = createSignal<NonNullable<WorkspaceState["folded_spaces"]>>({});
  const [keptSizesByLayout, setKeptSizesByLayout] = createSignal<NonNullable<WorkspaceState["kept_sizes"]>>({});
  const [dockSizesByLayout, setDockSizesByLayout] = createSignal<NonNullable<WorkspaceState["dock_sizes"]>>({});
  const [splitWeightsByLayout, setSplitWeightsByLayout] = createSignal<NonNullable<WorkspaceState["split_weights"]>>({});
  let loadSequence = 0;
  let initialLayoutChoiceResolvedFor: string | null = null;
  const persisted = { signature: null as string | null };
  let saveQueue: Promise<void> = Promise.resolve();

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

  const recordActiveTab = (layoutId: string, groupId: string, panelId: string) => {
    if (panelId === PROBLEMS_PANEL) return;
    if (layoutId === FALLBACK_LAYOUT_KEY && state.activeLayoutId === null) return;
    setActiveTabsByLayout((current) => {
      const layoutTabs = current[layoutId] ?? {};
      if (layoutTabs[groupId] === panelId) return current;
      return { ...current, [layoutId]: { ...layoutTabs, [groupId]: panelId } };
    });
  };

  /** Starts reading and writing. The docks and floating pieces of the last folder are cleared first.
   * Each dock takes its own area back; the main area is made once and stays for every folder. */
  function persist(clearAreas: () => void) {
    createEffect(() => {
      const vaultKey = state.vaultKey;
      const sequence = ++loadSequence;
      persisted.signature = null;
      setPreferencesLoaded(null);
      setActiveTabsByLayout({});
      setPanelViewsByLayout({});
      setFoldedDocksByLayout({});
      setFoldedSpacesByLayout({});
      setKeptSizesByLayout({});
      setDockSizesByLayout({});
      setSplitWeightsByLayout({});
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
          persisted.signature = `${value.sidebar_width}:${value.sidebar_hidden ? 1 : 0}:${value.active_layout_id ?? ""}:${JSON.stringify(value.active_tabs)}:${JSON.stringify(value.panel_views)}:${JSON.stringify(value.folded_docks ?? {})}:${JSON.stringify(value.folded_spaces ?? {})}:${JSON.stringify(value.kept_sizes ?? {})}:${JSON.stringify(value.dock_sizes ?? {})}:${JSON.stringify(value.split_weights ?? {})}`;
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
      // The layout the folder names counts here too: the saved state may arrive after the list and
      // have cleared the choice the list made (REQ-WRK-50).
      const named = registry.layouts.find((layout) => layout.spec.id === registry.default);
      const only = registry.layouts.length === 1 ? registry.layouts[0] : undefined;
      const initialId = storedLayoutExists ? storedId : (named ?? only)?.spec.id ?? null;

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
      if (!vaultKey || preferencesLoaded() !== vaultKey || persisted.signature === null) return;
      const serializedActiveTabs = JSON.stringify(activeTabs);
      const serializedPanelViews = JSON.stringify(panelViews);
      const serializedFoldedDocks = JSON.stringify(foldedDocks);
      const keptByLayout = keptSizesByLayout();
      const serializedFoldedSpaces = `${JSON.stringify(foldedSpaces)}:${JSON.stringify(keptByLayout)}`;
      const serializedDockSizes = JSON.stringify(dockSizes);
      const serializedSplitWeights = JSON.stringify(splitWeights);
      const signature = `${width}:${hidden ? 1 : 0}:${activeLayoutId ?? ""}:${serializedActiveTabs}:${serializedPanelViews}:${serializedFoldedDocks}:${serializedFoldedSpaces}:${serializedDockSizes}:${serializedSplitWeights}`;
      if (signature === persisted.signature) return;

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
            if (state.vaultKey === vaultKey) persisted.signature = signature;
          } catch (error: unknown) {
            if (state.vaultKey === vaultKey) {
              setState("error", `Workspace state could not be saved: ${errorText(error)}`);
            }
          }
        });
      }, 200);
      onCleanup(() => clearTimeout(timer));
    });
  }

  return {
    preferencesLoaded, activeTabsByLayout, setActiveTabsByLayout, panelViewsByLayout,
    foldedDocksByLayout, setFoldedDocksByLayout, foldedSpacesByLayout, setFoldedSpacesByLayout,
    keptSizesByLayout, setKeptSizesByLayout, dockSizesByLayout, setDockSizesByLayout,
    splitWeightsByLayout, setSplitWeightsByLayout, persisted, readPanelPreferences, writePanelPreferences,
    recordActiveTab, persist,
  };
}

export type SavedState = ReturnType<typeof createSavedState>;
