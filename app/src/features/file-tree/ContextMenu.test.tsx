// @vitest-environment jsdom
import { render } from "solid-js/web";
import { describe, expect, it, vi } from "vitest";
import { attachContextMenu, ContextMenu, keyLabel, openMenu } from "./ContextMenu";

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const escape = () => document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));

describe("context menu", () => {
  it("removes its window listeners when it closes", async () => {
    const root = document.createElement("div");
    document.body.append(root);
    const dispose = render(() => <ContextMenu />, root);
    const add = vi.spyOn(window, "addEventListener");
    const remove = vi.spyOn(window, "removeEventListener");
    for (let i = 0; i < 2; i++) {
      openMenu(0, 0, [{ label: "Item", run: () => {} }]);
      await settle();
      escape();
      await settle();
    }
    expect(root.querySelector("[role='menu']")).toBeNull();
    const added = add.mock.calls.map(([type, listener]) => [type, listener]);
    expect(added.map(([type]) => type)).toContain("blur");
    for (const [type, listener] of added) {
      expect(remove.mock.calls.some((call) => call[0] === type && call[1] === listener), `${type} listener removed`).toBe(true);
    }
    add.mockRestore();
    remove.mockRestore();
    dispose();
    root.remove();
  });

  it("closes when the window loses focus", async () => {
    const root = document.createElement("div");
    document.body.append(root);
    const dispose = render(() => <ContextMenu />, root);
    openMenu(0, 0, [{ label: "Item", run: () => {} }]);
    await settle();
    window.dispatchEvent(new Event("blur"));
    expect(root.querySelector("[role='menu']")).toBeNull();
    dispose();
    root.remove();
  });
});

describe("context menu items and keys", () => {
  const key = (on: Element, name: string, more: KeyboardEventInit = {}) =>
    on.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true, ...more }));
  const label = () => document.activeElement!.querySelector("[data-part=menu-label]")!.textContent;

  it("opens from the keyboard on any element, and marks checked and unusable items", async () => {
    const root = document.body.appendChild(document.createElement("div"));
    const target = document.body.appendChild(document.createElement("button"));
    const dispose = render(() => <ContextMenu />, root);
    const run = vi.fn();
    const detach = attachContextMenu(target, () => [
      { label: "Alpha", run },
      { label: "Beta", run, checked: true },
      { label: "Gamma", run, disabled: true, separated: true },
    ]);
    target.focus();
    key(target, "F10", { shiftKey: true });
    await settle();
    expect(label()).toBe("Alpha");
    const menu = root.querySelector("[role='menu']")!;
    expect(menu.querySelector("[role='menuitemcheckbox']")!.getAttribute("aria-checked")).toBe("true");
    expect(menu.querySelectorAll("[role='separator']")).toHaveLength(1);
    key(document.activeElement!, "End");
    expect(label()).toBe("Gamma");
    (document.activeElement as HTMLElement).click();
    expect(run).not.toHaveBeenCalled();
    key(document.activeElement!, "Home");
    key(document.activeElement!, "b");
    expect(label()).toBe("Beta");
    key(document.activeElement!, "Escape");
    expect(document.activeElement).toBe(target);
    detach();
    key(target, "ContextMenu");
    await settle();
    expect(root.querySelector("[role='menu']")).toBeNull();
    dispose();
    document.body.replaceChildren();
  });
});

it("writes arrow keys as arrows", () => {
  expect(keyLabel("Mod+Alt+Arrowleft")).toBe("Ctrl+Alt+←");
  expect(keyLabel("Alt+ArrowDown")).toBe("Alt+↓");
});
