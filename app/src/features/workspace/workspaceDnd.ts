export const PANEL_DRAG_MIME = "application/x-notes-panel-id";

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
