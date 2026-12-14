// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ layoutSaveText: vi.fn() }));
vi.mock("../../host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../host")>()),
  host: { ...(await importOriginal<typeof import("../../host")>()).host, ...hostMock },
}));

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

  it("adds a structural node with a pointer and leaves the draft unsaved", () => {
    openEditor();
    const splitItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Split (row)")!;
    splitItem.click();
    root.querySelector<HTMLButtonElement>("button[aria-label='Add column split']")!.click();

    const draft = JSON.parse(root.querySelector<HTMLTextAreaElement>("textarea")!.value);
    expect(draft.root.children).toHaveLength(2);
    expect(draft.root.children[1]).toEqual({ type: "column", children: [{ tabs: [] }] });
    expect(root.querySelector('[role="status"]')?.textContent).toContain("Save to keep this change");
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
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

  it("removes the selected panel from the draft and leaves saving explicit", () => {
    openEditor();
    const panelItem = [...root.querySelectorAll<HTMLLIElement>("[role='treeitem']")]
      .find((item) => item.getAttribute("aria-label") === "Alpha (list)")!;
    const removeButton = root.querySelector<HTMLButtonElement>(".layout-editor-delete-panel")!;
    expect(removeButton.disabled).toBe(true);
    panelItem.click();
    expect(removeButton.disabled).toBe(false);
    removeButton.click();

    const draft = JSON.parse(root.querySelector<HTMLTextAreaElement>("textarea")!.value);
    expect(draft.root.children[0].tabs).toEqual([]);
    expect(draft.future_member.keep).toBe(true);
    expect(root.querySelector('[role="status"]')?.textContent).toContain("Save to keep this change");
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
