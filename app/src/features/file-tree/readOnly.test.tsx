// @vitest-environment jsdom
// REQ-STO-10: a read-only vault does not offer file changes.
import { render } from "solid-js/web";
import { afterEach, describe, expect, it } from "vitest";
import { setState } from "../../state/vault";
import { setRenaming } from "./actions";
import { ContextMenu } from "./ContextMenu";
import { FileTree } from "./FileTree";

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  setRenaming(null);
  setState({ readOnly: false, entries: [], cursor: null });
  document.body.replaceChildren();
});

async function mount(readOnly: boolean, count = 1) {
  const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
  setState({
    readOnly,
    cursor: count ? "Alpha.md" : null,
    entries: count ? [{ id: 0, path: "Alpha.md", name: "Alpha.md", depth: 0, kind: "note", parent: null }] : [],
  });
  const root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <><FileTree /><ContextMenu /></>, root);
  await new Promise((resolve) => setTimeout(resolve, 20));
  return { root, tree: root.querySelector<HTMLElement>("[role='tree']")! };
}

const rightClick = (target: Element) => target.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
const press = (target: Element, init: KeyboardEventInit) => target.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, ...init }));

describe("FileTree in a read-only vault", () => {
  it("offers no menu of file changes and no rename field", async () => {
    const { root, tree } = await mount(true);
    const row = root.querySelector<HTMLElement>(".tree-row")!;
    rightClick(row);
    rightClick(tree);
    press(tree, { key: "F10", shiftKey: true });
    expect(document.querySelector("[role='menu']")).toBeNull();
    press(tree, { key: "F2" });
    expect(root.querySelector(".tree-rename")).toBeNull();
    expect(row.getAttribute("draggable")).toBe("false");
  });

  it("still offers them in a writable vault", async () => {
    const { root, tree } = await mount(false);
    const row = root.querySelector<HTMLElement>(".tree-row")!;
    expect(row.getAttribute("draggable")).toBe("true");
    rightClick(row);
    expect([...document.querySelectorAll("[role='menuitem'] [data-part=menu-label]")].map((label) => label.textContent))
      .toEqual(["Open in new tab", "New note", "New folder", "Rename", "Style this note", "Show in other folders", "Move to trash", "Show trash"]);
    press(tree, { key: "F2" });
    expect(root.querySelector(".tree-rename")).not.toBeNull();
  });

  it("does not suggest creating a note in an empty read-only folder", async () => {
    const { root } = await mount(true, 0);
    expect(root.querySelector(".tree-empty")?.textContent).toBe("This folder has no notes yet.");
  });
});
