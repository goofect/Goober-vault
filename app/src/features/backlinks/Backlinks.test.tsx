// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ linkBacklinks: vi.fn() }));
vi.mock("../../host", () => ({ host: hostMock }));

import { Backlinks } from "./Backlinks";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");

beforeEach(() => {
  vi.clearAllMocks();
  hostMock.linkBacklinks.mockResolvedValue([]);
  const rect = {
    x: 0, y: 0, top: 0, left: 0, right: 360, bottom: 240, width: 360, height: 240,
    toJSON() {},
  };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 360 });
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  if (clientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", clientWidth);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
});

describe("Backlinks", () => {
  it("keeps a large backlink tree bounded", async () => {
    hostMock.linkBacklinks.mockResolvedValue(
      Array.from({ length: 10_000 }, (_, index) => ({
        source_path: `item-${index}.md`,
        target: "item",
        line: index + 1,
      })),
    );
    dispose = render(() => <Backlinks path="item.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const rows = root.querySelectorAll("[role='treeitem']");
    const canvas = root.querySelector<HTMLElement>(".backlinks-canvas");
    expect(rows.length).toBeGreaterThan(8);
    expect(rows.length).toBeLessThan(100);
    expect(parseFloat(canvas!.style.height)).toBeGreaterThan(10_000 * 20);
  });

  it("keeps keyboard focus on the tree and announces the active row", async () => {
    hostMock.linkBacklinks.mockResolvedValue(
      Array.from({ length: 3 }, (_, index) => ({
        source_path: `item-${index}.md`,
        target: "item",
        line: index + 1,
      })),
    );
    dispose = render(() => <Backlinks path="item.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const tree = root.querySelector<HTMLElement>("[role='tree']")!;
    tree.focus();
    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    const activeId = tree.getAttribute("aria-activedescendant");
    const activeRow = activeId ? document.getElementById(activeId) : null;

    expect(document.activeElement).toBe(tree);
    expect(activeRow?.textContent).toContain("item-1");
    expect(activeRow?.getAttribute("aria-posinset")).toBe("2");
    expect(activeRow?.getAttribute("aria-setsize")).toBe("3");
  });

  it("keeps the far keyboard-active row announced without expanding the virtual range", async () => {
    hostMock.linkBacklinks.mockResolvedValue(
      Array.from({ length: 10_000 }, (_, index) => ({
        source_path: `item-${index}.md`,
        target: "item",
        line: index + 1,
      })),
    );
    dispose = render(() => <Backlinks path="item.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const tree = root.querySelector<HTMLElement>("[role='tree']")!;
    tree.focus();
    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    const activeId = tree.getAttribute("aria-activedescendant");
    const activeRow = activeId ? document.getElementById(activeId) : null;
    const accessibleName = activeRow?.getAttribute("aria-label") ?? activeRow?.textContent ?? "";
    expect(activeRow).not.toBeNull();
    expect(accessibleName).toContain("item-9999");
    expect(activeRow?.getAttribute("aria-posinset")).toBe("10000");
    expect(activeRow?.getAttribute("aria-setsize")).toBe("10000");
    expect(root.querySelectorAll("[role='treeitem']").length).toBeLessThan(100);
  });

  it("keeps an explicit empty state when no source links are present", async () => {
    dispose = render(() => <Backlinks path="item.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.textContent).toContain("No notes link here");
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(0);
  });
});
