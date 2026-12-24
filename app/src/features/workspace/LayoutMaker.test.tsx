// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({
  layoutReadText: vi.fn(),
  layoutMakerEdit: vi.fn(),
  layoutRestoreText: vi.fn(),
  layoutCopy: vi.fn(),
  layoutDelete: vi.fn(),
  layoutUndelete: vi.fn(),
  layoutSaveText: vi.fn(),
  layoutsList: vi.fn(),
  savedViewsList: vi.fn(),
}));
vi.mock("../../host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../host")>()),
  host: { ...(await importOriginal<typeof import("../../host")>()).host, ...hostMock },
}));

import type { LayoutDocument } from "../../host";
import { setState, state } from "../../state/vault";
import { LayoutMaker } from "./LayoutMaker";
import { layoutMakerOpen, openLayoutMaker } from "./layoutMakerState";

const TEXT = `${JSON.stringify({
  format: 2,
  id: "main",
  root: { type: "row", children: [{ tabs: [{ id: "a", kind: "list", name: "Alpha" }] }, { tabs: [{ id: "b", kind: "editor" }] }] },
  future_member: { keep: true },
}, null, 2)}\n`;

const document_ = (hash: string): LayoutDocument => ({
  spec: { format: 2, id: "main", name: null, root: { node_type: "tabs", id: "r", panels: [] }, docks: [] },
  hash,
  read_only: false,
  diagnostics: [],
  raw: {},
});

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
const button = (label: string) =>
  [...root.querySelectorAll<HTMLButtonElement>("button")].find((candidate) => candidate.textContent === label)!;

beforeEach(async () => {
  root = document.createElement("div");
  document.body.append(root);
  setState("vaultKey", "vault-alpha");
  setState("readOnly", false);
  setState("activeLayoutId", "main");
  setState("layoutRegistry", { layouts: [document_("h0")], diagnostics: [] });
  Object.values(hostMock).forEach((mock) => mock.mockReset());
  hostMock.savedViewsList.mockResolvedValue({ views: [], diagnostics: [] });
  hostMock.layoutsList.mockResolvedValue({ layouts: [document_("h0")], diagnostics: [] });
  hostMock.layoutReadText.mockResolvedValue({ text: TEXT, hash: "h0" });
  dispose = render(() => <LayoutMaker />, root);
  await flush();
});

afterEach(() => {
  dispose?.();
  root.remove();
  setState("vaultKey", null);
  setState("activeLayoutId", null);
  setState("layoutRegistry", null);
});

