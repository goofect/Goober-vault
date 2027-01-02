// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ freeFormCssSetEnabled: vi.fn(), windowZoom: vi.fn(), noteBlocks: vi.fn(), blockMakePortable: vi.fn(), savedViewsList: vi.fn() }));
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
import { Decoration, EditorView, WidgetType } from "@codemirror/view";
import { commandListed, commands, commandsForCurrentWorkspace, installKeys, keyLabelsForCommand, unknownCommandDiagnostics } from "./commands";
import type { LayoutDocument } from "./host";
import { setShownCanvas, shownCanvas } from "./features/canvas/shownCanvas";
import { refreshViews } from "./features/views/viewList";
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

  it("runs no shortcut behind a modal dialog, except zoom", () => {
    hostMock.windowZoom.mockResolvedValue(110);
    setState("keymapFile", { bindings: [{ chord: "f2", command: "toggle-density", when: null }], diagnostics: [] });
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const dialog = document.createElement("dialog");
    const button = document.createElement("button");
    dialog.append(button);
    dialog.setAttribute("open", "");
    document.body.append(dialog);
    const press = (key: string, mod = true) => {
      const event = new KeyboardEvent("keydown", {
        key, bubbles: true, cancelable: true, metaKey: mod && isMac, ctrlKey: mod && !isMac,
      });
      button.dispatchEvent(event);
      return event;
    };
    const run = vi.spyOn(commands.find((command) => command.id === "new-note")!, "run").mockImplementation(() => {});

    // A Mod chord stays claimed, so the webview does not print or open a window instead.
    expect(press("n").defaultPrevented).toBe(true);
    expect(run).not.toHaveBeenCalled();
    // A plain key is the dialog's own.
    expect(press("F2", false).defaultPrevented).toBe(false);
    expect(document.documentElement.hasAttribute("data-density")).toBe(false);
    press("=");
    expect(hostMock.windowZoom).toHaveBeenCalledWith("in");

    dialog.removeAttribute("open");
    press("n");
    expect(run).toHaveBeenCalledOnce();

    run.mockRestore();
    uninstall();
    dialog.remove();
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
        { chord: "mod+-", command: "-zoom-out", when: "panel:record" },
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
    hidden: false,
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

  it("applies an editor panel atom only to the focused editor", () => {
    setState("keymapFile", {
      bindings: [{ chord: "mod+k", command: "zoom-in", when: "panel:editor" }],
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
      bindings: [{ chord: "mod+k", command: "zoom-out", when: "panel:record" }],
      diagnostics: [],
    });
    hostMock.windowZoom.mockResolvedValue(90);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const panel = document.createElement("section");
    panel.dataset.panelKind = "record";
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
      bindings: [{ chord: "mod+g", command: "zoom-in", when: "panel:graph" }],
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
        { chord: "mod+k", command: "zoom-in", when: "!dirty" },
        { chord: "mod+k", command: "zoom-out", when: "panel:editor && !dirty" },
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
      bindings: [{ chord: "mod+k", command: "zoom-in", when: "dirty && schema:item" }],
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

  it("applies Mod chords, but no plain keys, while typing in an input", () => {
    setState("keymapFile", { bindings: [{ chord: "f2", command: "zoom-out", when: null }], diagnostics: [] });
    hostMock.windowZoom.mockResolvedValue(110);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const input = document.createElement("input");
    document.body.append(input);
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "F2", bubbles: true, cancelable: true }));
    input.dispatchEvent(new KeyboardEvent("keydown", {
      key: "=", bubbles: true, cancelable: true, metaKey: isMac, ctrlKey: !isMac,
    }));

    expect(hostMock.windowZoom.mock.calls).toEqual([["in"]]);
    uninstall();
    input.remove();
  });

  it("leaves a plain key to the note's text being typed, and runs the keys that type nothing", () => {
    setState("keymapFile", {
      bindings: [
        { chord: "j", command: "zoom-in", when: null },
        { chord: "shift+j", command: "zoom-in", when: null },
        { chord: "enter", command: "zoom-in", when: null },
        ...["tab", "backspace", "delete", " ", "dead", "process", "escape", "pageup", "pagedown", "home", "arrowup", "insert"]
          .map((chord) => ({ chord, command: "zoom-in", when: null })),
        { chord: "f9", command: "zoom-out", when: null },
        { chord: "alt+j", command: "zoom-reset", when: null },
      ],
      diagnostics: [],
    });
    hostMock.windowZoom.mockResolvedValue(100);
    const uninstall = installKeys();
    const content = document.createElement("div");
    content.setAttribute("contenteditable", "true");
    const line = document.createElement("div");
    content.append(line);
    document.body.append(content);
    const press = (init: KeyboardEventInit) =>
      line.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));

    expect(press({ key: "j" })).toBe(true);
    expect(press({ key: "J", shiftKey: true })).toBe(true);
    expect(press({ key: "Enter" })).toBe(true);
    expect(hostMock.windowZoom).not.toHaveBeenCalled();

    for (const key of ["Tab", "Backspace", "Delete", " ", "Dead", "Process"]) expect(press({ key })).toBe(true);

    press({ key: "F9" });
    press({ key: "j", altKey: true });
    expect(hostMock.windowZoom.mock.calls).toEqual([["out"], ["reset"]]);

    // Escape, the page keys and the like type nothing, so a declared binding runs.
    hostMock.windowZoom.mockClear();
    for (const key of ["Escape", "PageUp", "PageDown", "Home", "ArrowUp", "Insert"]) press({ key });
    expect(hostMock.windowZoom).toHaveBeenCalledTimes(6);

    // Text that cannot be edited takes no typing, so the key is the command's.
    content.setAttribute("contenteditable", "false");
    press({ key: "j" });
    expect(hostMock.windowZoom).toHaveBeenLastCalledWith("in");
    uninstall();
    content.remove();
  });

  it("allows matching atom bindings while a text input has focus", () => {
    setState("keymapFile", {
      bindings: [
        { chord: "mod+m", command: "zoom-in", when: "!panel:palette" },
        { chord: "mod+p", command: "zoom-out", when: "panel:palette" },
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

  it("has one command for the JSON editor, which the Layout editor's button uses too", () => {
    const asked = vi.fn();
    window.addEventListener("workspace:layout-edit", asked);
    setState("activeLayoutId", "alpha");
    commands.find((command) => command.id === "layout.edit_json")!.run();
    window.removeEventListener("workspace:layout-edit", asked);
    expect(commands.some((command) => command.id === "layout.edit")).toBe(false);
    expect(asked.mock.calls.map(([event]) => (event as CustomEvent).detail)).toEqual([{ layoutId: "alpha" }]);
  });
});

describe("note commands", () => {
  const run = (id: string) => commands.find((command) => command.id === id)!.run();

  afterEach(() => {
    document.body.replaceChildren();
    registryMock.editorSessionFor.mockReset();
    hostMock.noteBlocks.mockReset();
    hostMock.blockMakePortable.mockReset();
    setState({ current: null, vaultKey: null, notice: null, keymapFile: null });
  });

  it("fills properties in the open note's record panel", () => {
    setState("current", "Alpha.md");
    run("inspector.fill_properties");
    expect(state.notice).toContain("No empty properties");

    const panel = document.createElement("section");
    panel.className = "record-panel";
    panel.dataset.notePath = "Alpha.md";
    const fill = document.createElement("button");
    fill.className = "property-inspector-fill";
    const clicked = vi.fn();
    fill.addEventListener("click", clicked);
    panel.append(fill);
    document.body.append(panel);
    run("inspector.fill_properties");
    expect(clicked).toHaveBeenCalledOnce();
  });

  it("makes the block under the cursor of the focused editor portable", async () => {
    setState("vaultKey", "vault");
    const reloadFromDisk = vi.fn(async () => {});
    registryMock.editorSessionFor.mockReturnValue({
      save: vi.fn(async () => {}),
      dirty: false,
      status: () => ({ kind: "clean" }),
      baseRevision: { hash: "a" },
      live: null,
      reloadFromDisk,
    });
    const block = (block_id: string, line: number) =>
      ({ block: { note: "Alpha.md", block_id }, kind: "paragraph", line, can_make_portable: true });
    hostMock.noteBlocks.mockResolvedValue({ revision: { hash: "a" }, blocks: [block("first", 1), block("second", 3)] });
    hostMock.blockMakePortable.mockResolvedValue({ outcome: "saved" });

    const pane = document.createElement("section");
    pane.dataset.notePath = "Alpha.md";
    const surface = document.createElement("div");
    surface.className = "editor-surface";
    pane.append(surface);
    document.body.append(pane);
    const view = new EditorView({ parent: surface, state: EditorState.create({ doc: "one\n\ntwo\n\nloose" }) });
    view.focus();
    view.dispatch({ selection: { anchor: 5 } });
    run("block.make_portable");
    await vi.waitFor(() => expect(reloadFromDisk).toHaveBeenCalledOnce());
    expect(hostMock.blockMakePortable).toHaveBeenCalledWith("Alpha.md", { hash: "a" }, "second");

    // A line no block is known to cover must not fall back to the block above it.
    view.dispatch({ selection: { anchor: view.state.doc.length } });
    run("block.make_portable");
    await vi.waitFor(() => expect(state.notice).toContain("first line of a block"));
    expect(hostMock.blockMakePortable).toHaveBeenCalledOnce();
    view.destroy();
  });

  it("acts on the note with the focus when that note shows an embed with its own editor", async () => {
    setState("vaultKey", "vault");
    const session = {
      dirty: false,
      baseRevision: { hash: "a" },
      live: null,
      status: () => ({ kind: "clean" }),
      save: vi.fn().mockResolvedValue(undefined),
      reloadFromDisk: vi.fn(),
    };
    registryMock.editorSessionFor.mockReturnValue(session);
    hostMock.noteBlocks.mockReset().mockResolvedValue({
      revision: { hash: "a" },
      blocks: [{ block: { note: "Alpha.md", block_id: "tail" }, kind: "paragraph", line: 3, can_make_portable: true }],
    });
    hostMock.blockMakePortable.mockReset().mockResolvedValue({ outcome: "saved" });
    const nested: EditorView[] = [];
    // As a note embed draws itself: a live editor of the other note inside this note's text.
    class Embed extends WidgetType {
      toDOM() {
        const live = document.createElement("div");
        live.className = "cm-lp-embed-live";
        nested.push(new EditorView({ parent: live, state: EditorState.create({ doc: "embedded" }) }));
        return live;
      }
    }
    const pane = document.createElement("section");
    pane.dataset.notePath = "Alpha.md";
    const surface = document.createElement("div");
    surface.className = "editor-surface";
    pane.append(surface);
    document.body.append(pane);
    const view = new EditorView({
      parent: surface,
      state: EditorState.create({
        doc: "![[Gamma]]\n\ntail",
        extensions: EditorView.decorations.of(Decoration.set([Decoration.widget({ widget: new Embed(), side: 1 }).range(10)])),
      }),
    });
    expect(nested).toHaveLength(1);
    view.focus();
    view.dispatch({ selection: { anchor: view.state.doc.length } });
    setState("notice", null);

    run("block.make_portable");

    await vi.waitFor(() => expect(hostMock.blockMakePortable).toHaveBeenCalledWith("Alpha.md", { hash: "a" }, "tail"));
    expect(state.notice).toBeNull();
    nested.forEach((embedded) => embedded.destroy());
    view.destroy();
    pane.remove();
  });

  it("reports keymap entries that name no command", () => {
    setState("keymapFile", {
      bindings: [
        { chord: "mod+1", command: "zoom-in", when: null },
        { chord: "mod+2", command: "-zoom-out", when: null },
        { chord: "mod+3", command: null, when: null },
        { chord: "mod+4", command: "item.missing", when: null },
        { chord: "mod+5", command: "block.make_portable", when: null },
      ],
      diagnostics: [],
    });
    expect(unknownCommandDiagnostics()).toEqual([expect.objectContaining({
      code: "keymap_command_unknown",
      message: "'item.missing' (mod+4) is not a known command.",
    })]);
  });
});

describe("block context menu", () => {
  afterEach(() => {
    setState("readOnly", false);
    document.body.replaceChildren();
  });

  const request = () => {
    const content = document.createElement("div");
    content.tabIndex = 0;
    document.body.append(content);
    return { x: 10, y: 20, view: { contentDOM: content } };
  };

  it("offers Paste and Select all, and pastes the clipboard at the caret", async () => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: vi.fn(async () => "pasted") } });
    const uninstall = installKeys();
    const { ContextMenu } = await import("./features/file-tree/ContextMenu");
    const { render } = await import("solid-js/web");
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => ContextMenu(), host);
    const spec = { changes: "pasted" };
    const view = { ...request().view, dispatch: vi.fn(), state: { doc: { length: 7 }, replaceSelection: vi.fn(() => spec) } };
    const choose = (label: string) => {
      window.dispatchEvent(new CustomEvent("editor:block-menu", { detail: { x: 1, y: 2, view } }));
      [...host.querySelectorAll<HTMLButtonElement>("[role='menuitem']")].find((item) => item.textContent === label)!.click();
    };
    choose("Select all");
    expect(view.dispatch).toHaveBeenLastCalledWith({ selection: { anchor: 0, head: 7 } });
    choose("Paste");
    await vi.waitFor(() => expect(view.dispatch).toHaveBeenLastCalledWith(spec, expect.objectContaining({ userEvent: "input.paste" })));
    expect(view.state.replaceSelection).toHaveBeenCalledWith("pasted");
    dispose();
    uninstall();
  });

  it("shows a table cell's actions, and gives the focus back before running one", async () => {
    const uninstall = installKeys();
    const { ContextMenu } = await import("./features/file-tree/ContextMenu");
    const { render } = await import("solid-js/web");
    const host = document.createElement("div");
    const box = document.createElement("textarea");
    document.body.append(host, box);
    const dispose = render(() => ContextMenu(), host);
    const run = vi.fn(() => expect(document.activeElement).toBe(box));
    window.dispatchEvent(new CustomEvent("editor:cell-menu", { detail: { x: 1, y: 2, items: [{ label: "Delete row", run }], returnTo: box } }));
    host.querySelector<HTMLButtonElement>("[role='menuitem']")!.click();
    expect(run).toHaveBeenCalledOnce();
    dispose();
    uninstall();
  });

  it("says when the clipboard has no text to paste, and leaves the note as it is", async () => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: vi.fn(async () => "") } });
    const uninstall = installKeys();
    const { ContextMenu } = await import("./features/file-tree/ContextMenu");
    const { render } = await import("solid-js/web");
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => ContextMenu(), host);
    setState("notice", null);
    const view = { ...request().view, dispatch: vi.fn(), state: { doc: { length: 7 }, replaceSelection: vi.fn() } };
    window.dispatchEvent(new CustomEvent("editor:block-menu", { detail: { x: 1, y: 2, view } }));
    [...host.querySelectorAll<HTMLButtonElement>("[role='menuitem']")].find((item) => item.textContent === "Paste")!.click();
    await vi.waitFor(() => expect(state.notice).toBe("There is no text to paste."));
    expect(view.dispatch).not.toHaveBeenCalled();
    dispose();
    uninstall();
  });

  it("offers Extract block to note and returns focus to the editor before running it", async () => {
    const uninstall = installKeys();
    const detail = request();
    window.dispatchEvent(new CustomEvent("editor:block-menu", { detail }));
    const { ContextMenu } = await import("./features/file-tree/ContextMenu");
    const { render } = await import("solid-js/web");
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => ContextMenu(), host);
    const last = () => [...host.querySelectorAll<HTMLButtonElement>("[role='menuitem']")].at(-1)!;
    expect(last().textContent).toContain("Extract block to note");
    const extract = commands.find((command) => command.id === "block.extract_to_note")!;
    const run = vi.spyOn(extract, "run").mockImplementation(() => {});
    window.dispatchEvent(new CustomEvent("editor:block-menu", { detail: request() }));
    last().click();
    expect(run).toHaveBeenCalledOnce();
    run.mockRestore();
    dispose();
    uninstall();
  });

  it("offers nothing in a read-only vault", async () => {
    setState("readOnly", true);
    const uninstall = installKeys();
    const { ContextMenu } = await import("./features/file-tree/ContextMenu");
    const { render } = await import("solid-js/web");
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => ContextMenu(), host);
    window.dispatchEvent(new CustomEvent("editor:block-menu", { detail: request() }));
    expect(host.querySelector("[role='menu']")).toBeNull();
    dispose();
    uninstall();
  });
});

