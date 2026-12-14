// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueryRow, SavedViewResult } from "../../host";

const hostMock = vi.hoisted(() => ({ layoutPanelViewRun: vi.fn() }));
const openNoteMock = vi.hoisted(() => vi.fn());

vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));
vi.mock("../../state/vault", () => ({
  openNote: openNoteMock,
  state: { vaultKey: "vault", current: null, indexVersion: 1 },
}));

import { BoardPanel } from "./BoardPanel";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");

function row(entityId: string, note: string): QueryRow {
  return {
    entity_id: entityId,
    note,
    modified: null,
    block_id: null,
    kind: null,
    properties: [],
    formulas: {},
  };
}

function result(
  rows: QueryRow[],
  nextCursor: string | null = null,
  entityIds: string[] = ["item-a", "item-b"],
  groupValue: unknown = "group-a",
): SavedViewResult {
  return {
    view_id: "view-a",
    fields: [{ file: "name" }],
    default_fields: [{ file: "name" }],
    available_fields: [],
    total: entityIds.length,
    page: { rows, next_cursor: nextCursor },
    groups: entityIds.length ? [{ value: groupValue, entity_ids: entityIds }] : [],
    edges: [],
  };
}

function mount() {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => (
    <BoardPanel layoutId="layout-a" panelId="panel-board" name="Board" followFocus={false} />
  ), root);
}

describe("BoardPanel", () => {
  beforeEach(() => {
    const rect = {
      x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240,
      toJSON() {},
    };
    HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 720 });
    document.documentElement.style.setProperty("--row-height", "28px");
    hostMock.layoutPanelViewRun.mockReset();
    openNoteMock.mockReset();
    openNoteMock.mockResolvedValue(undefined);
  });

  afterEach(() => {
    dispose?.();
    root?.remove();
    dispose = undefined;
    document.documentElement.style.removeProperty("--row-height");
    HTMLElement.prototype.getBoundingClientRect = originalRect;
    if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
    else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
    if (clientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", clientWidth);
    else Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
  });

  it("renders grouped entries and opens them with pointer and keyboard input", async () => {
    hostMock.layoutPanelViewRun.mockResolvedValue(result([
      row("item-a", "item-a.md"),
      row("item-b", "item-b.md"),
    ]));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[role="group"][aria-label^="group-a"]')).not.toBeNull());
    const listbox = root.querySelector('[role="listbox"]') as HTMLElement;
    expect(listbox.getAttribute("aria-label")).toBe("group-a entries");
    expect(root.querySelectorAll('[role="option"]')).toHaveLength(2);

    root.querySelector('[role="option"]')?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(openNoteMock).toHaveBeenCalledWith("item-a.md");

    listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(openNoteMock).toHaveBeenLastCalledWith("item-b.md");
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith(expect.objectContaining({
      layout_id: "layout-a",
      panel_id: "panel-board",
      focused_note: null,
      cursor: null,
      page_size: 100,
    }));
  });

  it("loads the next page into the matching group", async () => {
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(result([row("item-a", "item-a.md")], "cursor-next"))
      .mockResolvedValueOnce(result([row("item-b", "item-b.md")]));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[role="option"]')).not.toBeNull());
    (root.querySelector(".workspace-board-load-more") as HTMLButtonElement).click();

    await vi.waitFor(() => expect(root.textContent).toContain("item-b.md"));
    expect(hostMock.layoutPanelViewRun.mock.calls[1][0]).toMatchObject({
      layout_id: "layout-a",
      panel_id: "panel-board",
      cursor: "cursor-next",
      page_size: 100,
    });
  });

  it("keeps a large group virtualized with row position semantics", async () => {
    const rows = Array.from({ length: 10_000 }, (_, index) => row(`item-${index}`, `item-${index}.md`));
    hostMock.layoutPanelViewRun.mockResolvedValue(result(rows, null, rows.map((entry) => entry.entity_id)));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[role="listbox"]')).not.toBeNull());
    const listbox = root.querySelector('[role="listbox"]') as HTMLElement;
    const options = root.querySelectorAll<HTMLElement>('[role="option"]');
    expect(options.length).toBeLessThan(50);
    expect(options[0]?.getAttribute("aria-posinset")).toBe("1");
    expect(options[0]?.getAttribute("aria-setsize")).toBe("10000");
    expect(listbox.getAttribute("aria-activedescendant")).toBe(options[0]?.id);
  });

  it("shows the empty state when there are no board groups", async () => {
    hostMock.layoutPanelViewRun.mockResolvedValue(result([], null, []));

    mount();

    await vi.waitFor(() => expect(root.textContent).toContain("No entries."));
    expect(root.querySelector('[role="listbox"]')).toBeNull();
  });

  it("wraps a long group label and announces the singular item count", async () => {
    const label = "group: items linked to the selected folder and reviewed during the current week";
    hostMock.layoutPanelViewRun.mockResolvedValue(result([row("item-a", "item-a.md")], null, ["item-a"], label));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[aria-label$="1 entry"]')).not.toBeNull());
    expect(root.querySelector(".workspace-board-group-label")?.textContent).toBe(label);
    expect(root.querySelectorAll('[role="option"]')).toHaveLength(1);
    expect(root.querySelector('[role="option"]')?.getAttribute("title")).toBe("item-a.md");
  });

  it("marks a group count as a lower bound while more pages remain", async () => {
    hostMock.layoutPanelViewRun.mockResolvedValue(result([row("item-a", "item-a.md")], "next", ["item-a"]));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[aria-label$="at least 1 entry"]')).not.toBeNull());
    expect(root.querySelector(".workspace-board-count")?.textContent).toBe("1+");
    expect(root.querySelector('[role="option"]')?.getAttribute("aria-setsize")).toBe("-1");
  });
});
