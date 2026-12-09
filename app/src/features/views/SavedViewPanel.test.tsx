// @vitest-environment jsdom
import { render } from "solid-js/web";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueryRow, SavedViewDocument, SavedViewEdge, SavedViewResult, SavedViewSpec } from "../../host";

const hostMock = vi.hoisted(() => ({
  savedViewRead: vi.fn(),
  savedViewRun: vi.fn(),
  savedViewSave: vi.fn(),
  savedViewWriteBack: vi.fn(),
}));

vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));
import { SavedViewPanel } from "./SavedViewPanel";
import { setState } from "../../state/vault";

const makeView = (id: string, kind: SavedViewSpec["kind"] = "table"): SavedViewSpec => ({
  id,
  name: `View ${id}`,
  kind,
  source: "notes",
  fields: ["status"],
  sort: [],
  group_by: null,
  column_field: null,
  tree: kind === "tree" ? { predicate: "owner", direction: "down", depth: 4 } : null,
  edge_predicates: [],
  rules: [],
  on_drop: null,
  on_connect: null,
});

const row = (note: string): QueryRow => ({
  entity_id: note,
  note,
  block_id: null,
  kind: null,
  properties: [],
  formulas: {},
});

const documentFor = (id: string, kind?: SavedViewSpec["kind"]): SavedViewDocument => ({
  view: makeView(id, kind),
  hash: "view-hash",
});

const resultFor = (
  id: string,
  rows: QueryRow[],
  next: string | null = null,
  edges: SavedViewEdge[] = [],
): SavedViewResult => ({
  view_id: id,
  page: { rows, next_cursor: next },
  groups: [],
  edges,
});

const edge = (source: string, target: string): SavedViewEdge => ({
  predicate: "owner",
  source,
  target,
  origins: ["authored"],
});

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");

async function settle() {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
  vi.clearAllMocks();
  const rect = {
    x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240,
    toJSON() {},
  };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 720 });
  root = document.createElement("div");
  document.body.append(root);
  setState({ vaultKey: "Alpha", current: null, readOnly: false });
  hostMock.savedViewRead.mockImplementation(async (id: string) => documentFor(id));
  hostMock.savedViewRun.mockImplementation(async (request: { id: string }) => resultFor(request.id, [row("entry.md")]));
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  if (clientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", clientWidth);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
});

