// @vitest-environment jsdom
// A key pressed while an input method is composing belongs to the input method.
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ windowZoom: vi.fn(async () => 100) }));
vi.mock("./host", async (original) => ({
  ...(await original<typeof import("./host")>()),
  host,
}));

import { installKeys, type Command } from "./commands";
import { CommandPalette } from "./features/commands/CommandPalette";
import { openCommandPalette } from "./features/commands/paletteState";
import { setRenaming } from "./features/file-tree/actions";
import { FileTree } from "./features/file-tree/FileTree";
import { SearchField } from "./features/search/Search";
import { setState, state } from "./state/vault";

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  setRenaming(null);
  setState({ entries: [], query: "" });
});

function mount(view: () => any) {
  const root = document.createElement("div");
  document.body.append(root);
  dispose = render(view, root);
  return root;
}

/** Chromium marks a composition key with `isComposing`; WebKit's closing Enter only has 229. */
const COMPOSING = [{ isComposing: true }, { keyCode: 229 }];
const press = (target: EventTarget, key: string, init: KeyboardEventInit = {}) => {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(event);
  return event;
};

describe("keys during input method composition", () => {
  it("runs no app shortcut", () => {
    const uninstall = installKeys();
    const mod = navigator.platform.toLowerCase().includes("mac") ? { metaKey: true } : { ctrlKey: true };
    for (const mark of COMPOSING) expect(press(window, "=", { ...mod, ...mark }).defaultPrevented).toBe(false);
    expect(host.windowZoom).not.toHaveBeenCalled();
    uninstall();
  });

  it("leaves the palette open and runs nothing", () => {
    HTMLDialogElement.prototype.showModal = function () { this.setAttribute("open", ""); };
    HTMLDialogElement.prototype.close = function () { this.removeAttribute("open"); };
    const run = vi.fn();
    const items: Command[] = [{ id: "item", title: "Alpha", run }, { id: "entry", title: "Bravo", run }];
    const root = mount(() => <CommandPalette commands={items} />);
    openCommandPalette();
    const input = root.querySelector("input")!;
    for (const mark of COMPOSING) {
      expect(press(input, "ArrowDown", mark).defaultPrevented).toBe(false);
      expect(press(input, "Enter", mark).defaultPrevented).toBe(false);
    }
    expect(run).not.toHaveBeenCalled();
    expect(root.querySelector("dialog")!.open).toBe(true);
    press(input, "Enter");
    expect(run).toHaveBeenCalledOnce();
  });

  it("does not clear the search field on Escape", () => {
    const root = mount(() => <SearchField />);
    const input = root.querySelector("input")!;
    input.value = "alpha";
    for (const mark of COMPOSING) press(input, "Escape", mark);
    expect(input.value).toBe("alpha");
    press(input, "Escape");
    expect(input.value).toBe("");
  });

  it("does not finish a rename in the file tree", () => {
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
    HTMLElement.prototype.getBoundingClientRect = () =>
      ({ x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600 }) as DOMRect;
    setState("entries", [{ id: 1, path: "Alpha.md", name: "Alpha.md", depth: 0, kind: "note", parent: null }]);
    setRenaming("Alpha.md");
    const root = mount(() => <FileTree />);
    const input = () => root.querySelector<HTMLInputElement>(".tree-rename");
    expect(input()).not.toBeNull();
    for (const mark of COMPOSING) {
      press(input()!, "Enter", mark);
      press(input()!, "Escape", mark);
    }
    expect(input()).not.toBeNull();
    press(input()!, "Escape");
    expect(input()).toBeNull();
    expect(state.entries).toHaveLength(1);
  });
});
