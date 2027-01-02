// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ layoutSaveText: vi.fn(), layoutEditDraft: vi.fn() }));
vi.mock("../../host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../host")>()),
  host: { ...(await importOriginal<typeof import("../../host")>()).host, ...hostMock },
}));

import defaultLayout from "./defaultLayout.json";
import type { LayoutDocument } from "../../host";
import { setState, state } from "../../state/vault";
import { LayoutEditor } from "./LayoutEditor";

const showModalDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "showModal");
const closeDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "close");
let root: HTMLDivElement;
let dispose: (() => void) | undefined;

const layout = (): LayoutDocument => ({
  spec: {
    format: 2,
    id: "layout-main",
    name: "Alpha",
    root: { node_type: "tabs", id: "root", panels: [] },
    docks: [],
  },
  hash: "hash-before",
  read_only: false,
  diagnostics: [],
  raw: {
    format: 2,
    id: "layout-main",
    name: "Alpha",
    root: {
      type: "row",
      weights: [1],
      children: [{ tabs: [{ id: "item", name: "Alpha", kind: "list", extension: { keep: true } }] }],
    },
    future_member: { keep: true },
  },
});

function openEditor() {
  const opener = document.createElement("button");
  opener.textContent = "Open layout editor";
  document.body.append(opener);
  opener.focus();
  window.dispatchEvent(new CustomEvent("workspace:layout-edit", { detail: { layoutId: "layout-main" } }));
  return opener;
}

function openFallbackEditor() {
  setState("activeLayoutId", null);
  const opener = document.createElement("button");
  opener.textContent = "Open fallback editor";
  document.body.append(opener);
  opener.focus();
  window.dispatchEvent(new CustomEvent("workspace:layout-edit", { detail: { layoutId: null } }));
  return opener;
}

