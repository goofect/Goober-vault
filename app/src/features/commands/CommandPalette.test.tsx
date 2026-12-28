// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commands as registeredCommands, installKeys, type Command } from "../../commands";
import type { LayoutDocument } from "../../host";
import { setState } from "../../state/vault";
import { CommandPalette } from "./CommandPalette";

const linkSuggest = vi.hoisted(() => vi.fn());
const openNote = vi.hoisted(() => vi.fn());
vi.mock("../../host", async (original) => {
  const real = await original<typeof import("../../host")>();
  return { ...real, host: { ...real.host, linkSuggest } };
});
vi.mock("../../state/vault", async (original) => ({
  ...(await original<typeof import("../../state/vault")>()),
  openNote,
}));

const showModalDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "showModal");
const closeDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "close");
let root: HTMLDivElement;
let dispose: (() => void) | undefined;
let uninstallKeys: (() => void) | undefined;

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
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  uninstallKeys?.();
  uninstallKeys = undefined;
  root.remove();
  if (showModalDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "showModal", showModalDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  if (closeDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "close", closeDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
  setState("keymapFile", null);
  setState("activeLayoutId", null);
  setState("layoutRegistry", null);
  vi.restoreAllMocks();
});

describe("command palette", () => {
  it("opens from the registered command and filters the list", () => {
    dispose = render(() => <CommandPalette commands={[]} />, root);
    const command = registeredCommands.find((entry) => entry.id === "palette.open")!;
    expect(command.keys).toBe("Mod+P");
    uninstallKeys = installKeys();
    const platformMod = navigator.platform.toLowerCase().includes("mac")
      ? { metaKey: true }
      : { ctrlKey: true };
    const shortcut = new KeyboardEvent("keydown", { key: "p", cancelable: true, ...platformMod });
    window.dispatchEvent(shortcut);

    const dialog = root.querySelector("dialog")!;
    const input = root.querySelector<HTMLInputElement>("input")!;
    expect(shortcut.defaultPrevented).toBe(true);
    expect(dialog.open).toBe(true);
    expect(document.activeElement).toBe(input);

    input.value = "missing";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    expect(root.querySelector("[role='status']")?.textContent).toBe("No matching commands.");
  });

  it("shows the effective keymap overlay for registered commands, as this platform writes keys", () => {
    setState("keymapFile", {
      bindings: [{ chord: "mod+k", command: "zoom-in", when: null }],
      diagnostics: [],
    });
    dispose = render(() => <CommandPalette />, root);
    registeredCommands.find((command) => command.id === "palette.open")!.run();

    const input = root.querySelector<HTMLInputElement>("input")!;
    input.value = "Zoom in";
    input.dispatchEvent(new Event("input", { bubbles: true }));

    expect(root.querySelector("[data-part=palette-option] kbd")?.textContent).toContain("Ctrl+K");
  });

  it("filters and runs the keyboard-selected neutral command", () => {
    const itemRun = vi.fn();
    const entryRun = vi.fn();
    const items: Command[] = [
      { id: "item", title: "Alpha action", run: itemRun },
      { id: "entry", title: "Bravo action", run: entryRun },
    ];
    dispose = render(() => <CommandPalette commands={items} />, root);
    registeredCommands.find((command) => command.id === "palette.open")!.run();

    const dialog = root.querySelector("dialog")!;
    const input = root.querySelector<HTMLInputElement>("input")!;
    input.value = "action";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));

    expect(input.getAttribute("aria-activedescendant")).toBe("command-palette-option-1");
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));

    expect(entryRun).toHaveBeenCalledOnce();
    expect(itemRun).not.toHaveBeenCalled();
    expect(dialog.open).toBe(false);
  });

  it("scrolls the arrow-key option into view in a long list", () => {
    const scrolled: string[] = [];
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
      configurable: true,
      value(this: HTMLElement) { scrolled.push(this.id); },
    });
    try {
      const items: Command[] = Array.from({ length: 30 }, (_, index) => ({ id: `item-${index}`, title: `Action ${index}`, run: () => {} }));
      dispose = render(() => <CommandPalette commands={items} />, root);
      registeredCommands.find((command) => command.id === "palette.open")!.run();
      const input = root.querySelector<HTMLInputElement>("input")!;
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }));
      expect(scrolled.at(-1)).toBe("command-palette-option-29");
    } finally {
      Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
    }
  });

  it("offers a toggle command for each dock in the active declared layout", () => {
    const document: LayoutDocument = {
      spec: {
        format: 1,
        id: "layout-main",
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
    setState("layoutRegistry", { layouts: [document], diagnostics: [] });
    setState("activeLayoutId", "layout-main");
    const onToggle = vi.fn();
    window.addEventListener("workspace:toggle-dock", onToggle);
    dispose = render(() => <CommandPalette />, root);
    registeredCommands.find((command) => command.id === "palette.open")!.run();
    const input = root.querySelector<HTMLInputElement>("input")!;
    input.value = "Toggle dock";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    const toggle = root.querySelector<HTMLButtonElement>("[data-part=palette-option]")!;
    expect(toggle.textContent).toContain("Toggle dock: dock-left");
    toggle.click();
    expect(onToggle).toHaveBeenCalledOnce();
    expect((onToggle.mock.calls[0][0] as CustomEvent).detail).toEqual({ layoutId: "layout-main", dockId: "dock-left" });
    window.removeEventListener("workspace:toggle-dock", onToggle);
    setState("activeLayoutId", null);
    setState("layoutRegistry", null);
  });

  it("closes on Escape, but not while a character is being composed", () => {
    dispose = render(() => <CommandPalette commands={[]} />, root);
    registeredCommands.find((command) => command.id === "palette.open")!.run();
    const dialog = root.querySelector("dialog")!;
    const escape = (init: KeyboardEventInit = {}) => {
      const event = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true, ...init });
      root.querySelector("input")!.dispatchEvent(event);
      return event;
    };

    escape({ isComposing: true });
    expect(dialog.open).toBe(true);
    expect(escape().defaultPrevented).toBe(true);
    expect(dialog.open).toBe(false);
  });

  it("returns focus to the element that opened the palette", () => {
    const opener = document.createElement("button");
    opener.textContent = "Open";
    root.append(opener);
    dispose = render(() => <CommandPalette commands={[]} />, root);
    opener.focus();

    registeredCommands.find((command) => command.id === "palette.open")!.run();

    const dialog = root.querySelector("dialog")!;
    expect(document.activeElement).toBe(root.querySelector("input"));
    dialog.close();
    expect(document.activeElement).toBe(opener);
  });
});

