import type { DockviewApi } from "dockview";
import { createEffect, untrack, type Accessor, type Setter } from "solid-js";
import { errorText } from "../../../host";
import { setState, state } from "../../../state/vault";
import { FALLBACK_LAYOUT_KEY, fallbackLayoutDocument } from "../fallbackLayout";
import { projectLayoutAreas, type DockAreaProjection, type FloatingProjection } from "../layoutProjection";
import type { ActivePanels } from "./activePanels";
import type { Applied } from "./applied";
import { fallbackDockSize } from "./constants";
import type { LayoutWrites } from "./layoutWrites";
import type { SavedState } from "./savedState";

/** Draws the chosen layout, or the code fallback, whenever either changes. */
export function followActiveLayout(deps: {
  api: Accessor<DockviewApi | undefined>;
  saved: SavedState;
  panels: ActivePanels;
  applied: Applied;
  writes: LayoutWrites;
  shellDimensions: Accessor<{ width: number; height: number }>;
  workspaceSized: Accessor<boolean>;
  setMainAreaVisible: Setter<boolean>;
  showAreas: (areas: { docks: DockAreaProjection[]; floating: FloatingProjection[] }) => void;
  clearAreas: () => void;
  shapeOf: (raw: unknown) => Applied["shape"] & {};
  /** Changes when the layout has to be drawn again though its file did not change. */
  redrawn: Accessor<unknown>;
}) {
  const { api, applied, shellDimensions, workspaceSized, setMainAreaVisible, showAreas, clearAreas, shapeOf } = deps;
  const { activeTabsByLayout, splitWeightsByLayout, dockSizesByLayout } = deps.saved;
  const { activePanelsByGroup, invalidateActivePanelTransitions, rememberActivePanels } = deps.panels;
  const { cancelLayoutWrite } = deps.writes;

  createEffect(() => {
    const dock = api();
    const selectedId = state.activeLayoutId;
    const registry = state.layoutRegistry;
    const dimensions = shellDimensions();
    deps.redrawn();
    if (!dock || !workspaceSized() || dimensions.width <= 0 || dimensions.height <= 0) return;
    // Wait for the saved sidebar width, fold state and active layout, so the docks open once at
    // their saved size instead of at the default size and then jumping. The read settles on
    // failure too, so the code fallback always appears.
    const openVault = state.vaultKey;
    if (openVault && state.workspaceStateLoadedFor !== openVault) return;

    // Until the registry is known the code fallback stands in, as it did before state loaded.
    if (selectedId === null || !registry) {
      cancelLayoutWrite();
      applied.projection = null;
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
        const main = projection.main!;
        if (applied.key !== FALLBACK_LAYOUT_KEY || !Object.keys(main.panels).every((id) => dock.getPanel(id))) {
          // The note mounted before the layout was known is kept, with what is open in it.
          dock.fromJSON(main, { reuseExistingPanels: applied.key === FALLBACK_LAYOUT_KEY });
        }
        rememberActivePanels(dock);
        applied.key = FALLBACK_LAYOUT_KEY;
        applied.hash = null;
        applied.shape = null;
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
      applied.projection = null;
      setMainAreaVisible(true);
      clearAreas();
      setState("notice", "The selected layout is no longer available. The built-in layout is in use.");
      setState("activeLayoutId", null);
      return;
    }
    if (applied.key === key && applied.hash === document.hash) return;
    const shape = shapeOf(document.raw);
    if (applied.key === key && applied.shape?.plain === shape.plain && applied.shape.whole !== shape.whole) {
      // Only looks or lines changed. The panels stay as they are, with their cursors and scrolling.
      applied.hash = document.hash;
      applied.shape = shape;
      return;
    }

    cancelLayoutWrite();
    applied.projection = null;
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
      applied.key = key;
      applied.hash = document.hash;
      applied.shape = shape;
      applied.projection = projection.main;
      showAreas(projection);
      if (projection.diagnostics.length > 0) {
        setState("notice", projection.diagnostics[0].message);
      }
    } catch (error: unknown) {
      applied.projection = null;
      setMainAreaVisible(true);
      clearAreas();
      setState("notice", `The selected layout could not be restored: ${errorText(error)}`);
      setState("activeLayoutId", null);
    }
  });
}