describe("a read-only vault", () => {
  afterEach(() => setState("readOnly", false));

  it("lists no command that writes to the folder", () => {
    setState("readOnly", true);
    const ids = commandsForCurrentWorkspace().map((command) => command.id);
    for (const id of ["new-note", "new-folder", "rename", "trash", "type.define", "relation.define"]) {
      expect(ids).not.toContain(id);
    }
    expect(ids).toContain("note.open");
  });
});

describe("the RDF coverage command", () => {
  afterEach(() => setState({ readOnly: false, info: null }));

  it("needs a vault and stays when read-only", () => {
    setState({ info: null });
    expect(commandListed("mapping.coverage")).toBe(false);
    setState({ info: { name: "Alpha" } as never, readOnly: true });
    expect(commandListed("mapping.coverage")).toBe(true);
    expect(commandsForCurrentWorkspace().map((command) => command.id)).toContain("mapping.coverage");
  });
});

describe("free-form CSS commands", () => {
  it("lists turning it on and off, and each switches this device and says so", async () => {
    Object.defineProperty(document, "adoptedStyleSheets", { value: [], writable: true, configurable: true });
    setState({ info: { name: "Alpha" } as never, notice: null });
    hostMock.freeFormCssSetEnabled.mockResolvedValue({ enabled: false, safe_start: false, css: "", hash: "", keep_previous: false });
    for (const [title, enabled, notice] of [["Turn on free-form CSS", true, /is on/], ["Turn off free-form CSS", false, /is off/]] as const) {
      commandsForCurrentWorkspace().find((command) => command.title === title)!.run();
      await vi.waitFor(() => expect(state.notice).toMatch(notice));
      expect(hostMock.freeFormCssSetEnabled).toHaveBeenLastCalledWith(enabled);
    }
    setState({ info: null, notice: null });
  });
});

