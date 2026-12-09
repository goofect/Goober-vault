// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commands as registeredCommands, installKeys, type Command } from "../../commands";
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
