// @vitest-environment jsdom
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueryRow, SavedViewResult } from "../../host";

const hostMock = vi.hoisted(() => ({ layoutPanelViewRun: vi.fn(), savedViewRead: vi.fn(), noteRead: vi.fn(), savedViewWriteBack: vi.fn() }));
const openNoteMock = vi.hoisted(() => vi.fn());

vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));
vi.mock("../../state/vault", async () => {
  const { createStore } = await import("solid-js/store");
  const [state, setState] = createStore({ vaultKey: "vault", current: null, indexVersion: 1 });
  return { openNote: openNoteMock, state, setState };
});

import { BoardPanel } from "./BoardPanel";
import * as vault from "../../state/vault";

const indexPass = () => (vault as unknown as {
  setState: (key: "indexVersion", value: (version: number) => number) => void;
}).setState("indexVersion", (version) => version + 1);

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");

function row(entityId: string, note: string, rules?: QueryRow["rules"]): QueryRow {
  return {
    entity_id: entityId,
    note,
    modified: null,
    block_id: null,
    kind: null,
    properties: [],
    formulas: {},
    ...(rules ? { rules } : {}),
  };
}

function result(
  rows: QueryRow[],
  nextCursor: string | null = null,
  entityIds: string[] = rows.map((entry) => entry.entity_id),
  groupValue: unknown = "group-a",
  total = entityIds.length,
): SavedViewResult {
  return {
    view_id: "view-a",
    fields: [{ file: "name" }],
    default_fields: [{ file: "name" }],
    available_fields: [],
    total,
    page: { rows, next_cursor: nextCursor },
    groups: entityIds.length ? [{ value: groupValue, entity_ids: entityIds }] : [],
    edges: [],
  };
}

