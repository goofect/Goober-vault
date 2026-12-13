// @vitest-environment jsdom
import { render } from "solid-js/web";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PanelViewState, QueryRow, SavedViewDocument, SavedViewEdge, SavedViewResult, SavedViewSpec } from "../../host";

const hostMock = vi.hoisted(() => ({
  savedViewRead: vi.fn(),
  savedViewRun: vi.fn(),
  noteIdentityPath: vi.fn(),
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
  tree: kind === "tree" ? { predicate: "owner", dir: "outgoing", depth: 4 } : null,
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

const documentFor = (id: string, kind?: SavedViewSpec["kind"]): SavedViewDocument => ({
  view: makeView(id, kind),
  hash: "view-hash",
});

const resultFor = (
  id: string,
  rows: QueryRow[],
  next: string | null = null,
  edges: SavedViewEdge[] = [],
  fields: SavedViewResult["fields"] = ["status"],
  availableFields: string[] = [],
  defaultFields: SavedViewResult["default_fields"] = fields,
): SavedViewResult => ({
  view_id: id,
  fields,
  default_fields: defaultFields,
  available_fields: availableFields,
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
  hostMock.noteIdentityPath.mockResolvedValue(null);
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
    dispose = render(() => <SavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();

    expect(hostMock.savedViewRead).toHaveBeenCalledWith("Alpha");
    expect(hostMock.savedViewRun).toHaveBeenCalledWith({
      id: "Alpha",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
    expect(root.querySelector("[role='grid']")?.getAttribute("aria-label")).toBe("View Alpha");
    expect(root.textContent).toContain("entry");
    expect(root.querySelector(".query-table-cell[title='entry.md']")).not.toBeNull();
    expect(hostMock.savedViewSave).not.toHaveBeenCalled();
    expect(hostMock.savedViewWriteBack).not.toHaveBeenCalled();
  });

  it("uses the same typed rows in the declared list renderer", async () => {
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "list"));
    hostMock.savedViewRun.mockResolvedValueOnce(resultFor("Bravo", [row("item.md")]));
    dispose = render(() => <SavedViewPanel source={{ view: "Bravo" }} followFocus={false} />, root);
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
    dispose = render(() => <SavedViewPanel source={{ view: "Bravo" }} followFocus={true} />, root);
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
    expect(root.textContent).toContain("group");
  });

  it("runs an in-memory list source through the saved-view renderer with explicit defaults", async () => {
    hostMock.savedViewRun.mockResolvedValueOnce(
      resultFor("panel", [row("entry.md")], null, [], [{ field: { file: "name" } }]),
    );
    dispose = render(() => (
      <SavedViewPanel kind="list" name="Entries" source={{ folder: "/" }} followFocus={false} />
    ), root);
    await settle();

    expect(hostMock.savedViewRead).not.toHaveBeenCalled();
    expect(hostMock.savedViewRun).toHaveBeenCalledWith({
      id: "panel",
      focused_note: null,
      cursor: null,
      page_size: 100,
      view: {
        id: "panel",
        name: "Entries",
        kind: "list",
        source: {
          scope: "notes",
          schema: null,
          folder: "/",
          tag: null,
          links_to: null,
          links_from: null,
          where: null,
        },
        fields: [],
        sort: [],
        group_by: null,
        column_field: null,
        tree: null,
        edge_predicates: [],
        rules: [],
        on_drop: null,
        on_connect: null,
      },
    });
    expect(root.querySelector("[role='listbox']")?.getAttribute("aria-label")).toBe("Entries");
    expect(root.querySelector("[role='option']")?.textContent).toContain("entry");
    expect(root.querySelector("[role='option']")?.textContent).toContain("entry.md");
  });

  it("edits local columns and sorting, then saves an explicit view", async () => {
    const defaultFields: SavedViewResult["default_fields"] = [{ file: "name" }, { file: "path" }, { file: "modified" }, "status"];
    hostMock.savedViewRun.mockImplementation(async (request: { id: string; view?: SavedViewSpec }) =>
      resultFor(
        request.id,
        [row("item.md")],
        null,
        [],
        request.view?.fields.length ? request.view.fields : [...defaultFields],
        ["status", "group"],
        defaultFields,
      ));
    hostMock.savedViewSave.mockImplementation(async (request: { view: SavedViewSpec }) => ({
      view: request.view,
      hash: "saved-hash",
    }));
    const onPanelPreferencesChange = vi.fn();
    dispose = render(() => (
      <SavedViewPanel
        kind="table"
        name="Entries"
        source={{ folder: "/" }}
        followFocus={false}
        onPanelPreferencesChange={onPanelPreferencesChange}
      />
    ), root);
    await settle();

    expect(root.textContent).toContain("Columns");
    const groupCheckbox = [...root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')]
      .find((input) => input.parentElement?.textContent?.trim() === "group")!;
    groupCheckbox.checked = true;
    groupCheckbox.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();

    const sortBy = root.querySelector<HTMLSelectElement>('[aria-label="Sort rows by"]')!;
    sortBy.value = "group";
    sortBy.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    const savedPreferenceCallCount = onPanelPreferencesChange.mock.calls.length;
    expect(onPanelPreferencesChange).toHaveBeenLastCalledWith({
      fields: [...defaultFields, "group"],
      sort: [{ field: "group", dir: "asc" }],
    });

    root.querySelector<HTMLButtonElement>(".saved-view-save-button")!.click();
    await settle();
    root.querySelector<HTMLButtonElement>('.saved-view-save-form button[type="submit"]')!.click();
    await settle();

    const request = hostMock.savedViewSave.mock.calls[0][0];
    expect(request.expected_hash).toBeNull();
    expect(request.view.id).toBe("entries");
    expect(request.view.fields).toEqual([
      { file: "name" }, { file: "path" }, { file: "modified" }, "status", "group",
    ]);
    expect(request.view.sort[0]).toEqual({ field: "group", dir: "asc" });
    expect(onPanelPreferencesChange).toHaveBeenCalledTimes(savedPreferenceCallCount);
    expect(root.textContent).toContain("Saved entries.json");
  });

  it("sends only column and sort changes for a saved view, and reset reads the view again", async () => {
    hostMock.savedViewRun.mockImplementation(async (request: { id: string; overrides?: { fields: SavedViewResult["fields"] } }) =>
      resultFor(request.id, [row("item.md")], null, [], request.overrides?.fields ?? ["status"], ["group"], ["status"]));
    const onPanelPreferencesChange = vi.fn();
    dispose = render(() => (
      <SavedViewPanel
        source={{ view: "Alpha" }}
        followFocus={false}
        getPanelPreferences={() => ({ fields: [{ file: "name" }, "group"], sort: [] })}
        onPanelPreferencesChange={onPanelPreferencesChange}
      />
    ), root);
    await settle();

    const request = { id: "Alpha", focused_note: null, cursor: null, page_size: 100 };
    expect(hostMock.savedViewRun).toHaveBeenLastCalledWith({
      ...request,
      overrides: { fields: [{ file: "name" }, "group"], sort: [] },
    });
    [...root.querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent === "Reset columns")!.click();
    await settle();
    expect(hostMock.savedViewRun).toHaveBeenLastCalledWith(request);
    expect(onPanelPreferencesChange).toHaveBeenLastCalledWith(null);
  });

  it("runs again after an index pass, keeping the panel on screen", async () => {
    dispose = render(() => <SavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    hostMock.savedViewRun.mockResolvedValue(resultFor("Alpha", [row("item.md")]));

    setState("indexVersion", (version) => version + 1);
    expect(root.textContent).not.toContain("Loading view");
    await settle();

    expect(hostMock.savedViewRun).toHaveBeenCalledTimes(2);
    expect(root.querySelector(".query-table-cell[title='item.md']")).not.toBeNull();
  });

  it("restores panel preferences and clears them when columns are reset", async () => {
    const defaultFields: SavedViewResult["default_fields"] = [{ file: "name" }, { file: "path" }, { file: "modified" }, "status"];
    const [panelPreferences, setPanelPreferences] = createSignal<Pick<PanelViewState, "fields" | "sort"> | null>({
      fields: [...defaultFields, "group"],
      sort: [{ field: "group", dir: "desc" }],
    });
    hostMock.savedViewRun.mockImplementation(async (request: { id: string; view?: SavedViewSpec }) => resultFor(
      request.id,
      [row("item.md")],
      null,
      [],
      request.view?.fields.length ? request.view.fields : [...defaultFields],
      ["status", "group"],
      defaultFields,
    ));
    const onPanelPreferencesChange = vi.fn((value: Pick<PanelViewState, "fields" | "sort"> | null) => {
      setPanelPreferences(value);
    });
    dispose = render(() => (
      <SavedViewPanel
        kind="table"
        name="Entries"
        source={{ folder: "/" }}
        followFocus={false}
        getPanelPreferences={panelPreferences}
        onPanelPreferencesChange={onPanelPreferencesChange}
      />
    ), root);
    await settle();

    expect(hostMock.savedViewRun).toHaveBeenCalledWith(expect.objectContaining({
      view: expect.objectContaining({ fields: panelPreferences()?.fields, sort: panelPreferences()?.sort }),
    }));
    const groupCheckbox = [...root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')]
      .find((input) => input.parentElement?.textContent?.trim() === "group")!;
    expect(groupCheckbox.checked).toBe(true);
    const reset = [...root.querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent === "Reset columns")!;
    reset.click();
    await settle();

    expect(onPanelPreferencesChange).toHaveBeenLastCalledWith(null);
    expect(hostMock.savedViewRun.mock.calls.at(-1)?.[0]).toMatchObject({
      view: {
        fields: defaultFields,
        sort: [{ field: { file: "name" }, dir: "asc" }, { field: { file: "path" }, dir: "asc" }],
      },
    });
  });

  it("applies restored preferences when workspace state arrives after the panel", async () => {
    const defaultFields: SavedViewResult["default_fields"] = [{ file: "name" }, { file: "path" }, { file: "modified" }, "status"];
    const [panelPreferences, setPanelPreferences] = createSignal<Pick<PanelViewState, "fields" | "sort"> | null>(null);
    hostMock.savedViewRun.mockImplementation(async (request: { id: string; view?: SavedViewSpec }) => resultFor(
      request.id,
      [row("item.md")],
      null,
      [],
      request.view?.fields.length ? request.view.fields : defaultFields,
      ["status", "group"],
      defaultFields,
    ));
    dispose = render(() => (
      <SavedViewPanel
        kind="table"
        name="Entries"
        source={{ folder: "/" }}
        followFocus={false}
        getPanelPreferences={panelPreferences}
      />
    ), root);
    await settle();
    expect(hostMock.savedViewRun).toHaveBeenCalledTimes(1);

    setPanelPreferences({
      fields: [...defaultFields, "group"],
      sort: [{ field: "group", dir: "desc" }],
    });
    await settle();

    expect(hostMock.savedViewRun).toHaveBeenCalledTimes(2);
    expect(hostMock.savedViewRun.mock.calls[1]?.[0]).toMatchObject({
      view: {
        fields: [...defaultFields, "group"],
        sort: [{ field: "group", dir: "desc" }],
      },
    });
    expect([...root.querySelectorAll("[role='columnheader']")].map((header) => header.textContent?.trim()))
      .toContain("group");
  });

  it("can clear a stored panel preference that currently matches the defaults", async () => {
    const defaultFields: SavedViewResult["default_fields"] = [{ file: "name" }, { file: "path" }, { file: "modified" }, "status"];
    const defaultSort = [
      { field: { file: "name" as const }, dir: "asc" as const },
      { field: { file: "path" as const }, dir: "asc" as const },
    ];
    const [panelPreferences, setPanelPreferences] = createSignal<Pick<PanelViewState, "fields" | "sort"> | null>({
      fields: defaultFields,
      sort: defaultSort,
    });
    const onPanelPreferencesChange = vi.fn((value: Pick<PanelViewState, "fields" | "sort"> | null) => {
      setPanelPreferences(value);
    });
    hostMock.savedViewRun.mockResolvedValueOnce(resultFor(
      "panel",
      [row("item.md")],
      null,
      [],
      defaultFields,
      ["status"],
      defaultFields,
    ));
    dispose = render(() => (
      <SavedViewPanel
        kind="table"
        name="Entries"
        source={{ folder: "/" }}
        followFocus={false}
        getPanelPreferences={panelPreferences}
        onPanelPreferencesChange={onPanelPreferencesChange}
      />
    ), root);
    await settle();

    const reset = [...root.querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent === "Reset columns")!;
    expect(reset.disabled).toBe(false);
    reset.click();

    expect(onPanelPreferencesChange).toHaveBeenLastCalledWith(null);
    expect(panelPreferences()).toBeNull();
    expect(hostMock.savedViewRun).toHaveBeenCalledTimes(1);
  });

  it("uses the focused note for a focused source", async () => {
    setState("current", "entry.md");
    dispose = render(() => (
      <SavedViewPanel kind="table" name="Entries" source={{ focus: true }} followFocus={true} />
    ), root);
    await settle();

    expect(hostMock.savedViewRun).toHaveBeenCalledWith(expect.objectContaining({
      focused_note: "entry.md",
      view: expect.objectContaining({ kind: "table", source: "focus" }),
    }));
  });

  it("roots a follows-focus tree at the focused note", async () => {
    setState("current", "entry.md");
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Alpha", "tree"));
    dispose = render(() => (
      <SavedViewPanel source={{ view: "Alpha" }} followFocus={true} />
    ), root);
    await settle();

    expect(hostMock.savedViewRun).toHaveBeenCalledWith(expect.objectContaining({
      focused_note: "entry.md",
    }));
    expect(root.querySelector("[role='tree']")).not.toBeNull();
  });

  it("requires a focused note in a follows-focus panel for tree views", async () => {
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Alpha", "tree"));
    dispose = render(() => <SavedViewPanel source={{ view: "Alpha" }} followFocus={true} />, root);
    await settle();

    expect(root.textContent).toContain("This tree view needs a reference note.");
    expect(hostMock.savedViewRun).not.toHaveBeenCalled();

    dispose?.();
    setState("current", "entry.md");
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "tree"));
    dispose = render(() => <SavedViewPanel source={{ view: "Bravo" }} followFocus={false} />, root);
    await settle();

    expect(root.textContent).toContain("This tree view needs a reference note.");
    expect(hostMock.savedViewRun).not.toHaveBeenCalled();
  });

  it("uses the focused note for a follow-focus view and reloads when focus changes", async () => {
    setState("current", "entry.md");
    dispose = render(() => <SavedViewPanel source={{ view: "Alpha" }} followFocus={true} />, root);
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

  it("requires a reference note when the referenced saved view uses focus", async () => {
    const focusedView = {
      ...documentFor("Alpha"),
      view: { ...makeView("Alpha"), source: "focus" as const },
    };
    hostMock.savedViewRead.mockResolvedValueOnce(focusedView);
    dispose = render(() => <SavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();

    expect(root.textContent).toContain("This saved view needs a reference note.");
    expect(hostMock.savedViewRun).not.toHaveBeenCalled();

    dispose?.();
    setState("current", "entry.md");
    hostMock.savedViewRead.mockResolvedValueOnce({
      ...documentFor("Bravo"),
      view: { ...makeView("Bravo"), source: "focus" as const },
    });
    dispose = render(() => <SavedViewPanel source={{ view: "Bravo" }} followFocus={true} />, root);
    await settle();

    expect(hostMock.savedViewRun).toHaveBeenCalledWith({
      id: "Bravo",
      focused_note: "entry.md",
      cursor: null,
      page_size: 100,
    });
  });

  it("appends pages and keeps the next-page control available until exhausted", async () => {
    hostMock.savedViewRun
      .mockResolvedValueOnce(resultFor("Alpha", [row("entry.md")], "next"))
      .mockResolvedValueOnce(resultFor("Alpha", [row("item.md")], null));
    dispose = render(() => <SavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();

    const loadMore = root.querySelector<HTMLButtonElement>(".saved-view-load-more");
    expect(loadMore?.textContent).toBe("Load more entries");
    loadMore?.click();
    await settle();

    expect(hostMock.savedViewRun).toHaveBeenNthCalledWith(2, {
      id: "Alpha",
      focused_note: null,
      cursor: "next",
      page_size: 100,
    });
    expect(root.textContent).toContain("entry");
    expect(root.textContent).toContain("item");
    expect(root.querySelector(".saved-view-load-more")).toBeNull();
  });

  it("shows missing, unsupported, and invalid focused-source states without writing", async () => {
    hostMock.savedViewRead.mockRejectedValueOnce(new Error("view is missing"));
    dispose = render(() => <SavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    expect(root.textContent).toContain("View could not be loaded: view is missing");
    expect(hostMock.savedViewRun).not.toHaveBeenCalled();

    dispose?.();
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "board"));
    dispose = render(() => <SavedViewPanel source={{ view: "Bravo" }} followFocus={false} />, root);
    await settle();
    expect(root.textContent).toContain("The board view renderer is not available yet.");
    expect(root.querySelector(".saved-view-panel-host")?.getAttribute("data-view-kind")).toBe("board");
    expect(hostMock.savedViewRun).not.toHaveBeenCalled();

    dispose?.();
    dispose = render(() => <SavedViewPanel source={{ focus: true }} followFocus={false} />, root);
    await settle();
    expect(root.textContent).toContain("This source needs a reference note.");
    expect(hostMock.savedViewRead).toHaveBeenCalledTimes(2);
  });

  it("ignores an older read after the panel source changes", async () => {
    let finishFirst!: (document: SavedViewDocument) => void;
    hostMock.savedViewRead
      .mockImplementationOnce(() => new Promise((resolve) => { finishFirst = resolve; }))
      .mockResolvedValueOnce(documentFor("Bravo"));
    hostMock.savedViewRun.mockImplementation(async (request: { id: string }) => resultFor(request.id, [row("item.md")]));
    const [source, setSource] = createSignal({ view: "Alpha" });
    dispose = render(() => <SavedViewPanel source={source()} followFocus={false} />, root);
    setSource({ view: "Bravo" });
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
