// @vitest-environment jsdom
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backlink } from "../../host";

const hostMock = vi.hoisted(() => ({ linkBacklinks: vi.fn(), noteRead: vi.fn() }));
vi.mock("../../host", () => ({ host: hostMock, errorText: (error: { message?: string }) => error.message ?? String(error) }));

import { Backlinks } from "./Backlinks";
import { setState } from "../../state/vault";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");

beforeEach(() => {
  vi.clearAllMocks();
  setState("indexVersion", 0);
  hostMock.linkBacklinks.mockResolvedValue([]);
  hostMock.noteRead.mockResolvedValue({ text: "" });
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
    console.info("W1_VIRTUAL_ROWS=" + JSON.stringify({ surface: "backlinks", total: 10_000, rendered: rows.length }));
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
    const links = Array.from({ length: 10_000 }, (_, index) => ({
      source_path: `item-${index}.md`,
      target: "item",
      line: index + 1,
    }));
    hostMock.linkBacklinks
      .mockResolvedValueOnce(links)
      .mockResolvedValueOnce([...links].reverse());
    dispose = render(() => <Backlinks path="item.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const tree = root.querySelector<HTMLElement>("[role='tree']")!;
    tree.focus();
    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    const activeId = tree.getAttribute("aria-activedescendant");
    const activeRow = activeId ? document.getElementById(activeId) : null;
    const accessibleName = activeRow?.getAttribute("aria-label") ?? activeRow?.textContent ?? "";
    expect(document.activeElement).toBe(tree);
    expect(activeRow).not.toBeNull();
    expect(activeRow?.getAttribute("role")).toBe("treeitem");
    expect(activeRow?.getAttribute("aria-level")).toBe("1");
    expect(activeRow?.getAttribute("aria-selected")).toBe("true");
    expect(accessibleName).toContain("item-9999");
    expect(activeRow?.getAttribute("aria-posinset")).toBe("10000");
    expect(activeRow?.getAttribute("aria-setsize")).toBe("10000");
    expect(root.querySelectorAll("[role='treeitem']").length).toBeLessThan(100);

    setState("indexVersion", 1);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const reorderedRow = activeId ? document.getElementById(activeId) : null;
    expect(hostMock.linkBacklinks).toHaveBeenCalledTimes(2);
    expect(document.activeElement).toBe(tree);
    expect(tree.getAttribute("aria-activedescendant")).toBe(activeId);
    expect(reorderedRow?.textContent).toContain("item-9999");
    expect(reorderedRow?.getAttribute("aria-posinset")).toBe("1");
    expect(reorderedRow?.getAttribute("aria-setsize")).toBe("10000");
    expect(root.querySelectorAll("[role='treeitem']").length).toBeLessThan(100);
  });

  it("keeps the active source path through an index reorder", async () => {
    hostMock.linkBacklinks
      .mockResolvedValueOnce([
        { source_path: "item-a.md", target: "item", line: 1 },
        { source_path: "item-b.md", target: "item", line: 2 },
        { source_path: "item-c.md", target: "item", line: 3 },
      ])
      .mockResolvedValueOnce([
        { source_path: "item-b.md", target: "item", line: 2 },
        { source_path: "item-a.md", target: "item", line: 1 },
        { source_path: "item-c.md", target: "item", line: 3 },
      ]);
    dispose = render(() => <Backlinks path="item.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const tree = root.querySelector<HTMLElement>("[role='tree']")!;
    tree.focus();
    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    const activeId = tree.getAttribute("aria-activedescendant");
    expect(document.getElementById(activeId!)?.textContent).toContain("item-b");

    setState("indexVersion", 1);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const activeRow = document.getElementById(activeId!);
    expect(hostMock.linkBacklinks).toHaveBeenCalledTimes(2);
    expect(tree.getAttribute("aria-activedescendant")).toBe(activeId);
    expect(document.activeElement).toBe(tree);
    expect(activeRow?.textContent).toContain("item-b");
    expect(activeRow?.getAttribute("aria-posinset")).toBe("1");
    expect(activeRow?.getAttribute("aria-setsize")).toBe("3");
  });

  it("stays where it was scrolled when the index changes, and follows the arrow keys", async () => {
    const scrollTo = vi.fn();
    const original = Object.getOwnPropertyDescriptor(Element.prototype, "scrollTo");
    Object.defineProperty(Element.prototype, "scrollTo", { configurable: true, value: scrollTo });
    try {
      hostMock.linkBacklinks.mockImplementation(async () =>
        Array.from({ length: 200 }, (_, index) => ({ source_path: `item-${index}.md`, target: "item", line: 1 })));
      dispose = render(() => <Backlinks path="item.md" />, root);
      await new Promise((resolve) => setTimeout(resolve, 50));
      const tree = root.querySelector<HTMLElement>("[role='tree']")!;
      tree.scrollTop = 4_000;
      tree.dispatchEvent(new Event("scroll"));
      await new Promise((resolve) => setTimeout(resolve, 20));
      scrollTo.mockClear();

      setState("indexVersion", 1);
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect(hostMock.linkBacklinks).toHaveBeenCalledTimes(2);
      expect(scrollTo).not.toHaveBeenCalled();

      tree.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
      expect(scrollTo).toHaveBeenCalled();
    } finally {
      if (original) Object.defineProperty(Element.prototype, "scrollTo", original);
      else Reflect.deleteProperty(Element.prototype, "scrollTo");
    }
  });

  it("moves to the nearest note when the active one links here no more", async () => {
    const link = (name: string) => ({ source_path: `${name}.md`, target: "item", line: 1 });
    hostMock.linkBacklinks
      .mockResolvedValueOnce([link("item-a"), link("item-b"), link("item-c")])
      .mockResolvedValueOnce([link("item-a"), link("item-b")]);
    dispose = render(() => <Backlinks path="item.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const tree = root.querySelector<HTMLElement>("[role='tree']")!;
    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));

    setState("indexVersion", 1);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(document.getElementById(tree.getAttribute("aria-activedescendant")!)?.textContent).toContain("item-b");
  });

  it("keeps the newest backlink result when path requests race", async () => {
    let resolveOld!: (links: Backlink[]) => void;
    let resolveNew!: (links: Backlink[]) => void;
    hostMock.linkBacklinks
      .mockReturnValueOnce(new Promise<Backlink[]>((resolve) => { resolveOld = resolve; }))
      .mockReturnValueOnce(new Promise<Backlink[]>((resolve) => { resolveNew = resolve; }));
    const [path, setPath] = createSignal("item-a.md");
    dispose = render(() => <Backlinks path={path()} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const tree = root.querySelector<HTMLElement>("[role='tree']")!;
    tree.focus();
    setPath("item-b.md");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(hostMock.linkBacklinks).toHaveBeenCalledTimes(2);

    resolveNew([{ source_path: "Γ/項目-🧭.md", target: "item-b.md", line: 7 }]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const activeId = tree.getAttribute("aria-activedescendant");
    const activeRow = activeId ? document.getElementById(activeId) : null;
    expect(document.activeElement).toBe(tree);
    expect(activeRow?.getAttribute("role")).toBe("treeitem");
    expect(activeRow?.textContent).toContain("Γ/項目-🧭");

    resolveOld([{ source_path: "古い/以前.md", target: "item-a.md", line: 1 }]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(document.activeElement).toBe(tree);
    expect(tree.getAttribute("aria-activedescendant")).toBe(activeId);
    expect(root.textContent).toContain("Γ/項目-🧭");
    expect(root.textContent).not.toContain("古い/以前");
  });

  it("keeps an explicit empty state when no source links are present", async () => {
    dispose = render(() => <Backlinks path="item.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.textContent).toContain("No notes link here");
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(0);
    // Blank space under a note takes no focus from a click.
    expect(root.querySelector<HTMLElement>("[role='tree']")!.hidden).toBe(true);
  });
});

describe("Backlinks that cannot be read", () => {
  it("says so and reads again, instead of claiming no note links here", async () => {
    hostMock.linkBacklinks.mockRejectedValueOnce({ message: "index is busy" })
      .mockResolvedValue([{ source_path: "Other.md", target: "item", line: 2 }]);
    dispose = render(() => <Backlinks path="item.md" />, root);
    await vi.waitFor(() => expect(root.querySelector("[role='alert']")?.textContent).toContain("index is busy"));
    expect(root.textContent).not.toContain("No notes link here");

    root.querySelector<HTMLButtonElement>(".panel-state-retry")!.click();
    await vi.waitFor(() => expect(root.textContent).toContain("Linked from 1 note"));
    expect(root.querySelector("[role='alert']")).toBeNull();
  });
});

describe("Backlinks lines", () => {
  it("shows the line that links, with the link marked, reading each note once", async () => {
    hostMock.linkBacklinks.mockResolvedValue([{ source_path: "Other.md", target: "item", line: 3 }]);
    hostMock.noteRead.mockResolvedValue({ text: "# Other\n\n- Comes after [[item]] in order.\n" });
    dispose = render(() => <Backlinks path="item.md" />, root);
    await vi.waitFor(() => expect(root.querySelector(".backlink-text")?.textContent).toBe("Comes after item in order."));
    expect(root.querySelector(".backlink-text mark")?.textContent).toBe("item");
    expect(hostMock.noteRead).toHaveBeenCalledTimes(1);
  });
});
