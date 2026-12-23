import type { DockviewApi } from "dockview";

/** Which panel each tab group shows, and a revision that cancels a tab change that was overtaken. */
export function createActivePanels() {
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
  return { activePanelsByGroup, activePanelRevisionsByGroup, nextActivePanelRevision, invalidateActivePanelTransitions, rememberActivePanels };
}

export type ActivePanels = ReturnType<typeof createActivePanels>;