beforeEach(() => {
  root = document.createElement("div");
  document.body.append(root);
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", {
    configurable: true,
    value(this: HTMLDialogElement) { this.setAttribute("open", ""); },
  });
  Object.defineProperty(HTMLDialogElement.prototype, "close", {
    configurable: true,
    value(this: HTMLDialogElement) {
      this.removeAttribute("open");
      this.dispatchEvent(new Event("close"));
    },
  });
  setState("vaultKey", "vault-alpha");
  setState("readOnly", false);
  setState("activeLayoutId", "layout-main");
  setState("layoutRegistry", { layouts: [layout()], diagnostics: [] });
  hostMock.layoutSaveText.mockReset();
  hostMock.layoutEditDraft.mockReset();
  dispose = render(() => <LayoutEditor />, root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  document.querySelectorAll("body > button").forEach((button) => button.remove());
  if (showModalDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "showModal", showModalDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  if (closeDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "close", closeDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
  setState("vaultKey", null);
  setState("readOnly", false);
  setState("activeLayoutId", null);
  setState("layoutRegistry", null);
  setState("notice", null);
  vi.restoreAllMocks();
});

describe("layout JSON editor", () => {
  it("opens the current layout copy and cancels without writing", () => {
    const opener = openEditor();
    const dialog = root.querySelector<HTMLDialogElement>("dialog")!;
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    expect(dialog.open).toBe(true);
    expect(root.querySelector("h2")?.textContent).toContain("Alpha");
    expect(textarea.value).toContain('"future_member"');
    root.querySelector<HTMLButtonElement>(".layout-editor-actions button")!.click();
    expect(dialog.open).toBe(false);
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(opener);
  });

  it("shows a nested layout outline with keyboard-reachable selected entries", () => {
    openEditor();
    expect(root.querySelector("[role='tree']")).not.toBeNull();
    const rootItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Root")!;
    const panelItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Alpha (list)")!;
    expect(root.querySelector("nav[aria-label='Layout structure']")).not.toBeNull();
    expect(rootItem.tabIndex).toBe(0);
    expect(rootItem.getAttribute("role")).toBe("treeitem");
    expect(rootItem.getAttribute("aria-selected")).toBe("true");
    expect(rootItem.querySelector(":scope > .layout-editor-tree-label")?.textContent).toBe("Root");
    const panelLabel = panelItem.querySelector<HTMLElement>(":scope > .layout-editor-tree-label");
    expect(panelLabel?.textContent).toBe("Alpha (list)");
    panelItem.focus();
    panelLabel?.click();
    expect(panelItem.getAttribute("aria-selected")).toBe("true");
    expect(rootItem.getAttribute("aria-selected")).toBe("false");
  });

  it("generates panel fields from the selected descriptor and previews draft changes", () => {
    openEditor();
    const panelItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Alpha (list)")!;
    panelItem.focus();

    const name = root.querySelector<HTMLInputElement>("input[aria-label='Panel name']");
    const kind = root.querySelector<HTMLSelectElement>("select[aria-label='Panel kind']");
    const preview = root.querySelector<HTMLElement>("[aria-label='Layout preview']");
    expect(name?.value).toBe("Alpha");
    expect(kind?.value).toBe("list");
    expect(preview?.textContent).toContain("Alpha");

    name!.value = "Bravo";
    name!.dispatchEvent(new Event("input", { bubbles: true }));

    const draft = JSON.parse(root.querySelector<HTMLTextAreaElement>("textarea")!.value);
    expect(draft.root.children[0].tabs[0].name).toBe("Bravo");
    expect(draft.root.children[0].tabs[0].extension).toEqual({ keep: true });
    expect(root.querySelector("[role='treeitem'][aria-label='Bravo (list)']")).not.toBeNull();
    expect(preview?.textContent).toContain("Bravo");
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
  });

  it("keeps Unicode panel names intact in the generated form and preview", () => {
    openEditor();
    root.querySelector<HTMLLIElement>("[aria-label='Alpha (list)']")!.focus();
    const name = root.querySelector<HTMLInputElement>("input[aria-label='Panel name']")!;
    const panelName = "Māori café — 東京 🧑🏽‍💻";

    name.value = panelName;
    name.dispatchEvent(new Event("input", { bubbles: true }));

    const draft = JSON.parse(root.querySelector<HTMLTextAreaElement>("textarea")!.value);
    expect(draft.root.children[0].tabs[0].name).toBe(panelName);
    expect(root.querySelector("[aria-label='Layout preview']")?.textContent).toContain(panelName);
    expect(
      [...root.querySelectorAll<HTMLElement>("[role='treeitem']")]
        .some((item) => item.getAttribute("aria-label") === `${panelName} (list)`),
    ).toBe(true);
  });

  it("edits generated source and tree fields while retaining undeclared members", () => {
    const current = layout();
    const panel = (current.raw as { root: { children: Array<{ tabs: Array<Record<string, unknown>> }> } })
      .root.children[0].tabs[0];
    Object.assign(panel, {
      kind: "tree",
      source: { schema: "Alpha", extension: { keep: true } },
      predicate: "connects",
      dir: "outgoing",
      depth: 4,
    });
    setState("layoutRegistry", { layouts: [current], diagnostics: [] });
    openEditor();
    root.querySelector<HTMLLIElement>("[aria-label='Alpha (tree)']")!.focus();

    const sourceKind = root.querySelector<HTMLSelectElement>("select[aria-label='Source kind']")!;
    expect(sourceKind.value).toBe("schema");
    expect(root.querySelector<HTMLInputElement>("input[aria-label='Tree relation']")?.value).toBe("connects");
    expect(root.querySelector<HTMLSelectElement>("select[aria-label='Tree direction']")?.value).toBe("outgoing");

    sourceKind.value = "tag";
    sourceKind.dispatchEvent(new Event("change", { bubbles: true }));
    const sourceValue = root.querySelector<HTMLInputElement>("input[aria-label='Source value']")!;
    sourceValue.value = "Beta";
    sourceValue.dispatchEvent(new Event("input", { bubbles: true }));
    const predicate = root.querySelector<HTMLInputElement>("input[aria-label='Tree relation']")!;
    predicate.value = "links-to";
    predicate.dispatchEvent(new Event("input", { bubbles: true }));

    const draft = JSON.parse(root.querySelector<HTMLTextAreaElement>("textarea")!.value);
    expect(draft.root.children[0].tabs[0]).toMatchObject({
      source: { tag: "Beta", extension: { keep: true } },
      predicate: "links-to",
      dir: "outgoing",
      depth: 4,
      extension: { keep: true },
    });
  });

  it("keeps unsupported panel kinds and their data intact in the generated form", () => {
    const current = layout();
    const panel = (current.raw as { root: { children: Array<{ tabs: Array<Record<string, unknown>> }> } })
      .root.children[0].tabs[0];
    Object.assign(panel, { kind: "future_kind", future_member: { keep: true } });
    setState("layoutRegistry", { layouts: [current], diagnostics: [] });
    openEditor();
    root.querySelector<HTMLLIElement>("[aria-label='Alpha (future_kind)']")!.focus();

    expect(root.querySelector<HTMLSelectElement>("select[aria-label='Panel kind']")?.value).toBe("future_kind");
    root.querySelector<HTMLInputElement>("input[aria-label='Panel name']")!.value = "Bravo";
    root.querySelector<HTMLInputElement>("input[aria-label='Panel name']")!
      .dispatchEvent(new Event("input", { bubbles: true }));

    const draft = JSON.parse(root.querySelector<HTMLTextAreaElement>("textarea")!.value);
    expect(draft.root.children[0].tabs[0]).toMatchObject({
      kind: "future_kind",
      name: "Bravo",
      future_member: { keep: true },
    });
  });

  it("shows an accessible preview message for invalid JSON without changing the draft", () => {
    openEditor();
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    textarea.value = "{ invalid";
    textarea.dispatchEvent(new Event("input", { bubbles: true }));

    expect(root.querySelector("[aria-label='Layout preview']")?.textContent).toContain("valid JSON");
    expect(textarea.value).toBe("{ invalid");
  });

  it("edits the code fallback as a draft and creates a declared layout on first save", async () => {
    const opener = openFallbackEditor();
    expect(root.querySelector("h2")?.textContent).toContain("Create layout from fallback");
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    const fallbackDraft = JSON.parse(textarea.value);
    expect(fallbackDraft).toMatchObject({ root: defaultLayout.root, docks: defaultLayout.docks });
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();

    const id = root.querySelector<HTMLInputElement>("input[aria-label='Layout ID']")!;
    id.value = "layout-created";
    id.dispatchEvent(new Event("input", { bubbles: true }));
    const name = root.querySelector<HTMLInputElement>("input[aria-label='Layout name']")!;
    name.value = "Alpha";
    name.dispatchEvent(new Event("input", { bubbles: true }));
    const savedRaw = JSON.parse(textarea.value);
    const created = {
      ...layout(),
      spec: { ...layout().spec, id: "layout-created", name: "Alpha" },
      hash: "hash-created",
      raw: savedRaw,
    };
    hostMock.layoutSaveText.mockResolvedValue(created);

    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();

    await vi.waitFor(() => expect(hostMock.layoutSaveText).toHaveBeenCalledOnce());
    expect(hostMock.layoutSaveText).toHaveBeenCalledWith({
      id: "layout-created",
      raw_json: JSON.stringify(savedRaw, null, 2),
      expected_hash: null,
    });
    await vi.waitFor(() => expect(state.activeLayoutId).toBe("layout-created"));
    expect(state.layoutRegistry?.layouts.map(({ spec }) => spec.id)).toEqual(["layout-created", "layout-main"]);
    expect(root.querySelector("dialog")?.open).toBe(false);
    expect(document.activeElement).toBe(opener);
  });

  it("keeps a fallback draft open when its create-only file action finds an existing ID", async () => {
    openFallbackEditor();
    const id = root.querySelector<HTMLInputElement>("input[aria-label='Layout ID']")!;
    id.value = "layout-main";
    id.dispatchEvent(new Event("input", { bubbles: true }));
    const draft = root.querySelector<HTMLTextAreaElement>("textarea")!.value;
    hostMock.layoutSaveText.mockRejectedValue(new Error("layout 'layout-main' already exists"));

    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();

    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("already exists"));
    expect(root.querySelector("dialog")?.open).toBe(true);
    expect(root.querySelector<HTMLTextAreaElement>("textarea")?.value).toBe(draft);
    expect(hostMock.layoutSaveText).toHaveBeenCalledWith(expect.objectContaining({
      id: "layout-main",
      expected_hash: null,
    }));
    expect(state.activeLayoutId).toBeNull();
  });

  it("saves an existing layout copy through the create-only path", async () => {
    openEditor();
    root.querySelector<HTMLButtonElement>("button[aria-label='Save as new layout']")!.click();
    const id = root.querySelector<HTMLInputElement>("input[aria-label='Layout ID']")!;
    await vi.waitFor(() => expect(document.activeElement).toBe(id));
    id.value = "layout-copy";
    id.dispatchEvent(new Event("input", { bubbles: true }));
    const savedRaw = JSON.parse(root.querySelector<HTMLTextAreaElement>("textarea")!.value);
    const copy = {
      ...layout(),
      spec: { ...layout().spec, id: "layout-copy" },
      hash: "hash-copy",
      raw: savedRaw,
    };
    hostMock.layoutSaveText.mockResolvedValue(copy);

    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();

    await vi.waitFor(() => expect(hostMock.layoutSaveText).toHaveBeenCalledOnce());
    expect(hostMock.layoutSaveText).toHaveBeenCalledWith({
      id: "layout-copy",
      raw_json: JSON.stringify(savedRaw, null, 2),
      expected_hash: null,
    });
    await vi.waitFor(() => expect(state.activeLayoutId).toBe("layout-copy"));
    expect(state.layoutRegistry?.layouts.map(({ spec }) => spec.id)).toEqual(["layout-copy", "layout-main"]);
  });

  it("disables outdent for the only child of a split with unknown members", () => {
    const current = layout();
    current.raw = {
      format: 2,
      id: "layout-main",
      name: "Alpha",
      root: {
        type: "row",
        children: [
          { type: "column", future_member: { keep: true }, children: [{ tabs: [] }] },
          { tabs: [] },
        ],
      },
    };
    setState("layoutRegistry", { layouts: [current], diagnostics: [] });
    openEditor();

    root.querySelector<HTMLLIElement>("[data-layout-key='root/node/children/0/children/0']")!.click();
    const outdent = [...root.querySelectorAll<HTMLButtonElement>(".layout-editor-tree-actions button")]
      .find((button) => button.textContent?.trim() === "Outdent");

    expect(outdent?.disabled).toBe(true);
  });

  it("moves tree selection with arrow keys", () => {
    openEditor();
    const rootItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Root")!;
    const splitItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Split (row)")!;

    rootItem.focus();
    rootItem.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(document.activeElement).toBe(splitItem);
    expect(splitItem.getAttribute("aria-selected")).toBe("true");
    splitItem.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect((document.activeElement as HTMLLIElement).getAttribute("aria-label")).toBe("Tab group");
  });

  const editedDraft = (mutate: (draft: any) => void) => {
    const draft = structuredClone(layout().raw) as any;
    mutate(draft);
    return { raw_json: JSON.stringify(draft, null, 2) + "\n", changed: true };
  };
  const treeItem = (label: string) => [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
    .find((item) => item.getAttribute("aria-label") === label)!;
  const actionButton = (label: string) => [...root.querySelectorAll<HTMLButtonElement>(".layout-editor-tree-actions button")]
    .find((button) => (button.getAttribute("aria-label") ?? button.textContent?.trim()) === label)!;
  const draftText = () => root.querySelector<HTMLTextAreaElement>("textarea")!.value;

  it("adds a structural node through the core and leaves the draft unsaved", async () => {
    hostMock.layoutEditDraft.mockResolvedValue(editedDraft((draft) => {
      draft.root.children.push({ type: "column", children: [{ tabs: [] }] });
      draft.root.weights.push(1);
    }));
    openEditor();
    treeItem("Split (row)").click();
    root.querySelector<HTMLButtonElement>("button[aria-label='Add column split']")!.click();

    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("Save to keep this change"));
    expect(hostMock.layoutEditDraft).toHaveBeenCalledWith({
      id: "layout-main",
      raw_json: JSON.stringify(layout().raw, null, 2),
      edit: { op: "add_node", node: ["root"], kind: "column" },
    });
    const draft = JSON.parse(draftText());
    expect(draft.root.children[1]).toEqual({ type: "column", children: [{ tabs: [] }] });
    expect(treeItem("Split (column)").getAttribute("aria-selected")).toBe("true");
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
  });

  it("sends add panel, split, and merge as core edits for the selected tab group", async () => {
    openEditor();
    treeItem("Tab group").click();
    const kind = root.querySelector<HTMLSelectElement>("select[aria-label='New panel kind']")!;
    kind.value = "table";
    kind.dispatchEvent(new Event("change", { bubbles: true }));

    hostMock.layoutEditDraft.mockResolvedValueOnce(editedDraft((draft) => {
      draft.root.children[0].tabs.push({ kind: "table" });
    }));
    actionButton("Add panel to group").click();
    await vi.waitFor(() => expect(hostMock.layoutEditDraft).toHaveBeenCalledTimes(1));
    expect(hostMock.layoutEditDraft.mock.calls[0][0].edit).toEqual({
      op: "add_panel",
      group: ["root", "children", 0],
      index: 1,
      panel: { kind: "table" },
    });
    await vi.waitFor(() => expect(actionButton("Split group into row").disabled).toBe(false));

    hostMock.layoutEditDraft.mockResolvedValueOnce({ raw_json: draftText(), changed: false });
    actionButton("Split group into column").click();
    await vi.waitFor(() => expect(hostMock.layoutEditDraft).toHaveBeenCalledTimes(2));
    expect(hostMock.layoutEditDraft.mock.calls[1][0].edit).toEqual({
      op: "split_pane",
      node: ["root", "children", 0],
      direction: "column",
    });
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("does not apply"));

    // The first group has no previous group, so merging is a local no-op and never reaches the core.
    actionButton("Merge into previous group").click();
    expect(hostMock.layoutEditDraft).toHaveBeenCalledTimes(2);
  });

  it("offers every panel kind, and starts one with what its kind needs", async () => {
    openEditor();
    treeItem("Tab group").click();
    const kind = root.querySelector<HTMLSelectElement>("select[aria-label='New panel kind']")!;
    kind.value = "ornament";
    expect(kind.value).toBe("ornament");
    kind.dispatchEvent(new Event("change", { bubbles: true }));
    hostMock.layoutEditDraft.mockResolvedValueOnce({ raw_json: draftText(), changed: false });
    actionButton("Add panel to group").click();
    await vi.waitFor(() => expect(hostMock.layoutEditDraft).toHaveBeenCalledTimes(1));
    expect(hostMock.layoutEditDraft.mock.calls[0][0].edit.panel).toEqual({ kind: "ornament", ornament: "burst" });
  });

  it("merges a later tab group into the one before it", async () => {
    openEditor();
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    const raw = layout().raw as any;
    raw.root.children.push({ tabs: [{ id: "other", kind: "list" }] });
    raw.root.weights = [1, 1];
    textarea.value = JSON.stringify(raw, null, 2);
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
    treeItem("Tab group");
    root.querySelector<HTMLLIElement>("[data-layout-key='root/node/children/1']")!.click();
    hostMock.layoutEditDraft.mockResolvedValue({ raw_json: textarea.value, changed: true });

    actionButton("Merge into previous group").click();
    await vi.waitFor(() => expect(hostMock.layoutEditDraft).toHaveBeenCalledOnce());
    expect(hostMock.layoutEditDraft.mock.calls[0][0].edit).toEqual({
      op: "merge_panes",
      source: ["root", "children", 1],
      target: ["root", "children", 0],
    });
  });

  it("shows the core's refusal and keeps the draft when an edit is rejected", async () => {
    hostMock.layoutEditDraft.mockRejectedValue({ code: "invalid_query", message: "layout would be rejected by the reader" });
    openEditor();
    const before = draftText();
    treeItem("Split (row)").click();
    root.querySelector<HTMLButtonElement>("button[aria-label='Add row split']")!.click();

    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("rejected by the reader"));
    expect(draftText()).toBe(before);
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
  });

  it("discards a core edit when the draft text changed while it ran", async () => {
    let resolve!: (value: unknown) => void;
    hostMock.layoutEditDraft.mockReturnValue(new Promise((done) => { resolve = done; }));
    openEditor();
    treeItem("Split (row)").click();
    root.querySelector<HTMLButtonElement>("button[aria-label='Add row split']")!.click();
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    const typed = textarea.value.replace('"Alpha"', '"Typed"');
    textarea.value = typed;
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
    resolve(editedDraft((draft) => { draft.root.children.push({ tabs: [] }); }));

    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("discarded"));
    expect(draftText()).toBe(typed);
  });

  it("saves a CRLF-formatted JSON draft", async () => {
    openEditor();
    const rawJson = JSON.stringify(layout().raw, null, 2).replace(/\n/g, "\r\n");
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    textarea.value = rawJson;
    const draft = textarea.value;
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
    hostMock.layoutSaveText.mockResolvedValue({ ...layout(), raw: JSON.parse(draft) });

    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();
    await vi.waitFor(() => expect(hostMock.layoutSaveText).toHaveBeenCalledOnce());
    expect(hostMock.layoutSaveText).toHaveBeenCalledWith({
      id: "layout-main",
      raw_json: draft,
      expected_hash: "hash-before",
    });
  });

  it("keeps a BOM-prefixed draft available without applying tree edits or saving invalid JSON", async () => {
    openEditor();
    const rawJson = `\uFEFF${JSON.stringify(layout().raw, null, 2)}`;
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    textarea.value = rawJson;
    textarea.dispatchEvent(new Event("input", { bubbles: true }));

    expect(root.querySelector<HTMLButtonElement>("button[aria-label='Add tab group']")?.disabled).toBe(true);
    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("valid JSON"));
    expect(textarea.value).toBe(rawJson);
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
  });

  it("keeps an empty draft local and does not send it to the host", async () => {
    openEditor();
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    textarea.value = "";
    textarea.dispatchEvent(new Event("input", { bubbles: true }));

    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(0);
    expect(root.querySelector<HTMLButtonElement>("button[aria-label='Add tab group']")?.disabled).toBe(true);
    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("valid JSON"));
    expect(textarea.value).toBe("");
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
  });

  it("removes the selected panel through the core and leaves saving explicit", async () => {
    hostMock.layoutEditDraft.mockResolvedValue(editedDraft((draft) => { draft.root.children[0].tabs = []; }));
    openEditor();
    const panelItem = treeItem("Alpha (list)");
    const removeButton = root.querySelector<HTMLButtonElement>(".layout-editor-delete-panel")!;
    expect(removeButton.disabled).toBe(true);
    panelItem.click();
    expect(removeButton.disabled).toBe(false);
    removeButton.click();

    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("Save to keep this change"));
    expect(hostMock.layoutEditDraft.mock.calls[0][0].edit).toEqual({
      op: "remove_panel",
      panel: ["root", "children", 0, "tabs", 0],
    });
    const draft = JSON.parse(draftText());
    expect(draft.root.children[0].tabs).toEqual([]);
    expect(draft.future_member.keep).toBe(true);
    expect(removeButton.disabled).toBe(true);
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
  });

  it("keeps invalid JSON local and submits the original text with the read hash", async () => {
    openEditor();
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    textarea.value = "{ invalid";
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("valid JSON"));
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();

    const rawJson = JSON.stringify({
      format: 2,
      id: "layout-main",
      root: { tabs: [{ id: "entry", name: "Bravo", kind: "table", source: { focus: true }, follow_focus: true }] },
      future_member: { keep: true },
    }, null, 2);
    const saved = { ...layout(), hash: "hash-after", raw: JSON.parse(rawJson) };
    hostMock.layoutSaveText.mockResolvedValue(saved);
    textarea.value = rawJson;
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
    expect([...root.querySelectorAll<HTMLButtonElement>(".layout-editor-tree-item")].some((button) => button.textContent === "Bravo (table)")).toBe(true);
    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();
    await vi.waitFor(() => expect(hostMock.layoutSaveText).toHaveBeenCalledOnce());
    expect(hostMock.layoutSaveText).toHaveBeenCalledWith({ id: "layout-main", raw_json: rawJson, expected_hash: "hash-before" });
    await vi.waitFor(() => expect(state.layoutRegistry?.layouts[0]?.hash).toBe("hash-after"));
    expect(root.querySelector("dialog")?.open).toBe(false);
  });

  it("shows a stale revision conflict and leaves the draft open", async () => {
    openEditor();
    const splitItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Split (row)")!;
    splitItem.click();
    root.querySelector<HTMLButtonElement>("button[aria-label='Add column split']")!.click();
    const draft = root.querySelector<HTMLTextAreaElement>("textarea")!.value;
    hostMock.layoutSaveText.mockRejectedValue({ code: "revision_conflict", message: "layout changed on disk" });
    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("layout changed on disk"));
    expect(root.querySelector("dialog")?.open).toBe(true);
    expect(root.querySelector<HTMLTextAreaElement>("textarea")?.value).toBe(draft);
    expect(hostMock.layoutSaveText).toHaveBeenCalledWith({
      id: "layout-main",
      raw_json: draft,
      expected_hash: "hash-before",
    });
  });

  it("keeps the draft when the layout file becomes unavailable before save", async () => {
    openEditor();
    const splitItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Split (row)")!;
    splitItem.click();
    root.querySelector<HTMLButtonElement>("button[aria-label='Add column split']")!.click();
    const draft = root.querySelector<HTMLTextAreaElement>("textarea")!.value;
    hostMock.layoutSaveText.mockRejectedValue(new Error("layout file is unavailable"));

    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("layout file is unavailable"));
    expect(root.querySelector("dialog")?.open).toBe(true);
    expect(root.querySelector<HTMLTextAreaElement>("textarea")?.value).toBe(draft);
  });

  it("locks the draft and prevents cancellation while a save is in flight", async () => {
    openEditor();
    const splitItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Split (row)")!;
    splitItem.click();
    let resolveSave!: (saved: LayoutDocument) => void;
    hostMock.layoutSaveText.mockReturnValue(new Promise<LayoutDocument>((resolve) => {
      resolveSave = resolve;
    }));

    const saveButton = root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!;
    saveButton.click();

    expect(hostMock.layoutSaveText).toHaveBeenCalledOnce();
    expect(root.querySelector<HTMLTextAreaElement>("textarea")?.readOnly).toBe(true);
    expect(root.querySelector<HTMLButtonElement>(".layout-editor-actions button:first-child")?.disabled).toBe(true);
    expect([...root.querySelectorAll<HTMLButtonElement>(".layout-editor-tree-actions button")]
      .every((button) => button.disabled)).toBe(true);
    const cancelEvent = new Event("cancel", { cancelable: true });
    root.querySelector("dialog")!.dispatchEvent(cancelEvent);
    expect(cancelEvent.defaultPrevented).toBe(true);

    saveButton.click();
    expect(hostMock.layoutSaveText).toHaveBeenCalledOnce();
    resolveSave(layout());
    await vi.waitFor(() => expect(root.querySelector("dialog")?.open).toBe(false));
  });

  it("keeps an oversized draft open after the host reports the layout size limit", async () => {
    openEditor();
    const rawJson = JSON.stringify({
      ...layout().raw as Record<string, unknown>,
      future_member: { value: "x".repeat(1_048_600) },
    });
    const textarea = root.querySelector<HTMLTextAreaElement>("textarea")!;
    textarea.value = rawJson;
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
    hostMock.layoutSaveText.mockRejectedValue(new Error("layout file exceeds the 1048576-byte size limit"));

    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("1048576-byte size limit"));
    expect(root.querySelector("dialog")?.open).toBe(true);
    expect(textarea.value).toBe(rawJson);
    expect(hostMock.layoutSaveText).toHaveBeenCalledOnce();
  });

  it("reports a layout that disappeared before the editor opened", () => {
    setState("layoutRegistry", { layouts: [], diagnostics: [] });
    openEditor();

    expect(root.querySelector("dialog")?.open).toBe(false);
    expect(state.notice).toContain("no longer available");
  });

  it("keeps a newer-format layout readable but disables writes and tree edits", () => {
    const newer = { ...layout(), read_only: true };
    setState("layoutRegistry", { layouts: [newer], diagnostics: [] });
    openEditor();
    expect(root.querySelector("textarea")?.hasAttribute("readonly")).toBe(true);
    expect(root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")?.disabled).toBe(true);
    expect([...root.querySelectorAll<HTMLButtonElement>(".layout-editor-tree-actions button")]
      .every((button) => button.disabled)).toBe(true);
    expect(root.querySelector('[role="status"]')?.textContent).toContain("read-only");
  });
});
