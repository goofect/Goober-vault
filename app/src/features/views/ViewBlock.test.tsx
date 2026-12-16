// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueryRow, SavedViewDocument, SavedViewResult, SavedViewSort, SavedViewSpec, ViewBlockResult } from "../../host";

vi.mock("../../host", () => ({
  host: {},
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));
import { host } from "../../host";
import { mountViewBlock, sameViewBody } from "./ViewBlock";
import { notifyAppearanceChanged } from "../../state/appearance";
import { setState } from "../../state/vault";

const spec = (kind: SavedViewSpec["kind"]): SavedViewSpec => ({
  id: "entries",
  name: "Entries",
  kind,
  source: { scope: "notes", schema: null, folder: "Alpha", tag: null, links_to: null, links_from: null, where: null },
  fields: [],
  sort: [],
  group_by: null,
  column_field: null,
  tree: null,
  edge_predicates: [],
  rules: [],
  on_drop: null,
  on_connect: null,
});

const row = (note: string): QueryRow => ({
  entity_id: note,
  note,
  modified: null,
  block_id: null,
  kind: null,
  properties: [],
  formulas: {},
});

const result = (rows: QueryRow[], next: string | null = null, total?: number): SavedViewResult => ({
  view_id: "entries",
  fields: [{ file: "name" }],
  default_fields: [{ file: "name" }],
  available_fields: [],
  total: total ?? rows.length,
  page: { rows, next_cursor: next },
  groups: [],
  edges: [],
});

type ReadyOptions = {
  next?: string | null;
  body?: string;
  caption?: string | null;
  inline?: boolean;
  total?: number;
  info?: string;
  groupBy?: string;
  groups?: SavedViewResult["groups"];
};
const ready = (kind: SavedViewSpec["kind"], rows: QueryRow[], options: ReadyOptions = {}): Extract<ViewBlockResult, { status: "ready" }> => ({
  status: "ready",
  body: options.body ?? "entries\n",
  caption: options.caption === undefined ? "Entries" : options.caption,
  inline: options.inline ?? false,
  view: { ...spec(kind), group_by: options.groupBy ?? null },
  result: { ...result(rows, options.next ?? null, options.total), groups: options.groups ?? [] },
  diagnostics: options.info ? [{ severity: "info", code: "view_block_inline_id_ignored", message: options.info }] : [],
});

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

let cleanup: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const originalRowHeight = document.documentElement.style.getPropertyValue("--row-height");

// The renderers are virtualized: give the scroller a size so rows are drawn.
beforeEach(() => {
  const rect = { x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240, toJSON() {} };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  document.documentElement.style.setProperty("--row-height", "28px");
});

afterEach(() => {
  cleanup?.();
  cleanup = undefined;
  document.body.innerHTML = "";
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  if (originalRowHeight) document.documentElement.style.setProperty("--row-height", originalRowHeight);
  else document.documentElement.style.removeProperty("--row-height");
});

type Load = (cursor: string | null, sort: SavedViewSort[] | null) => Promise<ViewBlockResult>;

function mount(load: Load, options: { body?: string; mode?: "live" | "static"; rowLimit?: number; save?: (sort: SavedViewSort[] | null) => Promise<SavedViewDocument>; path?: string } = {}) {
  const container = document.createElement("div");
  document.body.append(container);
  const opened: string[] = [];
  const changed = vi.fn();
  cleanup = mountViewBlock(container, {
    body: options.body ?? "entries",
    path: options.path ?? "Host.md",
    mode: options.mode ?? "live",
    rowLimit: options.rowLimit,
    save: options.save,
    load,
    onOpenEntry: (entry) => opened.push(entry.note),
    onChange: changed,
  });
  return { container, opened, changed };
}

describe("view blocks", () => {
  it("compares bodies without regard to indentation or line endings", () => {
    expect(sameViewBody("  {\"id\": \"a\"}\r\n", "{\"id\": \"a\"}")).toBe(true);
    expect(sameViewBody("entries", "other")).toBe(false);
  });

  it("draws the core's rows with the list renderer and pages with load more", async () => {
    const tagged = {
      ...row("Alpha/One.md"),
      rules: { styles: [{ target: "row" as const, set: { style_tag: ["compact"] } }], diagnostics: [] },
    };
    const load = vi.fn<Load>()
      .mockResolvedValueOnce(ready("list", [tagged], { next: "Alpha/One.md", total: 2 }))
      .mockResolvedValueOnce(ready("list", [row("Alpha/Two.md")], { total: 2 }));
    const { container, changed } = mount(load);
    expect(container.textContent).toContain("Loading view");
    await settle();
    expect(load).toHaveBeenCalledWith(null, null);
    expect(container.querySelector('section[aria-label="Entries"]')).not.toBeNull();
    expect(container.querySelector(".view-block-caption")?.textContent).toBe("Entries");
    expect(container.textContent).toContain("One");
    expect(container.querySelector<HTMLElement>("[role='option']")?.getAttribute("data-style")).toBe("compact");
    expect(changed).toHaveBeenCalled();
    expect(container.querySelector(".view-block-save")).toBeNull();

    (container.querySelector(".saved-view-load-more") as HTMLButtonElement).click();
    await settle();
    expect(load).toHaveBeenLastCalledWith("Alpha/One.md", null);
    expect(container.textContent).toContain("Two");
    expect(container.querySelector(".saved-view-load-more")).toBeNull();
  });

  it("renders core groups, counts loaded entries, and opens board entries by keyboard and pointer", async () => {
    const first: QueryRow = {
      ...row("Alpha/One.md"),
      rules: { styles: [{ target: "card", set: { style_tag: ["board-card"] } }], diagnostics: [] },
    };
    const second = row("Alpha/Two.md");
    const load = vi.fn<Load>()
      .mockResolvedValueOnce(ready("board", [first], {
        groupBy: "group",
        groups: [{ value: "Alpha", entity_ids: [first.entity_id] }],
        next: "Alpha/One.md",
        total: 2,
      }))
      .mockResolvedValueOnce(ready("board", [second], {
        groupBy: "group",
        groups: [{ value: "Alpha", entity_ids: [second.entity_id] }],
        total: 2,
      }));
    const board = mount(load);
    await settle();

    expect(board.container.querySelector(".workspace-board-heading")?.textContent).toContain("group: Alpha");
    expect(board.container.querySelector(".workspace-board-count")?.textContent).toBe("1+");
    expect(board.container.querySelector<HTMLElement>(".workspace-board-card")?.getAttribute("data-style")).toBe("board-card");
    board.container.querySelector<HTMLDivElement>('[role="listbox"]')?.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }),
    );
    expect(board.opened).toEqual([first.note]);

    board.container.querySelector<HTMLButtonElement>(".saved-view-load-more")?.click();
    await settle();
    expect(board.container.querySelector(".workspace-board-count")?.textContent).toBe("2");
    [...board.container.querySelectorAll<HTMLElement>(".workspace-board-card")]
      .find((card) => card.querySelector(".workspace-board-entry")?.textContent === "Two")
      ?.click();
    expect(board.opened).toEqual([first.note, second.note]);
  });

  it("drops a board entry onto another column through the revision-checked write-back", async () => {
    const first = row("Alpha/One.md");
    const board = ready("board", [first, row("Alpha/Two.md")], {
      groupBy: "status",
      groups: [
        { value: "Alpha", entity_ids: ["Alpha/One.md"] },
        { value: "Bravo", entity_ids: ["Alpha/Two.md"] },
        { value: null, entity_ids: [] },
      ],
    });
    board.view = { ...board.view, on_drop: { set: "status" } };
    const revision = { hash: "rev", size: 1 } as never;
    const noteRead = vi.fn().mockResolvedValue({ revision });
    const savedViewWriteBack = vi.fn().mockResolvedValue({ outcome: "saved", revision });
    Object.assign(host, { noteRead, savedViewWriteBack });
    const load = vi.fn<Load>().mockResolvedValue(board);
    const { container } = mount(load);
    await settle();

    const cards = [...container.querySelectorAll<HTMLElement>(".workspace-board-card")];
    const card = cards.find((item) => item.querySelector(".workspace-board-entry")?.textContent === "One")!;
    expect(card.draggable).toBe(true);
    const columns = container.querySelectorAll<HTMLElement>(".workspace-board-column");
    card.dispatchEvent(new Event("dragstart", { bubbles: true }));
    columns[1].dispatchEvent(new Event("drop", { bubbles: true, cancelable: true }));
    await settle();
    await settle();

    expect(noteRead).toHaveBeenCalledWith("Alpha/One.md");
    expect(savedViewWriteBack).toHaveBeenCalledWith({
      action: "drop",
      view_id: "entries",
      note_path: "Alpha/One.md",
      base: revision,
      target: { scope: "file" },
      value: "Bravo",
    });
    expect(container.querySelector('[role="status"]:not(.workspace-board-status)')?.textContent).toContain("status set to Bravo");
    expect(load.mock.calls.length).toBeGreaterThan(1);
  });

  it("reports a stale revision from a board drop and never offers a drop without on_drop", async () => {
    const board = ready("board", [row("Alpha/One.md"), row("Alpha/Two.md")], {
      groupBy: "status",
      groups: [
        { value: "Alpha", entity_ids: ["Alpha/One.md"] },
        { value: "Bravo", entity_ids: ["Alpha/Two.md"] },
      ],
    });
    const plain = mount(() => Promise.resolve(board));
    await settle();
    expect(plain.container.querySelector<HTMLElement>(".workspace-board-card")?.draggable).toBe(false);
    plain.container.querySelectorAll<HTMLElement>(".workspace-board-column")[1]
      .dispatchEvent(new Event("drop", { bubbles: true, cancelable: true }));
    cleanup?.();
    document.body.innerHTML = "";

    board.view = { ...board.view, on_drop: { set: "status" } };
    const revision = { hash: "rev", size: 1 } as never;
    const savedViewWriteBack = vi.fn().mockResolvedValue({ outcome: "conflict", disk: revision, reason: null });
    Object.assign(host, { noteRead: vi.fn().mockResolvedValue({ revision }), savedViewWriteBack });
    const { container } = mount(() => Promise.resolve(board));
    await settle();
    const listbox = container.querySelector<HTMLElement>('[role="listbox"]')!;
    listbox.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", altKey: true, bubbles: true, cancelable: true }));
    await settle();
    await settle();
    expect(savedViewWriteBack).toHaveBeenCalledOnce();
    expect(container.textContent).toContain("was not saved because the note changed");
  });

  it("remeasures virtual board cards when appearance changes row height", async () => {
    const first = row("Alpha/One.md");
    const second = row("Alpha/Two.md");
    const board = mount(() => Promise.resolve(ready("board", [first, second], {
      groupBy: "group",
      groups: [{ value: "Alpha", entity_ids: [first.entity_id, second.entity_id] }],
    })));
    await settle();
    const canvas = board.container.querySelector<HTMLElement>(".workspace-board-canvas")!;
    expect(parseFloat(canvas.style.height)).toBe(224);

    document.documentElement.style.setProperty("--row-height", "40px");
    notifyAppearanceChanged();
    await settle();

    expect(parseFloat(canvas.style.height)).toBe(320);
  });

  it("renders static board groups read-only and marks the shown count as partial", async () => {
    const first = row("Alpha/One.md");
    const second = row("Alpha/Two.md");
    const board = mount(() => Promise.resolve(ready("board", [first, second], {
      groupBy: "group",
      groups: [{ value: "Alpha", entity_ids: [first.entity_id, second.entity_id] }],
      next: "Alpha/Two.md",
      total: 5,
    })), { mode: "static", rowLimit: 1 });
    await settle();

    expect(board.container.querySelector(".workspace-board-heading")?.textContent).toContain("group: Alpha");
    expect(board.container.querySelector(".workspace-board-count")?.textContent).toBe("1+");
    expect(board.container.querySelector(".view-block-more")?.textContent).toBe("4 more entries");
    expect(board.container.querySelector('[role="listbox"], [role="option"], button')).toBeNull();
  });

  it("renders Unicode group labels and declared fields as text", async () => {
    const label = '<img src=x onerror="alert(1)"> Δοκιμή 東京';
    const boardRow: QueryRow = {
      ...row("Alpha/Éntry.md"),
      properties: [{
        key: "status",
        value_type: "text",
        value: label,
        source: null,
        source_block_id: null,
        origin: "frontmatter",
        axis: null,
        inheritance_depth: 0,
        conflicted: false,
        diagnostics: [],
      }],
    };
    const loaded = ready("board", [boardRow], {
      groupBy: "status",
      groups: [{ value: label, entity_ids: [boardRow.entity_id] }],
    });
    loaded.result.fields = [{ file: "name" }, "status"];
    const board = mount(() => Promise.resolve(loaded));
    await settle();

    const groupLabel = board.container.querySelector<HTMLElement>(".workspace-board-group-label");
    expect(groupLabel?.textContent).toBe(`status: ${label}`);
    expect(groupLabel?.querySelector("img")).toBeNull();
    expect(board.container.querySelector(".workspace-board-field > span:last-child")?.textContent).toBe(label);
    expect(board.container.querySelector('[role="option"]')?.getAttribute("aria-label")).toContain(label);
  });

  it("shows the empty state when a board has no groups or entries", async () => {
    const board = mount(() => Promise.resolve(ready("board", [], { groupBy: "status" })));
    await settle();

    expect(board.container.querySelector(".workspace-board-status")?.textContent).toBe("No entries.");
    expect(board.container.querySelector('[role="listbox"]')).toBeNull();
  });

  it("ignores a failed page request after a newer sort query starts", async () => {
    let rejectNext!: (reason: Error) => void;
    const load = vi.fn<Load>()
      .mockResolvedValueOnce(ready("table", [row("Alpha/One.md")], { next: "next", total: 2 }))
      .mockImplementationOnce(() => new Promise((_resolve, reject) => { rejectNext = reject; }))
      .mockResolvedValueOnce(ready("table", [row("Alpha/Sorted.md")], { total: 1 }));
    const table = mount(load, { path: "Racing.md" });
    await settle();

    table.container.querySelector<HTMLButtonElement>(".saved-view-load-more")?.click();
    table.container.querySelector<HTMLElement>('[role="columnheader"]')?.click();
    await settle();
    expect(table.container.textContent).toContain("Sorted");

    rejectNext(new Error("stale page failure"));
    await settle();
    expect(table.container.textContent).toContain("Sorted");
    expect(table.container.textContent).not.toContain("stale page failure");
  });

  it("sorts a table by a header for the session only, and saves an inline spec with that sort", async () => {
    const load = vi.fn<Load>((_cursor, sort) => Promise.resolve(ready("table", sort?.[0]?.dir === "desc"
      ? [row("Alpha/Two.md"), row("Alpha/One.md")]
      : [row("Alpha/One.md"), row("Alpha/Two.md")], { inline: true, caption: null, info: "An inline view has no ID.", body: "{\"kind\":\"table\"}\n" })));
    const save = vi.fn((_sort: SavedViewSort[] | null) => Promise.resolve({ view: { ...spec("table"), id: "view" }, hash: "h" } as SavedViewDocument));
    const first = mount(load, { body: "{\"kind\":\"table\"}", save, path: "Sorted.md" });
    await settle();
    expect(first.container.querySelector(".view-block-caption")).toBeNull();
    expect(first.container.querySelector(".view-block-info")?.getAttribute("title")).toBe("An inline view has no ID.");

    const header = () => first.container.querySelector<HTMLElement>('[role="columnheader"]')!;
    header().click();
    await settle();
    const sorted = load.mock.lastCall![1]!;
    expect(sorted[0]).toEqual({ field: { file: "name" }, dir: "asc" });
    header().click();
    await settle();
    expect(load.mock.lastCall![1]![0]).toEqual({ field: { file: "name" }, dir: "desc" });
    expect(first.container.querySelector('[role="columnheader"]')?.getAttribute("aria-sort")).toBe("descending");

    (first.container.querySelector(".view-block-save") as HTMLButtonElement).click();
    await settle();
    expect(save.mock.lastCall![0]![0]).toEqual({ field: { file: "name" }, dir: "desc" });
    expect(first.container.querySelector(".view-block-save-status")?.textContent).toContain("“view”");
    cleanup?.();

    // The same block drawn again in this session keeps its sort; another note does not.
    mount(load, { body: "{\"kind\":\"table\"}", path: "Sorted.md" });
    expect(load.mock.lastCall![1]![0]).toEqual({ field: { file: "name" }, dir: "desc" });
    cleanup?.();
    mount(load, { body: "{\"kind\":\"table\"}", path: "Other.md" });
    expect(load.mock.lastCall![1]).toBeNull();
  });

  it("draws a static block read-only, capped at its row limit, and counts the rest", async () => {
    const rows = Array.from({ length: 20 }, (_, index) => row(`Alpha/Entry ${index + 1}.md`));
    rows[0] = {
      ...rows[0],
      rules: { styles: [{ target: "row", set: { style_tag: ["static-row"] } }], diagnostics: [] },
    };
    const load = vi.fn<Load>(() => Promise.resolve(ready("table", rows, { total: 26 })));
    const { container } = mount(load, { mode: "static", rowLimit: 20 });
    await settle();
    expect(container.querySelectorAll(".view-block-static-table tbody tr")).toHaveLength(20);
    expect(container.querySelector<HTMLElement>(".view-block-static-table tbody tr")?.getAttribute("data-style")).toBe("static-row");
    expect(container.querySelector(".view-block-more")?.textContent).toBe("6 more entries");
    expect(container.querySelector('[role="grid"], button')).toBeNull();
    cleanup?.();

    const listRow: QueryRow = {
      ...row("Alpha/One.md"),
      rules: { styles: [{ target: "row", set: { style_tag: ["static-row"] } }], diagnostics: [] },
    };
    const list = mount(() => Promise.resolve(ready("tree", [listRow], { total: 1 })), { mode: "static", rowLimit: 20 });
    await settle();
    expect(list.container.querySelector(".view-block-static-list")?.textContent).toBe("One");
    expect(list.container.querySelector<HTMLElement>(".view-block-static-list li")?.getAttribute("data-style")).toBe("static-row");
    expect(list.container.querySelector(".view-block-more")).toBeNull();
  });

  it("shows the core's problem, a mismatched body, or an unavailable kind as text", async () => {
    const problem = mount(() => Promise.resolve({
      status: "problem",
      body: "missing-view\n",
      diagnostic: { severity: "warning", code: "view_block_unknown_view", message: "No saved view called “missing-view”." },
    }), { body: "missing-view" });
    await settle();
    expect(problem.container.querySelector('[role="status"]')?.textContent).toBe("No saved view called “missing-view”.");
    cleanup?.();

    const mismatch = mount(() => Promise.resolve(ready("list", [row("Alpha/One.md")], { body: "other\n" })));
    await settle();
    expect(mismatch.container.textContent).toContain("does not match");
    expect(mismatch.container.textContent).not.toContain("One");
    cleanup?.();

    const graph = mount(() => Promise.resolve(ready("graph", [row("Alpha/One.md")])));
    await settle();
    expect(graph.container.textContent).toContain("graph view renderer is not available");
    cleanup?.();

    const failed = mount(() => Promise.reject(new Error("no live document")));
    await settle();
    expect(failed.container.querySelector('[role="alert"]')?.textContent).toContain("no live document");
  });
});

describe("view block refresh", () => {
  it("runs again after an index pass and keeps the pages already loaded", async () => {
    let note = "entry.md";
    const load = vi.fn(async (cursor: string | null) =>
      cursor === null ? ready("list", [row(note)], { next: "one", total: 2 }) : ready("list", [row("group.md")], { total: 2 }));
    const root = document.createElement("div");
    document.body.append(root);
    cleanup = mountViewBlock(root, { body: "entries", path: "host.md", mode: "live", load });
    await settle();
    root.querySelector<HTMLButtonElement>(".saved-view-load-more")!.click();
    await settle();

    note = "item.md";
    setState("indexVersion", (version) => version + 1);
    await settle();

    expect(root.querySelectorAll("[role='option']")).toHaveLength(2);
    expect(root.textContent).toContain("item");
    expect(root.textContent).toContain("group");
  });
});
