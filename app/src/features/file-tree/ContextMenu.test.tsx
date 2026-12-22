// @vitest-environment jsdom
import { render } from "solid-js/web";
import { describe, expect, it, vi } from "vitest";
import { ContextMenu, openMenu } from "./ContextMenu";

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
