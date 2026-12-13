// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ windowZoom: vi.fn() }));
const registryMock = vi.hoisted(() => ({ editorSessionFor: vi.fn() }));
vi.mock("./features/editor/registry", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./features/editor/registry")>()),
  editorSessionFor: registryMock.editorSessionFor,
}));
vi.mock("./host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./host")>()),
  host: hostMock,
}));

import { createRoot } from "solid-js";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { commands, commandsForCurrentWorkspace, installKeys, keyLabelsForCommand } from "./commands";
import type { LayoutDocument } from "./host";
import { onAppearanceChange } from "./state/appearance";
import { setState, state } from "./state/vault";

const toggleTheme = commands.find((command) => command.id === "toggle-theme")!.run;
const toggleDensity = commands.find((command) => command.id === "toggle-density")!.run;

describe("root appearance switching", () => {
  beforeEach(() => {
    delete document.documentElement.dataset.theme;
    delete document.documentElement.dataset.density;
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: false })));
  });

  afterEach(() => {
    delete document.documentElement.dataset.theme;
    delete document.documentElement.dataset.density;
    vi.unstubAllGlobals();
  });

  it("toggles one root data attribute", () => {
    toggleTheme();
    expect(document.documentElement.dataset.theme).toBe("dark");
    toggleTheme();
    expect(document.documentElement.dataset.theme).toBe("light");
  });

  it("chooses the opposite of the system theme when no override exists", () => {
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: true })));
    toggleTheme();
    expect(document.documentElement.dataset.theme).toBe("light");
  });

  it("switches density by setting and removing one root attribute", () => {
    toggleDensity();
    expect(document.documentElement.dataset.density).toBe("compact");
    toggleDensity();
    expect(document.documentElement.hasAttribute("data-density")).toBe(false);
  });

  it("notifies virtualized views after root appearance switches", async () => {
    let notifications = 0;
    const dispose = createRoot((dispose) => {
      onAppearanceChange(() => notifications++);
      return dispose;
    });
    try {
      toggleDensity();
      toggleTheme();
      await vi.waitFor(() => expect(notifications).toBe(2));
    } finally {
      dispose();
    }
  });
});