describe("go to note", () => {
  const note = (path: string, extra: object = {}) => ({
    path,
    title: path.split("/").pop()!.replace(/\.md$/, ""),
    alias: null,
    label: null,
    concept: null,
    ...extra,
  });
  const settle = () => new Promise((resolve) => setTimeout(resolve, 10));
  const options = () => [...root.querySelectorAll<HTMLElement>("[data-part=palette-option]")];
  const input = () => root.querySelector<HTMLInputElement>("input")!;
  const type = (value: string) => {
    input().value = value;
    input().dispatchEvent(new Event("input", { bubbles: true }));
  };
  const enter = () => input().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  const openNotes = async () => {
    dispose = render(() => <CommandPalette />, root);
    registeredCommands.find((command) => command.id === "note.open")!.run();
    await settle();
  };

  beforeEach(() => {
    linkSuggest.mockReset();
    openNote.mockReset();
    linkSuggest.mockResolvedValue([note("Alpha.md"), note("Group/Bravo.md")]);
    setState("info", { name: "Vault", root: "/v", note_count: 2, scan_ms: 0 } as never);
  });

  afterEach(() => setState("info", null));

  it("opens the palette in notes mode from Mod+K", async () => {
    dispose = render(() => <CommandPalette />, root);
    const command = registeredCommands.find((entry) => entry.id === "note.open")!;
    expect([command.title, command.keys]).toEqual(["Go to note", "Mod+K"]);
    expect(registeredCommands.filter((entry) => entry.title === "Go to note")).toHaveLength(1);
    uninstallKeys = installKeys();
    const mod = navigator.platform.toLowerCase().includes("mac") ? { metaKey: true } : { ctrlKey: true };
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", cancelable: true, ...mod }));
    await settle();
    expect(root.querySelector("dialog")!.open).toBe(true);
    expect(root.querySelector("h2")!.textContent).toBe("Go to note");
    expect(root.querySelector("[role='listbox']")!.getAttribute("aria-label")).toBe("Notes");
    expect(options().map((option) => option.textContent)).toEqual(["Alpha", "BravoGroup/Bravo.md"]);
  });

  it("asks for suggestions as you type, and an older answer never replaces a newer one", async () => {
    await openNotes();
    let older!: (found: unknown) => void;
    linkSuggest.mockReturnValueOnce(new Promise((resolve) => (older = resolve)));
    type("a");
    linkSuggest.mockResolvedValueOnce([note("Newer.md")]);
    type("ab");
    await settle();
    older([note("Older.md")]);
    await settle();
    expect(linkSuggest).toHaveBeenNthCalledWith(2, "a", 20);
    expect(linkSuggest).toHaveBeenNthCalledWith(3, "ab", 20);
    expect(options().map((option) => option.textContent)).toEqual(["Newer"]);
  });

  it("opens the selected note on Enter, and leaves concepts out", async () => {
    linkSuggest.mockResolvedValue([
      note("", { title: "Idea", concept: "scheme:idea" }),
      note("Alpha.md"),
      note("Group/Bravo.md", { alias: "Second" }),
    ]);
    await openNotes();
    expect(options()).toHaveLength(2);
    input().dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    enter();
    expect(openNote).toHaveBeenCalledWith("Group/Bravo.md");
    expect(root.querySelector("dialog")!.open).toBe(false);
  });

  it("does not open a stale suggestion while the typed text is still being looked up", async () => {
    await openNotes();
    linkSuggest.mockReturnValueOnce(new Promise(() => {}));
    type("charlie");
    enter();
    expect(openNote).not.toHaveBeenCalled();
    expect(root.querySelector("dialog")!.open).toBe(true);
  });

  it("offers to create the note that was typed and not found", async () => {
    linkSuggest.mockResolvedValue([]);
    await openNotes();
    type("Alpha");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector("[role='option']")!.textContent).toBe("New note: Alpha");
  });

  it("says when no note matches", async () => {
    linkSuggest.mockResolvedValue([]);
    await openNotes();
    expect(root.querySelector("[role='status']")!.textContent).toBe("No matching notes.");
  });

  it("still lists notes when chosen from the command palette", async () => {
    // A real dialog reports "close" later, after the notes palette has already reopened it.
    let report: (() => void) | undefined;
    Object.defineProperty(HTMLDialogElement.prototype, "close", {
      configurable: true,
      value(this: HTMLDialogElement) {
        this.removeAttribute("open");
        report = () => this.dispatchEvent(new Event("close"));
      },
    });
    dispose = render(() => <CommandPalette />, root);
    registeredCommands.find((command) => command.id === "palette.open")!.run();
    type("Go to note");
    enter();
    report!();
    await settle();
    expect(root.querySelector("h2")!.textContent).toBe("Go to note");
    expect(options().map((option) => option.textContent)).toEqual(["Alpha", "BravoGroup/Bravo.md"]);
  });

  it("keeps Mod+P to commands", async () => {
    await openNotes();
    root.querySelector("dialog")!.close();
    registeredCommands.find((command) => command.id === "palette.open")!.run();
    await settle();
    expect(root.querySelector("h2")!.textContent).toBe("Command palette");
    expect(options().some((option) => option.textContent!.startsWith("Alpha"))).toBe(false);
    expect(options().some((option) => option.textContent!.includes("Open folder"))).toBe(true);
  });

  it("switches lists by key while open, and does not open over another modal dialog", async () => {
    linkSuggest.mockResolvedValue([]);
    dispose = render(() => <CommandPalette />, root);
    uninstallKeys = installKeys();
    const mod = navigator.platform.toLowerCase().includes("mac") ? { metaKey: true } : { ctrlKey: true };
    const press = (key: string) => window.dispatchEvent(new KeyboardEvent("keydown", { key, cancelable: true, ...mod }));
    const palette = root.querySelector("dialog")!;

    press("p");
    press("k");
    expect(root.querySelector("h2")!.textContent).toBe("Go to note");
    press("p");
    expect(root.querySelector("h2")!.textContent).toBe("Command palette");
    palette.close();

    const other = document.createElement("dialog");
    other.setAttribute("open", "");
    root.append(other);
    press("p");
    press("k");
    expect(palette.open).toBe(false);
    other.remove();
  });
});
