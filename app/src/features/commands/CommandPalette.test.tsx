// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commands as registeredCommands, installKeys, type Command } from "../../commands";
import type { LayoutDocument } from "../../host";
import { setState } from "../../state/vault";
import { CommandPalette } from "./CommandPalette";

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

  it("shows the effective keymap overlay for registered commands", () => {
    setState("keymapFile", {
      bindings: [{ chord: "mod+k", command: "zoom-in", when: null }],
      diagnostics: [],
    });
    dispose = render(() => <CommandPalette />, root);
    registeredCommands.find((command) => command.id === "palette.open")!.run();

    const input = root.querySelector<HTMLInputElement>("input")!;
    input.value = "Zoom in";
    input.dispatchEvent(new Event("input", { bubbles: true }));

    expect(root.querySelector(".command-palette-option kbd")?.textContent).toContain("Mod+K");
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
    const toggle = root.querySelector<HTMLButtonElement>(".command-palette-option")!;
    expect(toggle.textContent).toContain("Toggle dock: dock-left");
    toggle.click();
    expect(onToggle).toHaveBeenCalledOnce();
    expect((onToggle.mock.calls[0][0] as CustomEvent).detail).toEqual({ layoutId: "layout-main", dockId: "dock-left" });
    window.removeEventListener("workspace:toggle-dock", onToggle);
    setState("activeLayoutId", null);
    setState("layoutRegistry", null);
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