function mount(layoutId: () => string = () => "layout-a") {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => (
    <BoardPanel layoutId={layoutId()} panelId="panel-board" name="Board" followFocus={false} />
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
    hostMock.savedViewRead.mockReset().mockResolvedValue({ view: { group_by: "status", column_field: null, on_drop: null }, hash: "v" });
    hostMock.noteRead.mockReset().mockResolvedValue({ revision: { hash: "one" } });
    hostMock.savedViewWriteBack.mockReset().mockResolvedValue({ outcome: "saved", revision: { hash: "two" } });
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

  it("moves a card to another column when the view declares the drop", async () => {
    hostMock.savedViewRead.mockResolvedValue({ view: { group_by: "status", column_field: null, on_drop: { set: "status" } }, hash: "v" });
    hostMock.layoutPanelViewRun.mockResolvedValue({
      ...result([row("item-a", "item-a.md"), row("item-b", "item-b.md")]),
      groups: [{ value: "open", entity_ids: ["item-a"] }, { value: "done", entity_ids: ["item-b"] }],
    });

    mount();

    const card = await vi.waitFor(() => {
      const element = root.querySelector<HTMLElement>(".workspace-board-card[title='item-a.md']");
      expect(element?.getAttribute("draggable")).toBe("true");
      return element!;
    });
    expect(hostMock.savedViewRead).toHaveBeenCalledWith("view-a");
    const done = root.querySelectorAll<HTMLElement>(".workspace-board-column")[1];
    const dragged = (type: string, target: HTMLElement) => target.dispatchEvent(new Event(type, { bubbles: true, cancelable: true }));
    dragged("dragstart", card);
    dragged("dragover", done);
    dragged("drop", done);

    await vi.waitFor(() => expect(root.textContent).toContain("Moved item-a to done."));
    expect(hostMock.savedViewWriteBack).toHaveBeenCalledWith(expect.objectContaining({
      action: "drop", view_id: "view-a", note_path: "item-a.md", value: "done",
    }));
  });

  it("applies card-scoped rule tokens and emits their style tags on the card root", async () => {
    hostMock.layoutPanelViewRun.mockResolvedValue(result([row("item-a", "item-a.md", {
      styles: [{ target: "card", set: { accent: "var(--card-accent)", style_tag: ["board-card"] } }],
      diagnostics: [],
    })]));

    mount();

    const card = await vi.waitFor(() => {
      const element = root.querySelector<HTMLElement>(".workspace-board-card");
      expect(element?.getAttribute("data-style")).toBe("board-card");
      return element!;
    });
    expect(card.style.getPropertyValue("--rule-accent")).toBe("var(--card-accent)");
  });

  it("loads the next page into the matching group", async () => {
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(result([row("item-a", "item-a.md")], "cursor-next", ["item-a"], "group-a", 2))
      .mockResolvedValueOnce(result([row("item-b", "item-b.md")], null, ["item-b"], "group-a", 2));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[role="option"]')).not.toBeNull());
    (root.querySelector(".workspace-board-load-more") as HTMLButtonElement).click();

    await vi.waitFor(() => expect(root.textContent).toContain("item-b"));
    expect(root.querySelector('[aria-label="group-a group, 2 entries"]')).not.toBeNull();
    expect(hostMock.layoutPanelViewRun.mock.calls[1][0]).toMatchObject({
      layout_id: "layout-a",
      panel_id: "panel-board",
      cursor: "cursor-next",
      page_size: 100,
    });
  });

  const named = (from: number, to: number) => Array.from({ length: to - from }, (_, index) => row(`item-${from + index}`, `item-${from + index}.md`));
  const inGroups = (groups: SavedViewResult["groups"], nextCursor: string | null = null): SavedViewResult => {
    const rows = groups.flatMap((group) => group.entity_ids.map((id) => row(id, `${id}.md`)));
    return { ...result(rows, nextCursor), groups };
  };

  it("stays in place after an index pass, with every page it had loaded", async () => {
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(result(named(0, 100), "cursor-next"))
      .mockResolvedValueOnce(result(named(100, 150), "cursor-last"))
      .mockResolvedValue(result(named(0, 150), "cursor-last"));
    mount();
    await vi.waitFor(() => expect(root.querySelector('[role="option"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>(".workspace-board-load-more")!.click();
    await vi.waitFor(() => expect(root.querySelector(".workspace-board-count")?.textContent).toBe("150+"));
    const scroll = root.querySelector(".workspace-board-scroll");
    const list = root.querySelector('[role="listbox"]');

    indexPass();
    expect(root.textContent).not.toContain("Loading board");
    await vi.waitFor(() => expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(3));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(hostMock.layoutPanelViewRun.mock.lastCall![0]).toMatchObject({ cursor: null, page_size: 150 });
    expect(root.querySelector(".workspace-board-scroll")).toBe(scroll);
    expect(root.querySelector('[role="listbox"]')).toBe(list);
    expect(root.querySelector(".workspace-board-count")?.textContent).toBe("150+");
  });

  it("moves a card between columns in place, and keeps each column's list", async () => {
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(inGroups([{ value: "open", entity_ids: ["item-a", "item-b"] }, { value: "done", entity_ids: ["item-c"] }]))
      .mockResolvedValue(inGroups([{ value: "open", entity_ids: ["item-b"] }, { value: "done", entity_ids: ["item-c", "item-a"] }]));
    mount();
    await vi.waitFor(() => expect(root.querySelectorAll('[role="listbox"]')).toHaveLength(2));
    const lists = [...root.querySelectorAll('[role="listbox"]')];

    indexPass();
    await vi.waitFor(() => expect(lists[1].querySelectorAll('[role="option"]')).toHaveLength(2));
    expect([...root.querySelectorAll('[role="listbox"]')]).toEqual(lists);
    expect(lists[0].querySelectorAll('[role="option"]')).toHaveLength(1);
    expect(lists[0].querySelector('[role="option"]')?.getAttribute("title")).toBe("item-b.md");
    expect([...root.querySelectorAll(".workspace-board-count")].map((count) => count.textContent)).toEqual(["1", "2"]);
  });

  it("drops the columns it kept empty when the view's grouping field changes", async () => {
    hostMock.savedViewRead
      .mockResolvedValueOnce({ view: { id: "view-a", group_by: "status", column_field: null, on_drop: null } })
      .mockResolvedValue({ view: { id: "view-a", group_by: "stage", column_field: null, on_drop: null } });
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(result(named(0, 2), null, ["item-0", "item-1"], "open"))
      .mockResolvedValue(result(named(0, 2), null, ["item-0", "item-1"], "first"));
    mount();
    await vi.waitFor(() => expect(root.querySelector('[role="option"]')).not.toBeNull());

    indexPass();
    await vi.waitFor(() => expect(root.textContent).toContain("first"));
    expect(root.querySelectorAll(".workspace-board-column")).toHaveLength(1);
  });

  it("reads again after an index pass that lands while a page is loading", async () => {
    let finishPage!: (value: SavedViewResult) => void;
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(result(named(0, 1), "cursor-next"))
      .mockImplementationOnce(() => new Promise((resolve) => { finishPage = resolve; }))
      .mockResolvedValue(result(named(0, 3)));
    mount();
    await vi.waitFor(() => expect(root.querySelector('[role="option"]')).not.toBeNull());
    root.querySelector<HTMLButtonElement>(".workspace-board-load-more")!.click();

    indexPass();
    finishPage(result(named(1, 2)));
    await vi.waitFor(() => expect(root.querySelectorAll('[role="option"]')).toHaveLength(3));
    expect(root.querySelector(".workspace-board-load-more")).toBeNull();
  });

  it("does not lose a change when a page is asked for while the board is being read again", async () => {
    let finishRefresh!: (value: SavedViewResult) => void;
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(result(named(0, 1), "cursor-next"))
      .mockImplementationOnce(() => new Promise((resolve) => { finishRefresh = resolve; }))
      .mockResolvedValueOnce(result(named(1, 2)))
      .mockResolvedValue(result(named(0, 3)));
    mount();
    await vi.waitFor(() => expect(root.querySelector('[role="option"]')).not.toBeNull());

    indexPass();
    root.querySelector<HTMLButtonElement>(".workspace-board-load-more")!.click();
    finishRefresh(result(named(0, 3)));

    await vi.waitFor(() => expect(root.querySelectorAll('[role="option"]')).toHaveLength(3));
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(4);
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

  it("reads the board again after it could not be read", async () => {
    hostMock.layoutPanelViewRun.mockRejectedValueOnce(new Error("index is busy"))
      .mockResolvedValue(result([], null, []));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[role="alert"]')?.textContent).toContain("index is busy"));
    root.querySelector<HTMLButtonElement>(".panel-state-retry")!.click();
    await vi.waitFor(() => expect(root.textContent).toContain("No entries."));
  });

  it("shows the empty state when there are no board groups", async () => {
    hostMock.layoutPanelViewRun.mockResolvedValue(result([], null, []));

    mount();

    await vi.waitFor(() => expect(root.textContent).toContain("No entries."));
    expect(root.querySelector('[role="listbox"]')).toBeNull();
  });

  it("wraps a long group label and announces the singular item count", async () => {
    const label = "group: items linked to the selected folder and reviewed during the current week — Đặng Thị Ngọc Hân / 王秀英";
    const note = "items/Δοκιμή/王秀英.md";
    hostMock.layoutPanelViewRun.mockResolvedValue(result([row("item-a", note)], null, ["item-a"], label));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[aria-label$="1 entry"]')).not.toBeNull());
    expect(root.querySelector(".workspace-board-group-label")?.textContent).toBe(label);
    expect(root.querySelectorAll('[role="option"]')).toHaveLength(1);
    expect(root.querySelector('[role="option"]')?.getAttribute("title")).toBe(note);
    expect(root.querySelector('[role="option"]')?.getAttribute("aria-label")).toContain(note);
  });

  it("renders group labels as text instead of interpreting markup", async () => {
    const label = '<img src=x onerror="alert(1)"> Δοκιμή';
    hostMock.layoutPanelViewRun.mockResolvedValue(result([row("item-a", "item-a.md")], null, ["item-a"], label));

    mount();

    await vi.waitFor(() => expect(root.querySelector(".workspace-board-group-label")?.textContent).toBe(label));
    expect(root.querySelector(".workspace-board-group-label img")).toBeNull();
  });

  it("ignores a late query result after the panel binding changes", async () => {
    let resolveOld!: (value: SavedViewResult) => void;
    hostMock.layoutPanelViewRun
      .mockImplementationOnce(() => new Promise((resolve) => { resolveOld = resolve; }))
      .mockResolvedValueOnce(result([row("item-b", "item-b.md")]));
    const [layoutId, setLayoutId] = createSignal("layout-a");

    mount(layoutId);

    await vi.waitFor(() => expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(1));
    setLayoutId("layout-b");
    await vi.waitFor(() => expect(root.textContent).toContain("item-b"));
    expect(hostMock.layoutPanelViewRun.mock.calls[1][0].layout_id).toBe("layout-b");

    resolveOld(result([row("item-a", "item-a.md")], null, ["item-a"], "stale group"));
    await Promise.resolve();
    expect(root.textContent).not.toContain("item-a");
  });

  it("does not issue duplicate next-page queries while one is pending", async () => {
    let resolveNext!: (value: SavedViewResult) => void;
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(result([row("item-a", "item-a.md")], "cursor-next", ["item-a"], "group-a", 2))
      .mockImplementationOnce(() => new Promise((resolve) => { resolveNext = resolve; }));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[role="option"]')).not.toBeNull());
    const button = root.querySelector(".workspace-board-load-more") as HTMLButtonElement;
    button.click();
    button.click();

    expect(button.disabled).toBe(true);
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(2);
    resolveNext(result([row("item-b", "item-b.md")], null, ["item-b"], "group-a", 2));
    await vi.waitFor(() => expect(root.querySelectorAll('[role="option"]')).toHaveLength(2));
  });

  it("shows declared-view load failures without rendering partial cards", async () => {
    hostMock.layoutPanelViewRun.mockRejectedValue(new Error("saved view 'view-a' is missing or invalid"));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[role="alert"]')?.textContent).toContain("missing or invalid"));
    expect(root.querySelector('[role="option"]')).toBeNull();
  });

  it("marks a group count as a lower bound while more pages remain", async () => {
    hostMock.layoutPanelViewRun.mockResolvedValue(result([row("item-a", "item-a.md")], "next", ["item-a"]));

    mount();

    await vi.waitFor(() => expect(root.querySelector('[aria-label$="at least 1 entry"]')).not.toBeNull());
    expect(root.querySelector(".workspace-board-count")?.textContent).toBe("1+");
    expect(root.querySelector('[role="option"]')?.getAttribute("aria-setsize")).toBe("-1");
  });
});