describe("the command list", () => {
  afterEach(() => setState({ info: null, current: null }));

  it("lists one command for the left side and the status bar, and hides what a note is needed for", () => {
    setState({ info: { name: "Alpha" } as never, current: null });
    const listed = () => commandsForCurrentWorkspace().map((command) => command.id).filter(commandListed);
    expect(listed()).toContain("toggle-sidebar");
    expect(listed()).toContain("status.menu");
    expect(listed()).toContain("css.free_form.toggle");
    for (const id of ["side.left", "status.hide", "status.toggle.notes", "css.free_form.enable", "css.free_form.disable", "note.copy_id", "tab.next"]) {
      expect(listed()).not.toContain(id);
    }
    setState("current", "Alpha.md");
    expect(listed()).toContain("note.copy_id");
  });
});

describe("saved views and layouts in the palette (REQ-WRK-38)", () => {
  const layout = (id: string, name: string | null) => ({ spec: { id, name, docks: [] } }) as unknown as LayoutDocument;
  const titles = () => commandsForCurrentWorkspace().map((command) => command.title).filter((title) => /^(Open view|Use layout|Use the built-in layout)/.test(title));
  const run = (title: string) => commandsForCurrentWorkspace().find((command) => command.title === title)!.run();

  afterEach(() => setState({ layoutRegistry: null, activeLayoutId: null, keymapFile: null }));

  it("lists each by the name in its file, and runs it", async () => {
    hostMock.savedViewsList.mockResolvedValue({ views: [{ id: "entries", name: "All entries", kind: "table" }], diagnostics: [] });
    await refreshViews();
    setState({ layoutRegistry: { layouts: [layout("alpha", "Alpha"), layout("beta", null)], diagnostics: [] }, activeLayoutId: null });
    expect(titles()).toEqual(["Open view: All entries", "Use layout: Alpha", "Use layout: beta"]);

    run("Open view: All entries");
    expect(shownCanvas()).toEqual({ viewId: "entries", name: "All entries", kind: "table" });
    setShownCanvas(null);
    run("Use layout: Alpha");
    expect(state.activeLayoutId).toBe("alpha");
    run("Use the built-in layout");
    expect(state.activeLayoutId).toBeNull();
    expect(titles()).not.toContain("Use the built-in layout");

    setState("keymapFile", { bindings: ["view.open.entries", "layout.use.alpha", "layout.use_builtin", "layout.use.gone"].map((command) => ({ chord: "Mod+1", command, when: null })) } as never);
    expect(unknownCommandDiagnostics()).toHaveLength(1);
  });
});

describe("a shortcut on a bracket key", () => {
  afterEach(() => setState("keymapFile", null));

  it("runs whether Shift leaves the key as the bracket or the brace", () => {
    setState("keymapFile", { bindings: [{ chord: "mod+shift+]", command: "toggle-density", when: null }], diagnostics: [] });
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const run = vi.spyOn(commands.find((command) => command.id === "toggle-density")!, "run").mockImplementation(() => {});
    const uninstall = installKeys();
    for (const key of ["]", "}"]) {
      window.dispatchEvent(new KeyboardEvent("keydown", { key, code: "BracketRight", shiftKey: true, metaKey: isMac, ctrlKey: !isMac }));
    }
    expect(run).toHaveBeenCalledTimes(2);
    run.mockRestore();
    uninstall();
  });
});