describe("layout maker sheet", () => {
  it("shows the active layout as an outline with each panel's kind and name", () => {
    const labels = [...root.querySelectorAll("[role='treeitem']")].map((item) => item.getAttribute("aria-label"));
    expect(labels).toContain("Alpha (list)");
    expect(labels).toContain("Editor (editor)");
    expect(root.querySelector("[role='tree']")).not.toBeNull();
  });

  it("writes one change through the revision-checked command with the text it read", async () => {
    const item = [...root.querySelectorAll<HTMLElement>("[role='treeitem']")].find((node) => node.getAttribute("aria-label") === "Alpha (list)")!;
    item.focus();
    hostMock.layoutMakerEdit.mockResolvedValue({
      document: document_("h1"), text: TEXT.replace("Alpha", "Entry"), previous_text: TEXT, changed: true, reapplied: false,
    });
    const rename = root.querySelector<HTMLInputElement>("section[aria-label='Selected panel'] input[type='text']")!;
    rename.value = "Entry";
    rename.dispatchEvent(new Event("change", { bubbles: true }));
    await flush();
    expect(hostMock.layoutMakerEdit).toHaveBeenCalledWith({
      id: "main",
      edit: { op: "rename_panel", panel: ["root", "children", 0, "tabs", 0], name: "Entry" },
      expected_hash: "h0",
      base_json: TEXT,
    });
  });

  // The file watcher ignores the app's own writes, so the sheet has to ask for the list itself.
  it("shows the open folder what it just wrote, without waiting for a restart", async () => {
    [...root.querySelectorAll<HTMLElement>("[role='treeitem']")].find((node) => node.getAttribute("aria-label") === "Alpha (list)")!.focus();
    hostMock.layoutMakerEdit.mockResolvedValue({
      document: document_("h1"), text: TEXT.replace("Alpha", "Entry"), previous_text: TEXT, changed: true, reapplied: false,
    });
    hostMock.layoutsList.mockResolvedValue({ layouts: [document_("h1")], diagnostics: [] });
    hostMock.layoutReadText.mockResolvedValue({ text: TEXT.replace("Alpha", "Entry"), hash: "h1" });
    const rename = root.querySelector<HTMLInputElement>("section[aria-label='Selected panel'] input[type='text']")!;
    rename.value = "Entry";
    rename.dispatchEvent(new Event("change", { bubbles: true }));
    await flush();

    expect(state.layoutRegistry?.layouts[0].hash).toBe("h1");
  });

  it("names a layout it has just made in the Layout menu", async () => {
    hostMock.layoutCopy.mockImplementation(async ({ new_id }: { new_id: string }) => {
      const made = { ...document_("n0"), spec: { ...document_("n0").spec, id: new_id } };
      hostMock.layoutsList.mockResolvedValue({ layouts: [document_("h0"), made], diagnostics: [] });
      return made;
    });
    button("Duplicate").click();
    await flush();

    expect(root.querySelector<HTMLSelectElement>("select[aria-label='Layout to edit']")!.value).toBe("main-copy");
  });

  it("undoes by restoring the exact previous text against the revision it wrote", async () => {
    hostMock.layoutMakerEdit.mockResolvedValue({
      document: document_("h1"), text: TEXT.replace("Alpha", "Entry"), previous_text: TEXT, changed: true, reapplied: false,
    });
    hostMock.layoutRestoreText.mockResolvedValue(document_("h2"));
    [...root.querySelectorAll<HTMLElement>("[role='treeitem']")].find((node) => node.getAttribute("aria-label") === "Alpha (list)")!.focus();
    const rename = root.querySelector<HTMLInputElement>("section[aria-label='Selected panel'] input[type='text']")!;
    rename.value = "Entry";
    rename.dispatchEvent(new Event("change", { bubbles: true }));
    await flush();
    button("Undo").click();
    await flush();
    expect(hostMock.layoutRestoreText).toHaveBeenCalledWith({ id: "main", text: TEXT, expected_hash: "h1" });
  });

  it("reports a refused change in the reader's words and keeps working", async () => {
    hostMock.layoutMakerEdit.mockRejectedValue(new Error("layout panel kind is not known"));
    button("Split row").click();
    [...root.querySelectorAll<HTMLElement>("[role='treeitem']")].find((node) => node.getAttribute("aria-label") === "Tab group")?.focus();
    button("Split row").click();
    await flush();
    expect(root.querySelector(".layout-maker-message")?.textContent).not.toBe("");
  });

  it("writes nothing for a file that does not parse and shows why", async () => {
    dispose?.();
    root.replaceChildren();
    hostMock.layoutReadText.mockResolvedValue({ text: "{ not json", hash: "h0" });
    dispose = render(() => <LayoutMaker />, root);
    await flush();
    expect(root.querySelector(".layout-maker-problem")?.textContent).toContain("not valid JSON");
    expect(root.querySelector("[role='tree']")).toBeNull();
    expect(hostMock.layoutMakerEdit).not.toHaveBeenCalled();
  });

  it("moves a layout to the deleted folder and offers to put it back", async () => {
    hostMock.layoutDelete.mockResolvedValue({ deleted_as: "main.1.json" });
    button("Delete").click();
    await flush();
    expect(hostMock.layoutDelete).toHaveBeenCalledWith({ id: "main", expected_hash: "h0" });
    expect(state.activeLayoutId).toBeNull();
    expect(root.textContent).toContain(".notes-app/layouts/.deleted/");
  });

  it("uses a layout only when asked", async () => {
    setState("activeLayoutId", null);
    await flush();
    expect(state.activeLayoutId).toBeNull();
    const select = root.querySelector<HTMLSelectElement>("select[aria-label='Layout to edit']")!;
    select.value = "main";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    await flush();
    expect(state.activeLayoutId).toBeNull();
    button("Use this layout").click();
    expect(state.activeLayoutId).toBe("main");
  });

  it("stays open on an Escape that belongs to an input method", () => {
    openLayoutMaker();
    const sheet = root.querySelector(".layout-maker")!;
    sheet.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, isComposing: true }));
    expect(layoutMakerOpen()).toBe(true);
    sheet.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(layoutMakerOpen()).toBe(false);
  });

  describe("docks", () => {
    const DOCK_TEXT = `${JSON.stringify({
      format: 2,
      id: "main",
      root: { tabs: [{ id: "a", kind: "editor" }] },
      docks: { left: { tabs: [{ id: "d", kind: "list", name: "Dock list" }] }, right: { tabs: [], hidden: true } },
    }, null, 2)}\n`;

    beforeEach(async () => {
      dispose?.();
      root.replaceChildren();
      hostMock.layoutReadText.mockResolvedValue({ text: DOCK_TEXT, hash: "h0" });
      dispose = render(() => <LayoutMaker />, root);
      await flush();
    });

    it("offers a keyboard-reachable control per present dock and marks hidden docks in the outline", () => {
      const group = root.querySelector("[role='group'][aria-label='Docks']")!;
      const labels = [...group.querySelectorAll("button")].map((item) => item.getAttribute("aria-label"));
      expect(labels).toEqual(["Hide the left dock", "Show the right dock"]);
      const outline = [...root.querySelectorAll("[role='treeitem']")].map((item) => item.getAttribute("aria-label"));
      expect(outline).toContain("Dock: left");
      expect(outline).toContain("Dock: right (hidden)");
    });

    it("hides a dock through the revision-checked edit", async () => {
      hostMock.layoutMakerEdit.mockResolvedValue({
        document: document_("h1"), text: DOCK_TEXT, previous_text: DOCK_TEXT, changed: true, reapplied: false,
      });
      root.querySelector<HTMLButtonElement>("button[aria-label='Hide the left dock']")!.click();
      await flush();
      expect(hostMock.layoutMakerEdit).toHaveBeenCalledWith({
        id: "main",
        edit: { op: "set_dock_hidden", dock: ["docks", "left"], hidden: true },
        expected_hash: "h0",
        base_json: DOCK_TEXT,
      });
    });

    it("shows a hidden dock and runs the registered command for it", async () => {
      hostMock.layoutMakerEdit.mockResolvedValue({
        document: document_("h1"), text: DOCK_TEXT, previous_text: DOCK_TEXT, changed: true, reapplied: false,
      });
      window.dispatchEvent(new CustomEvent("layout-maker:action", { detail: { action: "layout.maker.toggle_dock_right" } }));
      await flush();
      expect(hostMock.layoutMakerEdit).toHaveBeenCalledWith(expect.objectContaining({
        edit: { op: "set_dock_hidden", dock: ["docks", "right"], hidden: false },
      }));
    });

    it("says so instead of writing when the layout has no such dock", async () => {
      window.dispatchEvent(new CustomEvent("layout-maker:action", { detail: { action: "layout.maker.toggle_dock_bottom" } }));
      await flush();
      expect(hostMock.layoutMakerEdit).not.toHaveBeenCalled();
      expect(root.querySelector(".layout-maker-message")?.textContent).toContain("no bottom dock");
    });
  });
});
