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
    format: 1,
    id: "layout-main",
    name: "Alpha",
    root: { node_type: "tabs", id: "root", panels: [] },
    docks: [],
  },
  hash: "hash-before",
  read_only: false,
  diagnostics: [],
  raw: {
    format: 1,
    id: "layout-main",
    name: "Alpha",
    root: {
      id: "root",
      type: "split",
      direction: "row",
      children: [{
        weight: 1,
        node: { id: "group", type: "tabs", panels: [{ id: "item", name: "Alpha", kind: "list", extension: { keep: true } }] },
      }],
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
    const rootButton = [...root.querySelectorAll<HTMLButtonElement>(".layout-editor-tree-item")]
      .find((button) => button.textContent === "Root")!;
    const panelButton = [...root.querySelectorAll<HTMLButtonElement>(".layout-editor-tree-item")]
      .find((button) => button.textContent === "Alpha (list)")!;
    expect(root.querySelector("nav[aria-label='Layout structure']")).not.toBeNull();
    expect(rootButton.tabIndex).toBe(0);
    expect(rootButton.getAttribute("aria-current")).toBe("true");
    panelButton.focus();
    panelButton.click();
    expect(panelButton.getAttribute("aria-current")).toBe("true");
    expect(rootButton.hasAttribute("aria-current")).toBe(false);
  });

  it("removes the selected panel from the draft and leaves saving explicit", () => {
    openEditor();
    const panelButton = [...root.querySelectorAll<HTMLButtonElement>(".layout-editor-tree-item")]
      .find((button) => button.textContent === "Alpha (list)")!;
    const removeButton = root.querySelector<HTMLButtonElement>(".layout-editor-delete-panel")!;
    expect(removeButton.disabled).toBe(true);
    panelButton.click();
    expect(removeButton.disabled).toBe(false);
    removeButton.click();

    const draft = JSON.parse(root.querySelector<HTMLTextAreaElement>("textarea")!.value);
    expect(draft.root.children[0].node.panels).toEqual([]);
    expect(draft.root.children[0].node.id).toBe("group");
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
      format: 1,
      id: "layout-main",
      root: { id: "root", type: "tabs", panels: [{ id: "entry", name: "Bravo", kind: "table", source: { focus: true }, follow_focus: true }] },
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
    hostMock.layoutSaveText.mockRejectedValue({ code: "revision_conflict", message: "layout changed on disk" });
    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();
    await vi.waitFor(() => expect(root.querySelector('[role="status"]')?.textContent).toContain("layout changed on disk"));
    expect(root.querySelector("dialog")?.open).toBe(true);
  });

  it("keeps a newer-format layout readable but does not offer writes", () => {
    const newer = { ...layout(), read_only: true };
    setState("layoutRegistry", { layouts: [newer], diagnostics: [] });
    openEditor();
    expect(root.querySelector("textarea")?.hasAttribute("readonly")).toBe(true);
    expect(root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")?.disabled).toBe(true);
    expect(root.querySelector('[role="status"]')?.textContent).toContain("read-only");
  });
});
