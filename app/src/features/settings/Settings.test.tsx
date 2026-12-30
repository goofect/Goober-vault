// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { LayoutDocument } from "../../host";

const host = vi.hoisted(() => ({ layoutReadText: vi.fn(), layoutMakerEdit: vi.fn(), themeList: vi.fn() }));
vi.mock("../../host", async (original) => ({ ...(await original<typeof import("../../host")>()), host }));

import { arrangeOpen, closeArrange } from "../arrange/arrangeState";
import { setState } from "../../state/vault";
import { Settings } from "./Settings";
import { openSettings, settingsOpen } from "./settingsState";

const layout = {
  spec: { format: 2, id: "alpha", name: "Alpha", docks: [], root: { node_type: "tabs", id: "root", panels: [] } },
  hash: "alpha-hash", read_only: false, diagnostics: [], raw: {},
} as unknown as LayoutDocument;

let root: HTMLDivElement;
let dispose: () => void;

beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) { this.open = true; };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) { this.open = false; this.dispatchEvent(new Event("close")); };
});
beforeEach(() => {
  host.themeList.mockResolvedValue({ themes: [{ id: "paper", name: "Paper" }], chosen: null });
  host.layoutReadText.mockResolvedValue({ text: "{}", hash: "read-hash" });
  host.layoutMakerEdit.mockResolvedValue({ changed: true, document: layout, text: "{}", previous_text: "{}" });
  setState({
    info: { root: "/vaults/Alpha", name: "Alpha", note_count: 1, scan_ms: 1 } as never,
    vaultKey: "a", workspaceStateLoadedFor: "a", readOnly: false,
    layoutRegistry: { layouts: [layout], diagnostics: [] }, activeLayoutId: "alpha",
  });
  openSettings();
  root = document.body.appendChild(document.createElement("div"));
  dispose = render(() => <Settings />, root);
});
afterEach(() => {
  dispose();
  closeArrange();
  document.body.replaceChildren();
  delete document.documentElement.dataset.density;
  localStorage.clear();
  setState({ info: null, vaultKey: null, layoutRegistry: null, activeLayoutId: null });
  vi.clearAllMocks();
});

const tab = (name: string) => [...root.querySelectorAll<HTMLButtonElement>("[role=tab]")].find((each) => each.textContent === name)!;
const button = (name: string) => [...root.querySelectorAll("button")].find((each) => each.textContent === name)!;
const field = <T extends HTMLElement = HTMLInputElement>(name: string) =>
  [...root.querySelectorAll("label")].find((label) => label.textContent?.startsWith(name))!.querySelector<HTMLElement>("input, select") as T;
const sent = () => (host.layoutMakerEdit.mock.calls.at(-1)![0] as { edit: unknown }).edit;

describe("settings", () => {
  it("has a tab for layout, appearance and the status bar, moved between with the arrow keys", () => {
    expect([...root.querySelectorAll("[role=tab]")].map((each) => each.textContent)).toEqual(["Layout", "Appearance", "Status bar"]);
    expect(tab("Layout").getAttribute("aria-selected")).toBe("true");
    tab("Layout").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(tab("Appearance").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(tab("Appearance"));
  });

  it("closes itself before Arrange opens", () => {
    expect(root.querySelector("select")!.textContent).toContain("Alpha");
    button("Arrange").click();
    expect(arrangeOpen()).toBe(true);
    expect(settingsOpen()).toBe(false);
  });

  it("switches this device's appearance", () => {
    tab("Appearance").click();
    field("Compact").click();
    expect(document.documentElement.dataset.density).toBe("compact");
    field("Keep the focus outline").click();
    expect(localStorage.getItem("notes.guard.focus")).toBe("off");
  });

  it("writes where the status bar is and what it shows to the layout file", async () => {
    tab("Status bar").click();
    const place = field<HTMLSelectElement>("Place");
    place.value = "top";
    place.dispatchEvent(new Event("change", { bubbles: true }));
    await vi.waitFor(() => expect(sent()).toEqual({ op: "set_status", status: { place: "top" } }));
    field("Layout list").click();
    await vi.waitFor(() => expect(sent()).toEqual({ op: "set_status", status: { place: "bottom", items: ["notes", "layout", "position"] } }));
  });
});
