// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LayoutDocument, LayoutStatus } from "../../host";

const host = vi.hoisted(() => ({
  layoutReadText: vi.fn(),
  layoutMakerEdit: vi.fn(),
  layoutSaveText: vi.fn(),
  processMetrics: vi.fn(),
}));
vi.mock("../../host", async (original) => ({ ...(await original<typeof import("../../host")>()), host }));

vi.mock("../catalog/CatalogStatus", () => ({ CatalogStatus: () => null }));

import defaultLayout from "../workspace/defaultLayout.json";
import { ContextMenu } from "../file-tree/ContextMenu";
import { setState, state } from "../../state/vault";
import { StatusBar } from "./StatusBar";
import { closeSettings, settingsOpen } from "../settings/settingsState";

const layout = (status?: LayoutStatus, id = "alpha") => ({
  spec: { format: 2, id, name: "Alpha", docks: [], root: { node_type: "tabs", id: "root", panels: [] }, ...(status ? { status } : {}) },
  hash: `${id}-hash`, read_only: false, diagnostics: [], raw: {},
}) as unknown as LayoutDocument;

let root: HTMLDivElement;
let dispose: () => void;

function mount(status?: LayoutStatus) {
  setState({
    info: { root: "/vaults/Alpha", name: "Alpha", note_count: 2, scan_ms: 1 } as never,
    vaultKey: "a", workspaceStateLoadedFor: "a", readOnly: false, error: null, notice: null, diagnostics: [],
    layoutRegistry: { layouts: [layout(status)], diagnostics: [] }, activeLayoutId: "alpha", current: null,
  });
  root = document.body.appendChild(document.createElement("div"));
  dispose = render(() => <><StatusBar /><ContextMenu /></>, root);
}

const bar = () => root.querySelector<HTMLElement>("[data-part=statusbar]")!;
const text = () => [...root.querySelectorAll("[data-part=status-item]")].map((item) => item.textContent);
const choose = (label: string) =>
  [...root.querySelectorAll<HTMLButtonElement>("[role^='menuitem']")].find((item) => item.textContent === label)!.click();
const sent = () => (host.layoutMakerEdit.mock.calls.at(-1)![0] as { edit: { status: LayoutStatus | null } }).edit.status;

beforeEach(() => {
  host.processMetrics.mockResolvedValue(null);
  host.layoutReadText.mockResolvedValue({ text: "{}", hash: "read-hash" });
  host.layoutMakerEdit.mockImplementation(async ({ edit }) => ({ changed: true, document: layout(edit.status ?? undefined), text: "{}", previous_text: "{}" }));
});
afterEach(() => {
  dispose();
  document.body.replaceChildren();
  setState({ info: null, vaultKey: null, layoutRegistry: null, activeLayoutId: null });
  vi.clearAllMocks();
});

describe("the status bar", () => {
  it("shows the app's own items when the layout says nothing", () => {
    mount();
    expect(bar().dataset.place).toBe("bottom");
    expect(text()).toEqual(["2 notes", ""]);
  });

  it("has a button for Settings", () => {
    mount();
    bar().querySelector<HTMLButtonElement>("button[aria-label=Settings]")!.click();
    expect(settingsOpen()).toBe(true);
    closeSettings();
  });

  it("shows what the layout names, in that order, with its buttons", () => {
    mount({ place: "top", items: ["arrange", { command: "new-note", label: "Add" }, "notes"] });
    expect(bar().dataset.place).toBe("top");
    expect(text()).toEqual(["Layout editor", "Add", "2 notes"]);
  });

  it("still says what is wrong when it is hidden", () => {
    mount({ place: "hidden" });
    expect(text()).toEqual([]);
    // Anything but the spacer would keep the bar on screen (workspace.css).
    expect([...bar().children].map((child) => child.getAttribute("data-part"))).toEqual(["status-spacer"]);
    setState("error", "The note could not be saved.");
    expect(bar().textContent).toContain("The note could not be saved.");
  });

  it("is changed from its right-click menu, which writes the layout file", async () => {
    mount();
    const rightClick = (target: Element) => target.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    rightClick(bar());
    choose("Note count");
    await vi.waitFor(() => expect(text()).not.toContain("2 notes"));
    expect(sent()).toEqual({ place: "bottom", items: ["position"] });
    rightClick(bar());
    choose("Note count");
    await vi.waitFor(() => expect(text()[0]).toBe("2 notes"));
    rightClick(root.querySelector("[data-status-item='0']")!);
    choose("Move right");
    await vi.waitFor(() => expect(sent()?.items?.[1]).toBe("notes"));
    rightClick(bar());
    choose("Move the bar to the top");
    await vi.waitFor(() => expect(bar().dataset.place).toBe("top"));
    rightClick(bar());
    choose("Reset the status bar");
    await vi.waitFor(() => expect(bar().dataset.place).toBe("bottom"));
    expect(sent()).toBeNull();
  });

  it("makes a layout file for the first change to the built-in layout", async () => {
    mount();
    setState({ layoutRegistry: { layouts: [], diagnostics: [] }, activeLayoutId: null });
    host.layoutSaveText.mockResolvedValue(layout({ place: "top" }, "layout-1"));
    const { placeStatus } = await import("./statusSetting");
    await placeStatus("top");
    const saved = JSON.parse((host.layoutSaveText.mock.calls[0]![0] as { raw_json: string }).raw_json);
    expect(saved).toMatchObject({ id: "layout-1", status: { place: "top" }, root: defaultLayout.root });
    expect(state.activeLayoutId).toBe("layout-1");
  });

  it("writes nothing in a read-only folder", async () => {
    mount();
    setState("readOnly", true);
    const { placeStatus } = await import("./statusSetting");
    await placeStatus("top");
    expect(host.layoutMakerEdit).not.toHaveBeenCalled();
    expect(state.notice).toContain("read-only");
  });
});
