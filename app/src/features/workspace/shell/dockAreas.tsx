import type { Accessor } from "solid-js";
import type { LayoutDock } from "../../../host";
import { setState, state } from "../../../state/vault";
import { storeSidebarWidth } from "../../sidebar/sidebarState";
import { DockArea } from "../DockArea";
import { FALLBACK_LAYOUT_KEY } from "../fallbackLayout";
import { filledSpace } from "../filledSpace";
import type { DockAreaProjection } from "../layoutProjection";
import { layoutMoveTargets } from "../layoutMovement";
import { withProblems } from "../problemsDock";
import { FALLBACK_EDITOR_MINIMUM_SHARE } from "./constants";
import type { Docks } from "./docks";
import type { LayoutWrites } from "./layoutWrites";
import type { PanelMoves } from "./moves";
import type { SavedState } from "./savedState";
import type { Spaces } from "./spaces";

/** The side docks as the shell draws them: their grid tracks and their areas. */
export function createDockAreaView(deps: {
  saved: SavedState;
  docks: Docks;
  spaces: Spaces;
  moves: PanelMoves;
  writes: LayoutWrites;
  dockAreas: () => DockAreaProjection[];
  problemsShown: Accessor<boolean>;
  shellDimensions: Accessor<{ width: number; height: number }>;
}) {
  const { saved, dockAreas, problemsShown, shellDimensions } = deps;
  const { recordActiveTab } = saved;
  const { fallbackDockTrackSizes, maximumDockSize, setFallbackDockSizes, isDockFolded, setDockFolded, effectiveDockSize, setDockSize } = deps.docks;
  const { registerAreaApi } = deps.spaces;
  const { moveDroppedPanel, createComponentFor } = deps.moves;
  const { scheduleLayoutWrite } = deps.writes;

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

  return { dockTrack, isAway, renderDockArea };
}
