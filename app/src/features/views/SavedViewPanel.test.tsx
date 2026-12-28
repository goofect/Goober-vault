// @vitest-environment jsdom
import { render } from "solid-js/web";
import { createMemo, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PanelViewState, QueryRow, SavedViewDocument, SavedViewEdge, SavedViewResult, SavedViewSpec } from "../../host";

const hostMock = vi.hoisted(() => ({
  savedViewRead: vi.fn(),
  layoutPanelViewRun: vi.fn(),
  layoutPanelViewSave: vi.fn(),
  noteIdentityPath: vi.fn(),
  savedViewWriteBack: vi.fn(),
}));

vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));
import { SavedViewPanel } from "./SavedViewPanel";
import { setState } from "../../state/vault";

type TestPanelProps = Omit<Parameters<typeof SavedViewPanel>[0], "layoutId" | "panelId">;

function TestSavedViewPanel(props: TestPanelProps) {
  const panelId = createMemo(() => {
    const source = props.source;
    return source && typeof source === "object" && !Array.isArray(source)
      && typeof (source as Record<string, unknown>).view === "string"
      ? (source as Record<string, string>).view
      : "item-panel";
  });
  return <SavedViewPanel {...props} layoutId="main" panelId={panelId()} />;
}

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

it("does not expose renderer methods that send a saved view spec", async () => {
  const { host } = await vi.importActual<typeof import("../../host")>("../../host");
  expect(host).not.toHaveProperty("savedViewValidate");
  expect(host).not.toHaveProperty("savedViewSave");
});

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
  hostMock.layoutPanelViewRun.mockImplementation(async (request: { panel_id: string }) => resultFor(request.panel_id, [row("entry.md")]));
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
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();

    expect(hostMock.savedViewRead).toHaveBeenCalledWith("Alpha");
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith({
      layout_id: "main",
      panel_id: "Alpha",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
    expect(root.querySelector("[role='grid']")?.getAttribute("aria-label")).toBe("View Alpha");
    expect(root.textContent).toContain("entry");
    expect(root.querySelector(".query-table-cell[title='entry.md']")).not.toBeNull();
    expect(hostMock.layoutPanelViewSave).not.toHaveBeenCalled();
    expect(hostMock.savedViewWriteBack).not.toHaveBeenCalled();
  });

  it("uses the same typed rows in the declared list renderer", async () => {
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "list"));
    hostMock.layoutPanelViewRun.mockResolvedValueOnce(resultFor("Bravo", [row("item.md")]));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Bravo" }} followFocus={false} />, root);
    await settle();

    expect(root.querySelector("[role='listbox']")?.getAttribute("aria-label")).toBe("View Bravo");
    expect(root.querySelector("[role='option']")?.getAttribute("aria-label")).toContain("item.md");
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith({
      layout_id: "main",
      panel_id: "Bravo",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
  });

  it("renders a focused tree in a follows-focus panel and adds edges as pages load", async () => {
    setState("current", "entry.md");
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "tree"));
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(resultFor("Bravo", [row("entry.md"), row("item.md")], "next", [edge("entry.md", "item.md")]))
      .mockResolvedValueOnce(resultFor("Bravo", [row("group.md")], null, [edge("item.md", "group.md")]));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Bravo" }} followFocus={true} />, root);
    await settle();

    expect(root.querySelector("[role='tree']")?.getAttribute("aria-label")).toBe("View Bravo");
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(2);
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith({
      layout_id: "main",
      panel_id: "Bravo",
      focused_note: "entry.md",
      cursor: null,
      page_size: 100,
    });

    root.querySelector<HTMLButtonElement>("button")?.click();
    await settle();
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(3);
    expect(root.textContent).toContain("group");
  });

  it("runs an in-memory list source through its layout panel ID", async () => {
    hostMock.layoutPanelViewRun.mockResolvedValueOnce(
      resultFor("item-panel", [row("entry.md")], null, [], [{ file: "name" }]),
    );
    dispose = render(() => (
      <TestSavedViewPanel kind="list" name="Entries" source={{ folder: "/" }} followFocus={false} />
    ), root);
    await settle();

    expect(hostMock.savedViewRead).not.toHaveBeenCalled();
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith({
      layout_id: "main",
      panel_id: "item-panel",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
    expect(root.querySelector("[role='listbox']")?.getAttribute("aria-label")).toBe("Entries");
    expect(root.querySelector("[role='option']")?.textContent).toContain("entry");
    expect(root.querySelector("[role='option']")?.textContent).toContain("entry");
  });

  it("does not send a layout expression with the panel query", async () => {
    const expression = 'property("status") == "ready"';
    dispose = render(() => (
      <TestSavedViewPanel kind="list" name="Entries" source={{ expression }} followFocus={false} />
    ), root);
    await settle();

    const request = hostMock.layoutPanelViewRun.mock.calls[0][0];
    expect(request).toEqual({
      layout_id: "main",
      panel_id: "item-panel",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
    expect(JSON.stringify(request)).not.toContain(expression);
  });

  it("edits local columns and sorting, then saves an explicit view", async () => {
    const defaultFields: SavedViewResult["default_fields"] = [{ file: "name" }, { file: "path" }, { file: "modified" }, "status"];
    hostMock.layoutPanelViewRun.mockImplementation(async (request: { panel_id: string; overrides?: { fields: SavedViewResult["fields"] } }) =>
      resultFor(
        request.panel_id,
        [row("item.md")],
        null,
        [],
        request.overrides?.fields.length ? request.overrides.fields : [...defaultFields],
        ["status", "group"],
        defaultFields,
      ));
    hostMock.layoutPanelViewSave.mockImplementation(async (request: {
      id: string;
      name: string;
      fields: SavedViewSpec["fields"];
      sort: SavedViewSpec["sort"];
    }) => ({
      view: { ...makeView(request.id), name: request.name, fields: request.fields, sort: request.sort },
      hash: "saved-hash",
    }));
    const onPanelPreferencesChange = vi.fn();
    dispose = render(() => (
      <TestSavedViewPanel
        kind="table"
        name="Entries"
        source={{ folder: "/" }}
        followFocus={false}
        onPanelPreferencesChange={onPanelPreferencesChange}
      />
    ), root);
    await settle();

    expect(root.querySelector('summary[aria-label="Columns"]')).not.toBeNull();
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

    const request = hostMock.layoutPanelViewSave.mock.calls[0][0];
    expect(request).toMatchObject({ layout_id: "main", panel_id: "item-panel", id: "entries", name: "Entries" });
    expect(request.fields).toEqual([
      { file: "name" }, { file: "path" }, { file: "modified" }, "status", "group",
    ]);
    expect(request.sort[0]).toEqual({ field: "group", dir: "asc" });
    expect(onPanelPreferencesChange).toHaveBeenCalledTimes(savedPreferenceCallCount);
    expect(root.textContent).toContain("Saved entries.json");
  });

  it("saves an expression panel by layout and panel IDs without sending its expression", async () => {
    const expression = 'property("status") == "ready"';
    hostMock.layoutPanelViewSave.mockImplementation(async (request: { id: string }) => ({
      view: makeView(request.id),
      hash: "saved-hash",
    }));
    dispose = render(() => (
      <TestSavedViewPanel
        kind="table"
        source={{ expression }}
        followFocus={false}
      />
    ), root);
    await settle();

    root.querySelector<HTMLButtonElement>(".saved-view-save-button")!.click();
    await settle();
    root.querySelector<HTMLButtonElement>('.saved-view-save-form button[type="submit"]')!.click();
    await settle();

    expect(hostMock.layoutPanelViewSave).toHaveBeenCalledWith({
      layout_id: "main",
      panel_id: "item-panel",
      id: "view",
      name: "View",
      fields: [{ file: "name" }, "status"],
      sort: [
        { field: { file: "name" }, dir: "asc" },
        { field: { file: "path" }, dir: "asc" },
      ],
    });
    expect(JSON.stringify(hostMock.layoutPanelViewSave.mock.calls[0][0])).not.toContain(expression);
  });

  it("sends only column and sort changes for a saved view, and reset reads the view again", async () => {
    hostMock.layoutPanelViewRun.mockImplementation(async (request: { panel_id: string; overrides?: { fields: SavedViewResult["fields"] } }) =>
      resultFor(request.panel_id, [row("item.md")], null, [], request.overrides?.fields ?? ["status"], ["group"], ["status"]));
    const onPanelPreferencesChange = vi.fn();
    dispose = render(() => (
      <TestSavedViewPanel
        source={{ view: "Alpha" }}
        followFocus={false}
        getPanelPreferences={() => ({ fields: [{ file: "name" }, "group"], sort: [] })}
        onPanelPreferencesChange={onPanelPreferencesChange}
      />
    ), root);
    await settle();

    const request = { layout_id: "main", panel_id: "Alpha", focused_note: null, cursor: null, page_size: 100 };
    expect(hostMock.layoutPanelViewRun).toHaveBeenLastCalledWith({
      ...request,
      overrides: { fields: [{ file: "name" }, "group"], sort: [] },
    });
    root.querySelector<HTMLButtonElement>('[aria-label="Reset columns"]')!.click();
    await settle();
    expect(hostMock.layoutPanelViewRun).toHaveBeenLastCalledWith(request);
    expect(onPanelPreferencesChange).toHaveBeenLastCalledWith(null);
  });

  it("runs again after an index pass, keeping the panel on screen", async () => {
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("item.md")]));

    setState("indexVersion", (version) => version + 1);
    expect(root.textContent).not.toContain("Loading view");
    await settle();

    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(2);
    expect(root.querySelector(".query-table-cell[title='item.md']")).not.toBeNull();
  });

  it("keeps the toolbar, an open menu and the rows in place while the view is read again", async () => {
    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("entry.md")], "next", [], ["status"], ["owner"]));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    const menu = root.querySelector<HTMLDetailsElement>(".saved-view-menu")!;
    const grid = root.querySelector<HTMLElement>("[role='grid']")!;
    menu.open = true;
    const check = (name: string) => [...menu.querySelectorAll("label")]
      .find((label) => label.textContent === name)!.querySelector("input")!;
    const owner = check("owner");
    const same = () => {
      expect(root.querySelector(".saved-view-menu")).toBe(menu);
      expect(menu.open).toBe(true);
      expect(root.querySelector("[role='grid']")).toBe(grid);
      expect(check("owner")).toBe(owner);
    };

    // An index pass that changes a row.
    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("item.md")], "next", [], ["status"], ["owner"]));
    setState("indexVersion", (version) => version + 1);
    await settle();
    expect(root.querySelector(".query-table-cell[title='item.md']")).not.toBeNull();
    same();

    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("group.md")], null, [], ["status"], ["owner"]));
    root.querySelector<HTMLButtonElement>(".saved-view-load-more")!.click();
    await settle();
    expect(root.querySelector(".query-table-cell[title='group.md']")).not.toBeNull();
    expect(root.querySelector(".saved-view-load-more")).toBeNull();
    same();

    // A ticked column, read with as many rows as are loaded.
    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("item.md"), row("group.md")], null, [], ["status", "owner"], ["owner"]));
    owner.click();
    await settle();
    expect(owner.checked).toBe(true);
    expect(owner.disabled).toBe(false);
    expect(root.querySelectorAll(".query-table-header-cell")).toHaveLength(3);
    same();
  });

  it("keeps the loaded rows when a column or the sort changes", async () => {
    const page = (from: number, to: number) => Array.from({ length: to - from }, (_, index) => row(`item-${from + index}.md`));
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(resultFor("Alpha", page(0, 100), "next"))
      .mockResolvedValueOnce(resultFor("Alpha", page(100, 150)))
      .mockResolvedValue(resultFor("Alpha", page(0, 150)));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    root.querySelector<HTMLButtonElement>(".saved-view-load-more")!.click();
    await settle();

    const direction = root.querySelector<HTMLSelectElement>("[aria-label='Sort direction']")!;
    direction.value = "desc";
    direction.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(hostMock.layoutPanelViewRun.mock.lastCall![0].page_size).toBe(150);
  });

  it("restores panel preferences and clears them when columns are reset", async () => {
    const defaultFields: SavedViewResult["default_fields"] = [{ file: "name" }, { file: "path" }, { file: "modified" }, "status"];
    const [panelPreferences, setPanelPreferences] = createSignal<Pick<PanelViewState, "fields" | "sort"> | null>({
      fields: [...defaultFields, "group"],
      sort: [{ field: "group", dir: "desc" }],
    });
    hostMock.layoutPanelViewRun.mockImplementation(async (request: { panel_id: string; overrides?: { fields: SavedViewResult["fields"] } }) => resultFor(
      request.panel_id,
      [row("item.md")],
      null,
      [],
      request.overrides?.fields.length ? request.overrides.fields : [...defaultFields],
      ["status", "group"],
      defaultFields,
    ));
    const onPanelPreferencesChange = vi.fn((value: Pick<PanelViewState, "fields" | "sort"> | null) => {
      setPanelPreferences(value);
    });
    dispose = render(() => (
      <TestSavedViewPanel
        kind="table"
        name="Entries"
        source={{ folder: "/" }}
        followFocus={false}
        getPanelPreferences={panelPreferences}
        onPanelPreferencesChange={onPanelPreferencesChange}
      />
    ), root);
    await settle();

    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith(expect.objectContaining({
      layout_id: "main",
      panel_id: "item-panel",
      overrides: { fields: panelPreferences()?.fields, sort: panelPreferences()?.sort },
    }));
    const groupCheckbox = [...root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')]
      .find((input) => input.parentElement?.textContent?.trim() === "group")!;
    expect(groupCheckbox.checked).toBe(true);
    const reset = root.querySelector<HTMLButtonElement>('[aria-label="Reset columns"]')!;
    reset.click();
    await settle();

    expect(onPanelPreferencesChange).toHaveBeenLastCalledWith(null);
    expect(root.querySelector<HTMLSelectElement>('[aria-label="Sort rows by"]')?.value).toBe("file:name");
    expect(hostMock.layoutPanelViewRun.mock.calls.at(-1)?.[0]).toEqual({
      layout_id: "main",
      panel_id: "item-panel",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
  });

  it("applies restored preferences when workspace state arrives after the panel", async () => {
    const defaultFields: SavedViewResult["default_fields"] = [{ file: "name" }, { file: "path" }, { file: "modified" }, "status"];
    const [panelPreferences, setPanelPreferences] = createSignal<Pick<PanelViewState, "fields" | "sort"> | null>(null);
    hostMock.layoutPanelViewRun.mockImplementation(async (request: { panel_id: string; overrides?: { fields: SavedViewResult["fields"] } }) => resultFor(
      request.panel_id,
      [row("item.md")],
      null,
      [],
      request.overrides?.fields.length ? request.overrides.fields : defaultFields,
      ["status", "group"],
      defaultFields,
    ));
    dispose = render(() => (
      <TestSavedViewPanel
        kind="table"
        name="Entries"
        source={{ folder: "/" }}
        followFocus={false}
        getPanelPreferences={panelPreferences}
      />
    ), root);
    await settle();
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(1);

    setPanelPreferences({
      fields: [...defaultFields, "group"],
      sort: [{ field: "group", dir: "desc" }],
    });
    await settle();

    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(2);
    expect(hostMock.layoutPanelViewRun.mock.calls[1]?.[0]).toMatchObject({
      layout_id: "main",
      panel_id: "item-panel",
      overrides: {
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
    hostMock.layoutPanelViewRun.mockResolvedValueOnce(resultFor(
      "item-panel",
      [row("item.md")],
      null,
      [],
      defaultFields,
      ["status"],
      defaultFields,
    ));
    dispose = render(() => (
      <TestSavedViewPanel
        kind="table"
        name="Entries"
        source={{ folder: "/" }}
        followFocus={false}
        getPanelPreferences={panelPreferences}
        onPanelPreferencesChange={onPanelPreferencesChange}
      />
    ), root);
    await settle();

    const reset = root.querySelector<HTMLButtonElement>('[aria-label="Reset columns"]')!;
    expect(reset.getAttribute("aria-disabled")).toBeNull();
    reset.click();

    expect(onPanelPreferencesChange).toHaveBeenLastCalledWith(null);
    expect(panelPreferences()).toBeNull();
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(1);
  });

  it("uses the focused note for a focused source", async () => {
    setState("current", "entry.md");
    dispose = render(() => (
      <TestSavedViewPanel kind="table" name="Entries" source={{ focus: true }} followFocus={true} />
    ), root);
    await settle();

    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith(expect.objectContaining({
      layout_id: "main",
      panel_id: "item-panel",
      focused_note: "entry.md",
    }));
  });

  it("roots a follows-focus tree at the focused note", async () => {
    setState("current", "entry.md");
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Alpha", "tree"));
    dispose = render(() => (
      <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={true} />
    ), root);
    await settle();

    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith(expect.objectContaining({
      focused_note: "entry.md",
    }));
    expect(root.querySelector("[role='tree']")).not.toBeNull();
  });

  it("roots a pinned tree at its catalog target path", async () => {
    setState("current", "other.md");
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Alpha", "tree"));
    hostMock.noteIdentityPath.mockResolvedValueOnce("folder/entry.md");
    hostMock.layoutPanelViewRun.mockResolvedValueOnce(resultFor("Alpha", [row("folder/entry.md")]));
    dispose = render(() => (
      <SavedViewPanel
        layoutId="main"
        panelId="Alpha"
        source={{ view: "Alpha" }}
        followFocus={false}
        kind="tree"
        target={{ note: "entry-id" }}
      />
    ), root);
    await settle();

    expect(hostMock.noteIdentityPath).toHaveBeenCalledWith("entry-id");
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith(expect.objectContaining({
      layout_id: "main",
      panel_id: "Alpha",
      focused_note: "folder/entry.md",
    }));
    expect(root.querySelector("[role='tree']")).not.toBeNull();
  });

  it("uses a pinned target for a saved tree whose source needs a reference note", async () => {
    setState("current", "other.md");
    hostMock.savedViewRead.mockResolvedValueOnce({
      ...documentFor("Alpha", "tree"),
      view: { ...makeView("Alpha", "tree"), source: "focus" as const },
    });
    hostMock.noteIdentityPath.mockResolvedValueOnce("entry.md");
    hostMock.layoutPanelViewRun.mockResolvedValueOnce(resultFor("Alpha", [row("entry.md")]));
    dispose = render(() => (
      <SavedViewPanel
        layoutId="main"
        panelId="Alpha"
        source={{ view: "Alpha" }}
        followFocus={false}
        kind="tree"
        target={{ note: "entry-id" }}
      />
    ), root);
    await settle();

    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith(expect.objectContaining({ focused_note: "entry.md" }));
    expect(root.querySelector("[role='tree']")).not.toBeNull();
  });

  it("ignores a pinned tree identity reply that arrives after a newer identity version", async () => {
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Alpha", "tree"));
    let finishInitialLookup!: (path: string | null) => void;
    const initialLookup = new Promise<string | null>((resolve) => {
      finishInitialLookup = resolve;
    });
    hostMock.noteIdentityPath
      .mockReturnValueOnce(initialLookup)
      .mockResolvedValueOnce("renamed/entry.md");
    hostMock.layoutPanelViewRun.mockResolvedValueOnce(resultFor("Alpha", [row("renamed/entry.md")]));
    dispose = render(() => (
      <SavedViewPanel
        layoutId="main"
        panelId="Alpha"
        source={{ view: "Alpha" }}
        followFocus={false}
        kind="tree"
        target={{ note: "entry-id" }}
      />
    ), root);
    await settle();
    setState("noteIdentityVersion", 1);
    await settle();
    finishInitialLookup("folder/entry.md");
    await settle();

    expect(hostMock.noteIdentityPath).toHaveBeenCalledTimes(2);
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(1);
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith(expect.objectContaining({
      focused_note: "renamed/entry.md",
    }));
  });

  it("reports an unavailable pinned tree target without querying the view", async () => {
    hostMock.noteIdentityPath.mockResolvedValueOnce(null);
    dispose = render(() => (
      <SavedViewPanel
        layoutId="main"
        panelId="Alpha"
        source={{ view: "Alpha" }}
        followFocus={false}
        kind="tree"
        target={{ note: "missing-id" }}
      />
    ), root);
    await settle();

    expect(root.textContent).toContain("Pinned note unavailable. Relink this panel in the layout.");
    expect(hostMock.layoutPanelViewRun).not.toHaveBeenCalled();
  });

  it("reports a pinned tree target lookup error as unavailable", async () => {
    hostMock.noteIdentityPath.mockRejectedValueOnce(new Error("identity lookup failed"));
    dispose = render(() => (
      <SavedViewPanel
        layoutId="main"
        panelId="Alpha"
        source={{ view: "Alpha" }}
        followFocus={false}
        kind="tree"
        target={{ note: "entry-id" }}
      />
    ), root);
    await settle();

    expect(root.textContent).toContain("Pinned note unavailable. Relink this panel in the layout.");
    expect(hostMock.layoutPanelViewRun).not.toHaveBeenCalled();
  });

  it("ignores a pinned tree lookup that finishes after its target changes", async () => {
    let finishFirstLookup!: (path: string | null) => void;
    const firstLookup = new Promise<string | null>((resolve) => {
      finishFirstLookup = resolve;
    });
    const [target, setTarget] = createSignal<{ note: string }>({ note: "first-id" });
    hostMock.noteIdentityPath
      .mockReturnValueOnce(firstLookup)
      .mockResolvedValueOnce("new/entry.md");
    hostMock.layoutPanelViewRun.mockResolvedValueOnce(resultFor("Alpha", [row("new/entry.md")]));
    dispose = render(() => (
      <SavedViewPanel
        layoutId="main"
        panelId="Alpha"
        source={{ view: "Alpha" }}
        followFocus={false}
        kind="tree"
        target={target()}
      />
    ), root);
    await settle();

    setTarget({ note: "second-id" });
    await settle();
    finishFirstLookup("old/entry.md");
    await settle();

    expect(hostMock.noteIdentityPath).toHaveBeenNthCalledWith(1, "first-id");
    expect(hostMock.noteIdentityPath).toHaveBeenNthCalledWith(2, "second-id");
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(1);
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith(expect.objectContaining({
      focused_note: "new/entry.md",
    }));
  });

  it("requires a focused note in a follows-focus panel for tree views", async () => {
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Alpha", "tree"));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={true} />, root);
    await settle();

    expect(root.textContent).toContain("This tree view needs a reference note.");
    expect(hostMock.layoutPanelViewRun).not.toHaveBeenCalled();

    dispose?.();
    setState("current", "entry.md");
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "tree"));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Bravo" }} followFocus={false} />, root);
    await settle();

    expect(root.textContent).toContain("This tree view needs a reference note.");
    expect(hostMock.layoutPanelViewRun).not.toHaveBeenCalled();
  });

  it("uses the focused note for a follow-focus view and reloads when focus changes", async () => {
    setState("current", "entry.md");
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={true} />, root);
    await settle();
    setState("current", "item.md");
    await settle();

    expect(hostMock.layoutPanelViewRun).toHaveBeenNthCalledWith(1, {
      layout_id: "main",
      panel_id: "Alpha",
      focused_note: "entry.md",
      cursor: null,
      page_size: 100,
    });
    expect(hostMock.layoutPanelViewRun).toHaveBeenNthCalledWith(2, {
      layout_id: "main",
      panel_id: "Alpha",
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
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();

    expect(root.textContent).toContain("This saved view needs a reference note.");
    expect(hostMock.layoutPanelViewRun).not.toHaveBeenCalled();

    dispose?.();
    setState("current", "entry.md");
    hostMock.savedViewRead.mockResolvedValueOnce({
      ...documentFor("Bravo"),
      view: { ...makeView("Bravo"), source: "focus" as const },
    });
    dispose = render(() => <TestSavedViewPanel source={{ view: "Bravo" }} followFocus={true} />, root);
    await settle();

    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith({
      layout_id: "main",
      panel_id: "Bravo",
      focused_note: "entry.md",
      cursor: null,
      page_size: 100,
    });
  });

  function held() {
    let answer!: (value: unknown) => void;
    const promise = new Promise((resolve) => { answer = resolve; });
    hostMock.layoutPanelViewRun.mockReturnValueOnce(promise);
    return answer;
  }
  const names = () => [...root.querySelectorAll<HTMLElement>(".query-table-row .query-table-pinned")].map((cell) => cell.title);
  const indexPass = () => setState("indexVersion", (version) => version + 1);
  const loadMoreButton = () => root.querySelector<HTMLButtonElement>(".saved-view-load-more")!;
  async function firstPage() {
    hostMock.layoutPanelViewRun.mockResolvedValueOnce(resultFor("Alpha", [row("entry.md")], "next"));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
  }

  it("reads again when more entries were asked for during a refresh or a pass landed meanwhile", async () => {
    await firstPage();
    for (const passFirst of [true, false]) {
      let answerRefresh: ((value: unknown) => void) | undefined;
      if (passFirst) { answerRefresh = held(); indexPass(); }
      const answerPage = held();
      hostMock.layoutPanelViewRun.mockResolvedValueOnce(resultFor("Alpha", [row(`fresh-${passFirst}.md`)], "next"));
      loadMoreButton().click();
      if (!passFirst) indexPass();
      answerRefresh?.(resultFor("Alpha", [row("dropped.md")], "next"));
      answerPage(resultFor("Alpha", [row("item.md")], "next"));
      await settle();
      expect(names()).toEqual([`fresh-${passFirst}.md`]);
    }
  });

  it("keeps the newer of two refreshes that answer out of order", async () => {
    await firstPage();
    const older = held();
    indexPass();
    const newer = held();
    indexPass();
    older(resultFor("Alpha", [row("older.md")]));
    await settle();
    newer(resultFor("Alpha", [row("newer.md")]));
    await settle();
    expect(names()).toEqual(["newer.md"]);
  });

  it("holds Load more while a sort change is being read", async () => {
    await firstPage();
    held();
    const direction = root.querySelector<HTMLSelectElement>("[aria-label='Sort direction']")!;
    direction.value = "desc";
    direction.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(loadMoreButton().disabled).toBe(true);
  });

  it("appends pages and keeps the next-page control available until exhausted", async () => {
    hostMock.layoutPanelViewRun
      .mockResolvedValueOnce(resultFor("Alpha", [row("entry.md")], "next"))
      .mockResolvedValueOnce(resultFor("Alpha", [row("item.md")], null));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();

    const loadMore = root.querySelector<HTMLButtonElement>(".saved-view-load-more");
    expect(loadMore?.textContent).toBe("Load more entries");
    loadMore?.click();
    await settle();

    expect(hostMock.layoutPanelViewRun).toHaveBeenNthCalledWith(2, {
      layout_id: "main",
      panel_id: "Alpha",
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
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    expect(root.textContent).toContain("View could not be loaded: view is missing");
    expect(hostMock.layoutPanelViewRun).not.toHaveBeenCalled();

    dispose?.();
    hostMock.savedViewRead.mockResolvedValueOnce(documentFor("Bravo", "board"));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Bravo" }} followFocus={false} />, root);
    await settle();
    expect(root.textContent).toContain("The board view renderer is not available yet.");
    expect(root.querySelector(".saved-view-panel-host")?.getAttribute("data-view-kind")).toBe("board");
    expect(hostMock.layoutPanelViewRun).not.toHaveBeenCalled();

    dispose?.();
    dispose = render(() => <TestSavedViewPanel source={{ focus: true }} followFocus={false} />, root);
    await settle();
    expect(root.textContent).toContain("This source needs a reference note.");
    expect(hostMock.savedViewRead).toHaveBeenCalledTimes(2);
  });

  it("draws a list as a table without writing, and save keeps what is shown", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentFor("Alpha", "list"));
    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("entry.md")]));
    hostMock.layoutPanelViewSave.mockResolvedValue({ view: makeView("alpha"), hash: "saved-hash" });
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    const runs = hostMock.layoutPanelViewRun.mock.calls.length;
    const control = (label: string) => root.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!;
    expect(root.querySelector(".query-list-shell")).not.toBeNull();

    control("Show as table").click();
    await settle();
    expect(root.querySelector(".query-list-shell")).toBeNull();
    expect(root.querySelector(".saved-view-panel-host")!.getAttribute("data-view-kind")).toBe("table");
    expect(hostMock.layoutPanelViewRun.mock.calls.length).toBe(runs);
    expect(hostMock.layoutPanelViewSave).not.toHaveBeenCalled();

    control("Save as view").click();
    await settle();
    root.querySelector<HTMLButtonElement>('.saved-view-save-form button[type="submit"]')!.click();
    await settle();
    expect(hostMock.layoutPanelViewSave.mock.calls[0][0].kind).toBe("table");

    control("Show as list").click();
    await settle();
    expect(root.querySelector(".query-list-shell")).not.toBeNull();
  });

  it("narrows a list by typed text through the core, and closing the box restores it", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentFor("Alpha", "list"));
    hostMock.layoutPanelViewRun.mockImplementation(async (request: { filter?: string }) =>
      resultFor("Alpha", request.filter ? [row("item.md")] : [row("entry.md"), row("item.md")]));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    const rest = () => new Promise((done) => setTimeout(done, 200));
    const shown = () => root.querySelectorAll("[role='option']").length;
    const control = (label: string) => root.querySelector<HTMLElement>(`[aria-label="${label}"]`);
    expect(control("Filter entries")).toBeNull();

    control("Filter")!.click();
    await settle();
    const input = control("Filter entries") as HTMLInputElement;
    expect(document.activeElement).toBe(input);
    input.value = " item ";
    input.dispatchEvent(new InputEvent("input", { bubbles: true }));
    await rest();
    await settle();
    expect(hostMock.layoutPanelViewRun.mock.lastCall![0]).toMatchObject({ filter: "item", cursor: null });
    expect(shown()).toBe(1);
    // The same box, so typing carries on.
    expect(control("Filter entries")).toBe(input);
    expect(hostMock.layoutPanelViewSave).not.toHaveBeenCalled();

    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    await settle();
    expect(control("Filter entries")).toBeNull();
    expect(hostMock.layoutPanelViewRun.mock.lastCall![0]).not.toHaveProperty("filter");
    expect(shown()).toBe(2);
  });

  it("ends an open menu inside its panel", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentFor("Alpha"));
    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("entry.md")]));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    const menu = root.querySelector<HTMLDetailsElement>(".saved-view-menu")!;
    const content = menu.querySelector<HTMLElement>(".saved-view-menu-content")!;
    root.querySelector(".saved-view-panel")!.getBoundingClientRect = () => ({ bottom: 400 }) as DOMRect;
    content.getBoundingClientRect = () => ({ top: 200 }) as DOMRect;
    menu.open = true;
    menu.dispatchEvent(new Event("toggle"));
    expect(content.style.maxHeight).toBe("min(18rem, 192px)");
  });

  it("closes a view menu on Escape, on a press outside and when the other one opens", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentFor("Alpha"));
    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("entry.md")]));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    const [columns, sort] = [...root.querySelectorAll<HTMLDetailsElement>(".saved-view-menu")];
    const press = (target: Element) => target.dispatchEvent(new Event("pointerdown", { bubbles: true }));

    columns.open = true;
    press(columns.querySelector("input")!);
    expect(columns.open).toBe(true);
    press(root.querySelector("[role='grid']")!);
    expect(columns.open).toBe(false);

    columns.open = true;
    columns.querySelector("input")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect(columns.open).toBe(false);

    columns.open = true;
    sort.open = true;
    sort.dispatchEvent(new Event("toggle"));
    expect(columns.open).toBe(false);
    expect(sort.open).toBe(true);
  });

  it("shows each view control as an icon with its name", async () => {
    hostMock.savedViewRead.mockResolvedValue(documentFor("Alpha"));
    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("entry.md")]));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    const controls = [...root.querySelectorAll(".saved-view-toolbar > .icon-button, .saved-view-toolbar > details > summary")];
    expect(controls.map((control) => control.getAttribute("aria-label"))).toEqual(["Columns", "Sort", "Filter", "Show as list", "Reset columns", "Save as view"]);
    for (const control of controls) {
      expect(control.textContent).toBe("");
      expect(control.querySelector("svg")).not.toBeNull();
      expect(control.getAttribute("data-tip")).toBe(control.getAttribute("aria-label"));
    }
  });

  it("reads a view again after it could not be read", async () => {
    hostMock.savedViewRead.mockRejectedValueOnce(new Error("view is busy")).mockResolvedValue(documentFor("Alpha"));
    hostMock.layoutPanelViewRun.mockResolvedValue(resultFor("Alpha", [row("entry.md")]));
    dispose = render(() => <TestSavedViewPanel source={{ view: "Alpha" }} followFocus={false} />, root);
    await settle();
    expect(root.querySelector("[role='alert']")?.textContent).toContain("view is busy");
    root.querySelector<HTMLButtonElement>(".panel-state-retry")!.click();
    await settle();
    expect(root.textContent).toContain("entry");
    expect(root.querySelector("[role='alert']")).toBeNull();
  });

  it("ignores an older read after the panel source changes", async () => {
    let finishFirst!: (document: SavedViewDocument) => void;
    hostMock.savedViewRead
      .mockImplementationOnce(() => new Promise((resolve) => { finishFirst = resolve; }))
      .mockResolvedValueOnce(documentFor("Bravo"));
    hostMock.layoutPanelViewRun.mockImplementation(async (request: { panel_id: string }) => resultFor(request.panel_id, [row("item.md")]));
    const [source, setSource] = createSignal({ view: "Alpha" });
    dispose = render(() => <TestSavedViewPanel source={source()} followFocus={false} />, root);
    setSource({ view: "Bravo" });
    await settle();
    finishFirst(documentFor("Alpha"));
    await settle();

    expect(root.querySelector("[role='grid']")?.getAttribute("aria-label")).toBe("View Bravo");
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledTimes(1);
    expect(hostMock.layoutPanelViewRun).toHaveBeenCalledWith({
      layout_id: "main",
      panel_id: "Bravo",
      focused_note: null,
      cursor: null,
      page_size: 100,
    });
  });
});