describe("SavedViewPanel", () => {
  it("loads the saved view by ID and renders its first table page read-only", async () => {
    dispose = render(() => <SavedViewPanel source="Alpha" scope="whole_vault" />, root);
    await settle();

    expect(hostMock.savedViewRead).toHaveBeenCalledWith("Alpha");
    expect(hostMock.savedViewRun).toHaveBeenCalledWith({
      id: "Alpha",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
    expect(root.querySelector("[role='grid']")?.getAttribute("aria-label")).toBe("View Alpha");
    expect(root.textContent).toContain("entry.md");
    expect(hostMock.savedViewSave).not.toHaveBeenCalled();
    expect(hostMock.savedViewWriteBack).not.toHaveBeenCalled();
  });

  it("uses the same typed rows in the declared list renderer", async () => {
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "list"));
    hostMock.savedViewRun.mockResolvedValueOnce(resultFor("Bravo", [row("item.md")]));
    dispose = render(() => <SavedViewPanel source="Bravo" scope="whole_vault" />, root);
    await settle();

    expect(root.querySelector("[role='listbox']")?.getAttribute("aria-label")).toBe("View Bravo");
    expect(root.querySelector("[role='option']")?.getAttribute("aria-label")).toContain("item.md");
    expect(hostMock.savedViewRun).toHaveBeenCalledWith({
      id: "Bravo",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
  });

  it("renders a focused tree in a follows-focus panel and adds edges as pages load", async () => {
    setState("current", "entry.md");
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "tree"));
    hostMock.savedViewRun
      .mockResolvedValueOnce(resultFor("Bravo", [row("entry.md"), row("item.md")], "next", [edge("entry.md", "item.md")]))
      .mockResolvedValueOnce(resultFor("Bravo", [row("group.md")], null, [edge("item.md", "group.md")]));
    dispose = render(() => <SavedViewPanel source="Bravo" scope="follows_focus" />, root);
    await settle();

    expect(root.querySelector("[role='tree']")?.getAttribute("aria-label")).toBe("View Bravo");
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(2);
    expect(hostMock.savedViewRun).toHaveBeenCalledWith({
      id: "Bravo",
      focused_note: "entry.md",
      cursor: null,
      page_size: 100,
    });

    root.querySelector<HTMLButtonElement>("button")?.click();
    await settle();
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(3);
    expect(root.textContent).toContain("group.md");
  });

  it("requires a focused note in a follows-focus panel for tree views", async () => {
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Alpha", "tree"));
    dispose = render(() => <SavedViewPanel source="Alpha" scope="follows_focus" />, root);
    await settle();

    expect(root.textContent).toContain("This tree view needs a focused note in a follows-focus panel.");
    expect(hostMock.savedViewRun).not.toHaveBeenCalled();

    dispose?.();
    setState("current", "entry.md");
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "tree"));
    dispose = render(() => <SavedViewPanel source="Bravo" scope="whole_vault" />, root);
    await settle();

    expect(root.textContent).toContain("This tree view needs a focused note in a follows-focus panel.");
    expect(hostMock.savedViewRun).not.toHaveBeenCalled();
  });

  it("uses the focused note for a follows-focus scope and reloads when focus changes", async () => {
    setState("current", "entry.md");
    dispose = render(() => <SavedViewPanel source="Alpha" scope="follows_focus" />, root);
    await settle();
    setState("current", "item.md");
    await settle();

    expect(hostMock.savedViewRun).toHaveBeenNthCalledWith(1, {
      id: "Alpha",
      focused_note: "entry.md",
      cursor: null,
      page_size: 100,
    });
    expect(hostMock.savedViewRun).toHaveBeenNthCalledWith(2, {
      id: "Alpha",
      focused_note: "item.md",
      cursor: null,
      page_size: 100,
    });
  });

  it("appends pages and keeps the next-page control available until exhausted", async () => {
    hostMock.savedViewRun
      .mockResolvedValueOnce(resultFor("Alpha", [row("entry.md")], "next"))
      .mockResolvedValueOnce(resultFor("Alpha", [row("item.md")], null));
    dispose = render(() => <SavedViewPanel source="Alpha" scope="whole_vault" />, root);
    await settle();

    const loadMore = root.querySelector<HTMLButtonElement>("button");
    expect(loadMore?.textContent).toBe("Load more entries");
    loadMore?.click();
    await settle();

    expect(hostMock.savedViewRun).toHaveBeenNthCalledWith(2, {
      id: "Alpha",
      focused_note: null,
      cursor: "next",
      page_size: 100,
    });
    expect(root.textContent).toContain("entry.md");
    expect(root.textContent).toContain("item.md");
    expect(root.querySelector("button")).toBeNull();
  });

  it("shows missing, unsupported, and pinned-scope states without writing", async () => {
    hostMock.savedViewRead.mockRejectedValueOnce(new Error("view is missing"));
    dispose = render(() => <SavedViewPanel source="Alpha" scope="whole_vault" />, root);
    await settle();
    expect(root.textContent).toContain("Saved view could not be loaded: view is missing");
    expect(hostMock.savedViewRun).not.toHaveBeenCalled();

    dispose?.();
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "board"));
    dispose = render(() => <SavedViewPanel source="Bravo" scope="whole_vault" />, root);
    await settle();
    expect(root.textContent).toContain("The board view renderer is not available yet.");
    expect(hostMock.savedViewRun).not.toHaveBeenCalled();

    dispose?.();
    dispose = render(() => <SavedViewPanel source="Alpha" scope="pinned" />, root);
    await settle();
    expect(root.textContent).toContain("This panel scope is not available yet.");
    expect(hostMock.savedViewRead).toHaveBeenCalledTimes(2);
  });

  it("ignores an older read after the panel source changes", async () => {
    let finishFirst!: (document: SavedViewDocument) => void;
    hostMock.savedViewRead
      .mockImplementationOnce(() => new Promise((resolve) => { finishFirst = resolve; }))
      .mockResolvedValueOnce(documentFor("Bravo"));
    hostMock.savedViewRun.mockImplementation(async (request: { id: string }) => resultFor(request.id, [row("item.md")]));
    const [source, setSource] = createSignal("Alpha");
    dispose = render(() => <SavedViewPanel source={source()} scope="whole_vault" />, root);
    setSource("Bravo");
    await settle();
    finishFirst(documentFor("Alpha"));
    await settle();

    expect(root.querySelector("[role='grid']")?.getAttribute("aria-label")).toBe("View Bravo");
    expect(hostMock.savedViewRun).toHaveBeenCalledTimes(1);
    expect(hostMock.savedViewRun).toHaveBeenCalledWith({
      id: "Bravo",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
  });
});
