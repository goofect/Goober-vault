// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import type { DockviewApi, DockviewGroupPanel } from "dockview";
import { acceptsPanelDrop, createPanelGroupDragGhost, draggedPanelId, PANEL_DRAG_MIME, setPanelDragPayload } from "./workspaceDnd";

describe("workspace panel drag transport", () => {
  it("carries only the panel ID and exposes a temporary accessible drag image", () => {
    const ghostImage = vi.fn();
    const transfer = {
      effectAllowed: "none",
      setData: vi.fn(),
      setDragImage: ghostImage,
      types: [PANEL_DRAG_MIME],
      getData: vi.fn((mime: string) => mime === PANEL_DRAG_MIME ? "panel-entry" : "Entry"),
    };
    const event = { dataTransfer: transfer } as unknown as DragEvent;
    const ghost = setPanelDragPayload(event, "panel-entry", "Entry");
    expect(transfer.effectAllowed).toBe("move");
    expect(transfer.setData).toHaveBeenCalledWith(PANEL_DRAG_MIME, "panel-entry");
    expect(transfer.setData).toHaveBeenCalledWith("text/plain", "Entry");
    expect(ghost?.textContent).toBe("Entry");
    expect(ghostImage).toHaveBeenCalledWith(ghost, 8, 8);
    expect(acceptsPanelDrop(event)).toBe(true);
    expect(draggedPanelId(event)).toBe("panel-entry");
    ghost?.remove();
  });

  it("rejects unrelated drag payloads and empty panel IDs", () => {
    const transfer = { types: ["text/plain"], getData: () => "" };
    const event = { dataTransfer: transfer } as unknown as DragEvent;
    expect(acceptsPanelDrop(event)).toBe(false);
    expect(draggedPanelId(event)).toBeNull();
  });

  it("renders a named Dockview tab-group ghost and releases its element", () => {
    const group = {
      panels: [
        { id: "item", title: "Alpha" },
        { id: "entry", title: "Bravo" },
      ],
      activePanel: { id: "entry", title: "Bravo" },
    } as unknown as DockviewGroupPanel;
    const ghost = createPanelGroupDragGhost(group);

    expect(ghost.element.className).toBe("workspace-tab-drag-ghost");
    expect(ghost.element.textContent).toBe("Bravo + 1");
    expect(ghost.element.getAttribute("aria-hidden")).toBe("true");
    document.body.append(ghost.element);
    ghost.init({ group, api: {} as DockviewApi });
    expect(ghost.element.textContent).toBe("Bravo + 1");
    ghost.dispose?.();
    expect(ghost.element.isConnected).toBe(false);
  });

  it("uses the panel ID when a dragged tab has no title", () => {
    const group = {
      panels: [{ id: "item", title: undefined }],
      activePanel: { id: "item", title: undefined },
    } as unknown as DockviewGroupPanel;
    const ghost = createPanelGroupDragGhost(group);
    expect(ghost.element.textContent).toBe("item");
    ghost.dispose?.();
  });
});
