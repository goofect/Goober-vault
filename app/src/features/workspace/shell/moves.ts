import type { DockviewApi } from "dockview";
import type { Accessor } from "solid-js";
import { errorText, host } from "../../../host";
import { setState, state } from "../../../state/vault";
import { capturePanelMoveAcrossAreas, layoutMoveTargets } from "../layoutMovement";
import { panelContent } from "./panelContent";
import type { SavedState } from "./savedState";

/** Moving a panel within its area or to another, and the content each area's dock creates. */
export function createPanelMoves(saved: SavedState, areaApis: Accessor<Record<string, DockviewApi>>) {
  const { readPanelPreferences, writePanelPreferences, recordActiveTab } = saved;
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

  return { movePanelTo, moveDroppedPanel, createComponentFor };
}

export type PanelMoves = ReturnType<typeof createPanelMoves>;