describe("zoom commands", () => {
  afterEach(() => {
    hostMock.windowZoom.mockReset();
    setState("error", null);
    setState("keymapFile", null);
    setState("activeLayoutId", null);
    setState("layoutRegistry", null);
    setState("current", null);
  });

  it("asks the host for one step per key and reports a failed save", async () => {
    hostMock.windowZoom.mockResolvedValue(110);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const press = (key: string) =>
      window.dispatchEvent(new KeyboardEvent("keydown", { key, metaKey: isMac, ctrlKey: !isMac }));
    press("=");
    press("-");
    press("0");
    expect(hostMock.windowZoom.mock.calls).toEqual([["in"], ["out"], ["reset"]]);

    hostMock.windowZoom.mockRejectedValueOnce({ code: "workspace_state_invalid", message: "Workspace state is invalid." });
    press("=");
    await vi.waitFor(() => expect(state.error).toContain("Zoom could not be saved"));
    uninstall();
  });

  it("overlays fallback bindings and lets a later declared binding win", () => {
    setState("keymapFile", {
      bindings: [
        { chord: "mod+p", command: "zoom-in", when: null },
        { chord: "mod+p", command: "zoom-out", when: null },
      ],
      diagnostics: [],
    });
    hostMock.windowZoom.mockResolvedValue(110);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const shortcut = new KeyboardEvent("keydown", {
      key: "p",
      cancelable: true,
      metaKey: isMac,
      ctrlKey: !isMac,
    });
    window.dispatchEvent(shortcut);

    expect(shortcut.defaultPrevented).toBe(true);
    expect(hostMock.windowZoom).toHaveBeenCalledOnce();
    expect(hostMock.windowZoom).toHaveBeenCalledWith("out");
    uninstall();
  });

  it("unbinds built-in defaults with a null or minus-prefixed command", () => {
    setState("keymapFile", {
      bindings: [
        { chord: "mod+=", command: null, when: null },
        { chord: "mod+-", command: "-zoom-out", when: "panel == 'record'" },
        { chord: "mod+0", command: "-zoom-in", when: null },
      ],
      diagnostics: [],
    });
    hostMock.windowZoom.mockResolvedValue(100);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const record = document.createElement("section");
    record.dataset.panelKind = "record";
    document.body.append(record);
    const press = (target: EventTarget, key: string) => target.dispatchEvent(new KeyboardEvent("keydown", {
      key, bubbles: true, cancelable: true, metaKey: isMac, ctrlKey: !isMac,
    }));

    press(window, "=");
    press(record, "-");
    expect(hostMock.windowZoom).not.toHaveBeenCalled();
    press(window, "-");
    press(window, "0");
    expect(hostMock.windowZoom.mock.calls).toEqual([["out"], ["reset"]]);
    expect(keyLabelsForCommand("zoom-in")).toEqual([]);
    expect(keyLabelsForCommand("zoom-out")).toEqual(["Mod+-"]);

    uninstall();
    record.remove();
  });

  it("resolves keybindings for declared dock-toggle commands", () => {
    const layout: LayoutDocument = {
      spec: {
        format: 1,
        id: "layout-a",
        name: null,
        root: { node_type: "tabs", id: "root", panels: [] },
        docks: [{
          id: "dock-left",
          side: "left",
          size: 0.2,
          strip: "folded",
          root: { node_type: "tabs", id: "dock-tabs", panels: [] },
        }],
      },
      hash: "hash",
      read_only: false,
      diagnostics: [],
      raw: {},
    };
    setState("layoutRegistry", { layouts: [layout], diagnostics: [] });
    setState("activeLayoutId", "layout-a");
    setState("keymapFile", {
      bindings: [{ chord: "mod+d", command: "dock.toggle.dock-left", when: null }],
      diagnostics: [],
    });
    const onToggle = vi.fn();
    window.addEventListener("workspace:toggle-dock", onToggle);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    window.dispatchEvent(new KeyboardEvent("keydown", {
      key: "d",
      cancelable: true,
      metaKey: isMac,
      ctrlKey: !isMac,
    }));

    expect(onToggle).toHaveBeenCalledOnce();
    expect((onToggle.mock.calls[0][0] as CustomEvent).detail).toEqual({ layoutId: "layout-a", dockId: "dock-left" });
    window.removeEventListener("workspace:toggle-dock", onToggle);
    uninstall();
  });

  it("evaluates editor context expressions against the focused editor", () => {
    setState("keymapFile", {
      bindings: [{ chord: "mod+k", command: "zoom-in", when: "panel == 'editor' && editor_mode == 'live_preview'" }],
      diagnostics: [],
    });
    hostMock.windowZoom.mockResolvedValue(110);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const shortcut = (target: EventTarget) => target.dispatchEvent(new KeyboardEvent("keydown", {
      key: "k",
      bubbles: true,
      cancelable: true,
      metaKey: isMac,
      ctrlKey: !isMac,
    }));
    shortcut(window);
    expect(hostMock.windowZoom).not.toHaveBeenCalled();

    const editor = new EditorView({ parent: document.body, state: EditorState.create() });
    shortcut(editor.contentDOM);
    expect(hostMock.windowZoom).toHaveBeenCalledWith("in");

    uninstall();
    editor.destroy();
  });

  it("applies panel-scoped keys to the matching declared panel", () => {
    setState("keymapFile", {
      bindings: [{ chord: "mod+k", command: "zoom-out", when: "panel == 'item'" }],
      diagnostics: [],
    });
    hostMock.windowZoom.mockResolvedValue(90);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const panel = document.createElement("section");
    panel.dataset.panelKind = "item";
    const button = document.createElement("button");
    panel.append(button);
    document.body.append(panel);
    button.dispatchEvent(new KeyboardEvent("keydown", {
      key: "k",
      bubbles: true,
      cancelable: true,
      metaKey: isMac,
      ctrlKey: !isMac,
    }));

    expect(hostMock.windowZoom).toHaveBeenCalledWith("out");
    uninstall();
    panel.remove();
  });

  it("matches the declared view kind inside a saved-view panel", () => {
    setState("keymapFile", {
      bindings: [{ chord: "mod+g", command: "zoom-in", when: "panel == 'graph'" }],
      diagnostics: [],
    });
    hostMock.windowZoom.mockResolvedValue(110);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const panel = document.createElement("section");
    panel.dataset.panelKind = "view";
    const view = document.createElement("div");
    view.dataset.viewKind = "graph";
    const button = document.createElement("button");
    view.append(button);
    panel.append(view);
    document.body.append(panel);
    button.dispatchEvent(new KeyboardEvent("keydown", {
      key: "g",
      bubbles: true,
      cancelable: true,
      metaKey: isMac,
      ctrlKey: !isMac,
    }));

    expect(hostMock.windowZoom).toHaveBeenCalledWith("in");
    uninstall();
    panel.remove();
  });

  it("chooses the matching binding with the higher atomic-term count", () => {
    setState("keymapFile", {
      bindings: [
        { chord: "mod+k", command: "zoom-in", when: "has_active_note" },
        { chord: "mod+k", command: "zoom-out", when: "panel == 'editor' && editor_mode == 'live_preview'" },
      ],
      diagnostics: [],
    });
    setState("current", "Alpha.md");
    hostMock.windowZoom.mockResolvedValue(110);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const panel = document.createElement("section");
    panel.dataset.panelKind = "editor";
    const editor = new EditorView({ parent: panel, state: EditorState.create() });
    document.body.append(panel);
    editor.contentDOM.dispatchEvent(new KeyboardEvent("keydown", {
      key: "k",
      bubbles: true,
      cancelable: true,
      metaKey: isMac,
      ctrlKey: !isMac,
    }));

    expect(hostMock.windowZoom).toHaveBeenCalledWith("out");
    expect(hostMock.windowZoom).toHaveBeenCalledOnce();
    uninstall();
    editor.destroy();
    panel.remove();
  });

  it("reads dirty and schema from the focused note, wherever focus is", () => {
    setState("keymapFile", {
      bindings: [{ chord: "mod+k", command: "zoom-in", when: "is_dirty && schema == 'item'" }],
      diagnostics: [],
    });
    setState("vaultKey", "vault");
    setState("current", "Alpha.md");
    registryMock.editorSessionFor.mockImplementation((_vault: string, path: string) =>
      ({ status: () => ({ kind: path === "Alpha.md" ? "dirty" : "clean" }) }));
    hostMock.windowZoom.mockResolvedValue(110);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const note = document.createElement("section");
    note.dataset.notePath = "Alpha.md";
    note.dataset.schemaId = "item";
    const pinned = document.createElement("section");
    pinned.dataset.notePath = "Beta.md";
    const inPinned = document.createElement("button");
    pinned.append(inPinned);
    const elsewhere = document.createElement("button");
    document.body.append(note, pinned, elsewhere);
    const press = (target: Element) => target.dispatchEvent(new KeyboardEvent("keydown", {
      key: "k", bubbles: true, cancelable: true, metaKey: isMac, ctrlKey: !isMac,
    }));

    press(inPinned);
    expect(hostMock.windowZoom).not.toHaveBeenCalled();
    press(elsewhere);
    expect(hostMock.windowZoom).toHaveBeenCalledOnce();

    uninstall();
    note.remove();
    pinned.remove();
    elsewhere.remove();
    registryMock.editorSessionFor.mockReset();
    setState("vaultKey", null);
  });

  it("allows expression bindings while a text input has focus", () => {
    setState("keymapFile", {
      bindings: [
        { chord: "mod+m", command: "zoom-in", when: "has_active_note" },
        { chord: "mod+p", command: "zoom-out", when: "panel == 'palette'" },
      ],
      diagnostics: [],
    });
    setState("current", "Alpha.md");
    hostMock.windowZoom.mockResolvedValue(100);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const modalInput = document.createElement("input");
    const palette = document.createElement("dialog");
    palette.dataset.panelKind = "palette";
    const paletteInput = document.createElement("input");
    palette.append(paletteInput);
    document.body.append(modalInput, palette);
    const press = (target: Element, key: string) => target.dispatchEvent(new KeyboardEvent("keydown", {
      key,
      bubbles: true,
      cancelable: true,
      metaKey: isMac,
      ctrlKey: !isMac,
    }));

    press(modalInput, "m");
    press(paletteInput, "p");

    expect(hostMock.windowZoom.mock.calls).toEqual([["in"], ["out"]]);
    uninstall();
    modalInput.remove();
    palette.remove();
  });
});

describe("layout editor command", () => {
  afterEach(() => {
    setState("activeLayoutId", null);
    setState("layoutRegistry", null);
  });

  it("appears for the active declared layout and opens that layout", () => {
    const layout: LayoutDocument = {
      spec: {
        format: 1,
        id: "layout-main",
        name: null,
        root: { node_type: "tabs", id: "root", panels: [] },
        docks: [],
      },
      hash: "hash",
      read_only: false,
      diagnostics: [],
      raw: {},
    };
    const onEdit = vi.fn();
    window.addEventListener("workspace:layout-edit", onEdit);
    expect(commandsForCurrentWorkspace().some((command) => command.id === "layout.edit")).toBe(false);
    setState("layoutRegistry", { layouts: [layout], diagnostics: [] });
    setState("activeLayoutId", "layout-main");
    expect(commandsForCurrentWorkspace().some((command) => command.id === "layout.edit")).toBe(true);
    commands.find((command) => command.id === "layout.edit")!.run();
    expect(onEdit).toHaveBeenCalledOnce();
    expect((onEdit.mock.calls[0][0] as CustomEvent).detail).toEqual({ layoutId: "layout-main" });
    window.removeEventListener("workspace:layout-edit", onEdit);
  });
});
