import type { DockviewGroupPanel, IGroupDragGhostRenderer } from "dockview";

export const PANEL_DRAG_MIME = "application/x-notes-panel-id";

type PanelGroup = {
  panels: readonly { id: string; title?: string }[];
  activePanel?: { id: string; title?: string };
};

function panelGroupLabel(group: PanelGroup): string {
  const names = group.panels.map((panel) => panel.title?.trim() || panel.id);
  const activeName = group.activePanel?.title?.trim() || group.activePanel?.id || names[0];
  if (!activeName) return "Panel";
  return group.panels.length > 1 ? `${activeName} + ${group.panels.length - 1}` : activeName;
}

/** Builds the visible drag preview Dockview uses for tab and group drags. */
export function createPanelGroupDragGhost(group: DockviewGroupPanel): IGroupDragGhostRenderer {
  const element = document.createElement("div");
  element.className = "workspace-tab-drag-ghost";
  element.setAttribute("aria-hidden", "true");
  element.textContent = panelGroupLabel(group);
  return {
    element,
    init: ({ group: draggedGroup }) => {
      element.textContent = panelGroupLabel(draggedGroup);
    },
    dispose: () => element.remove(),
  };
}

export function setPanelDragPayload(event: DragEvent, panelId: string, label: string): HTMLElement | null {
  const transfer = event.dataTransfer;
  if (!transfer) return null;
  transfer.effectAllowed = "move";
  transfer.setData(PANEL_DRAG_MIME, panelId);
  transfer.setData("text/plain", label);
  const ghost = document.createElement("div");
  ghost.className = "workspace-drag-ghost";
  ghost.textContent = label;
  document.body.append(ghost);
  transfer.setDragImage(ghost, 8, 8);
  return ghost;
}

export function draggedPanelId(event: DragEvent): string | null {
  const value = event.dataTransfer?.getData(PANEL_DRAG_MIME);
  return value?.length ? value : null;
}

export function acceptsPanelDrop(event: DragEvent): boolean {
  return event.dataTransfer?.types.includes(PANEL_DRAG_MIME) ?? false;
}
