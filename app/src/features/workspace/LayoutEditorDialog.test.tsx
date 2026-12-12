// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ layoutSave: vi.fn() }));
vi.mock("../../host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../host")>()),
  host: hostMock,
}));

import type { LayoutDocument } from "../../host";
import { setState, state } from "../../state/vault";
import { LayoutEditorDialog } from "./LayoutEditorDialog";

const showModalDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "showModal");
const closeDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "close");
let root: HTMLDivElement;
let dispose: (() => void) | undefined;

const documentFor = (hash = "hash-alpha"): LayoutDocument => ({
  spec: {
    format: 1,
    id: "alpha",
    name: null,
    root: { node_type: "tabs", id: "root", panels: [] },
    docks: [],
  },
  hash,
  read_only: false,
  diagnostics: [],
  raw: { format: 1, id: "alpha", root: { id: "root", type: "tabs", panels: [] }, extra: { keep: true } },
});

function openEditor() {
  window.dispatchEvent(new CustomEvent("workspace:layout-edit"));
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
  hostMock.layoutSave.mockReset();
  setState({
    activeLayoutId: "alpha",
    layoutRegistry: { layouts: [documentFor()], diagnostics: [] },
    readOnly: false,
    vaultKey: "vault-alpha",
  });
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  setState({ activeLayoutId: null, layoutRegistry: null, readOnly: false, vaultKey: null });
  if (showModalDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "showModal", showModalDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  if (closeDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "close", closeDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
  vi.restoreAllMocks();
});

describe("layout JSON editor", () => {
  it("opens the active declared layout and shows unknown members", () => {
    dispose = render(() => <LayoutEditorDialog />, root);
    openEditor();

    expect(root.querySelector("dialog")?.open).toBe(true);
    expect(root.querySelector<HTMLTextAreaElement>("textarea")?.value).toContain('"extra"');
    expect(root.querySelector<HTMLTextAreaElement>("textarea")?.value).toContain('"keep": true');
  });

  it("blocks invalid JSON before the Host save", () => {
    dispose = render(() => <LayoutEditorDialog />, root);
    openEditor();
    const editor = root.querySelector<HTMLTextAreaElement>("textarea")!;
    editor.value = "{";
    editor.dispatchEvent(new Event("input", { bubbles: true }));

    expect(root.querySelector("[role='alert']")?.textContent).toContain("JSON cannot be saved");
    expect(root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")?.disabled).toBe(true);
    expect(hostMock.layoutSave).not.toHaveBeenCalled();
  });

  it("saves edited JSON against the opening hash and preserves unknown members", async () => {
    const original = documentFor();
    const raw = { ...(original.raw as Record<string, unknown>), name: "Bravo" };
    const saved = { ...documentFor("hash-bravo"), raw };
    hostMock.layoutSave.mockResolvedValue(saved);
    dispose = render(() => <LayoutEditorDialog />, root);
    openEditor();
    const editor = root.querySelector<HTMLTextAreaElement>("textarea")!;
    editor.value = `${JSON.stringify(raw, null, 2)}\n`;
    editor.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();

    await vi.waitFor(() => expect(hostMock.layoutSave).toHaveBeenCalledOnce());
    expect(hostMock.layoutSave).toHaveBeenCalledWith({ id: "alpha", raw, expected_hash: "hash-alpha" });
    await vi.waitFor(() => expect(state.layoutRegistry?.layouts[0]?.hash).toBe("hash-bravo"));
    expect(state.layoutRegistry?.layouts[0]?.raw).toEqual(raw);
    expect(root.querySelector("[role='status']")?.textContent).toContain("Layout saved.");
  });

  it("reports a revision conflict without replacing the registry document", async () => {
    hostMock.layoutSave.mockRejectedValue({ code: "stale_plan", message: "layout changed since it was read" });
    dispose = render(() => <LayoutEditorDialog />, root);
    openEditor();
    root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")!.click();

    await vi.waitFor(() => expect(root.querySelector("[role='status']")?.textContent).toContain("Layout was not saved"));
    expect(state.layoutRegistry?.layouts[0]?.hash).toBe("hash-alpha");
  });

  it("keeps read-only layouts viewable without enabling save", () => {
    setState("readOnly", true);
    dispose = render(() => <LayoutEditorDialog />, root);
    openEditor();

    expect(root.querySelector<HTMLTextAreaElement>("textarea")?.readOnly).toBe(true);
    expect(root.querySelector<HTMLButtonElement>(".layout-editor-actions button:last-child")?.disabled).toBe(true);
    expect(hostMock.layoutSave).not.toHaveBeenCalled();
  });

  it("explains that fallback editing awaits its recorded mapping decision", () => {
    setState("activeLayoutId", null);
    dispose = render(() => <LayoutEditorDialog />, root);
    openEditor();

    expect(root.querySelector("[role='status']")?.textContent).toContain("file-tree mapping is decided");
    expect(root.querySelector("textarea")).toBeNull();
    expect(hostMock.layoutSave).not.toHaveBeenCalled();
  });

  it("does not restore focus into a closed command dialog", async () => {
    const palette = document.createElement("dialog");
    const input = document.createElement("input");
    palette.append(input);
    root.append(palette);
    input.focus();
    dispose = render(() => <LayoutEditorDialog />, root);
    openEditor();
    await Promise.resolve();
    root.querySelector<HTMLButtonElement>("[aria-label='Close layout editor']")!.click();

    expect(document.activeElement).not.toBe(input);
  });
});
