// @vitest-environment jsdom
// Stage 0 baseline (docs/implementation-roadmap.md §3): the file tree is virtualized, so
// the page holds only the rows in view plus a small overscan, however large the vault.
import { render } from "solid-js/web";
import { describe, expect, it, vi } from "vitest";
import { host as appHost, type TreeEntry } from "../../host";
import { setState } from "../../state/vault";
import { notifyAppearanceChanged } from "../../state/appearance";
import { FileTree } from "./FileTree";

function entries(n: number): TreeEntry[] {
  return Array.from({ length: n }, (_, i) => ({ id: i, path: `item-${i}.md`, name: `item-${i}.md`, depth: 0, kind: "note", parent: null }));
}

describe("FileTree", () => {
  it("keeps the rows in the page bounded, not one per note", async () => {
    // jsdom lays nothing out: give every element a 600 px tall box, like a window.
    const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
    HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
    setState("entries", entries(10_000));
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => <FileTree />, host);
    await new Promise((r) => setTimeout(r, 50));
    const rows = host.querySelectorAll(".tree-row").length;
    const canvas = host.querySelector<HTMLElement>(".tree-canvas");
    console.info("W1_VIRTUAL_ROWS=" + JSON.stringify({ surface: "file_tree", total: 10_000, rendered: rows }));
    dispose();
    host.remove();
    // 600 px of 28 px rows is about 22, plus the overscan on each side.
    expect(rows).toBeGreaterThan(15);
    expect(rows).toBeLessThan(100);
    // The spacer still stands for every row, so the scrollbar is the vault's full length.
    expect(parseFloat(canvas!.style.height)).toBeGreaterThan(10_000 * 20);
  });

  it("keeps the far active row announced with tree sibling positions", async () => {
    const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
    HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
    setState("entries", entries(10_000));
    setState("cursor", "item-0.md");
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => <FileTree />, host);
    await new Promise((r) => setTimeout(r, 50));

    const tree = host.querySelector<HTMLElement>("[role='tree']")!;
    tree.focus();
    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
    const activeId = tree.getAttribute("aria-activedescendant");
    const activeRow = activeId ? document.getElementById(activeId) : null;

    expect(document.activeElement).toBe(tree);
    expect(activeRow?.getAttribute("role")).toBe("treeitem");
    expect(activeRow?.getAttribute("aria-level")).toBe("1");
    expect(activeRow?.getAttribute("aria-selected")).toBe("true");
    expect(activeRow?.querySelector(".tree-name")?.textContent).toBe("item-9999.md");
    expect(activeRow?.getAttribute("aria-posinset")).toBe("10000");
    expect(activeRow?.getAttribute("aria-setsize")).toBe("10000");
    expect(host.querySelectorAll("[role='treeitem']").length).toBeLessThan(100);

    setState("entries", entries(10_000).reverse());
    await new Promise((resolve) => setTimeout(resolve, 0));

    const reorderedRow = document.getElementById(activeId!);
    expect(document.activeElement).toBe(tree);
    expect(tree.getAttribute("aria-activedescendant")).toBe(activeId);
    expect(reorderedRow?.querySelector(".tree-name")?.textContent).toBe("item-9999.md");
    expect(reorderedRow?.getAttribute("aria-posinset")).toBe("1");
    expect(reorderedRow?.getAttribute("aria-setsize")).toBe("10000");

    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    const nextActiveId = tree.getAttribute("aria-activedescendant");
    const nextActiveRow = nextActiveId ? document.getElementById(nextActiveId) : null;
    expect(document.activeElement).toBe(tree);
    expect(nextActiveRow?.querySelector(".tree-name")?.textContent).toBe("item-9998.md");
    expect(nextActiveRow?.getAttribute("aria-posinset")).toBe("2");

    dispose();
    host.remove();
  });

  it("drops the active descendant when its file disappears", async () => {
    setState("entries", entries(3));
    setState("cursor", "item-1.md");
    const pathTrash = vi.spyOn(appHost, "pathTrash").mockResolvedValue(".trash/item-0.md");
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => <FileTree />, host);

    const tree = host.querySelector<HTMLElement>("[role='tree']")!;
    tree.focus();
    expect(document.getElementById(tree.getAttribute("aria-activedescendant")!)).not.toBeNull();

    setState("entries", [entries(3)[0], entries(3)[2]]);
    expect(document.activeElement).toBe(tree);
    expect(tree.getAttribute("aria-activedescendant")).toBeNull();
    expect(host.querySelectorAll("[role='treeitem']")).toHaveLength(2);

    try {
      tree.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
      expect(pathTrash).not.toHaveBeenCalled();
    } finally {
      pathTrash.mockRestore();
    }

    setState("entries", []);
    expect(document.activeElement).toBe(tree);
    expect(tree.getAttribute("aria-activedescendant")).toBeNull();
    expect(host.querySelectorAll("[role='treeitem']")).toHaveLength(0);

    dispose();
    host.remove();
  });

  it("remeasures virtual rows when root density changes", async () => {
    const stylesheet = document.createElement("style");
    stylesheet.textContent = `
      :root { --row-height: 28px; }
      :root[data-density="compact"] { --row-height: 24.5px; }
    `;
    document.head.append(stylesheet);
    delete document.documentElement.dataset.density;

    const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
    HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
    setState("entries", entries(10_000));
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => <FileTree />, host);

    try {
      await new Promise((resolve) => setTimeout(resolve, 50));
      const canvas = host.querySelector<HTMLElement>(".tree-canvas")!;
      expect(canvas.style.height).toBe("280000px");

      document.documentElement.dataset.density = "compact";
      notifyAppearanceChanged();
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(canvas.style.height).toBe("245000px");
    } finally {
      dispose();
      host.remove();
      stylesheet.remove();
      delete document.documentElement.dataset.density;
    }
  });
});
