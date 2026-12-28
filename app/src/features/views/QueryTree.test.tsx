// @vitest-environment jsdom
import { render } from "solid-js/web";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueryRow, SavedViewEdge, SavedViewSpec } from "../../host";
import { notifyAppearanceChanged } from "../../state/appearance";
import { setState, state } from "../../state/vault";
const hostMock = vi.hoisted(() => ({ inferredEdges: vi.fn() }));
vi.mock("../../host", () => ({ host: hostMock }));

import { QueryTree } from "./QueryTree";

const view: Pick<SavedViewSpec, "name" | "fields" | "tree"> & {
  tree: NonNullable<SavedViewSpec["tree"]>;
} = {
  name: "Declared tree",
  fields: ["status"],
  tree: { predicate: "owner", dir: "outgoing", depth: 4 },
};

const row = (note: string): QueryRow => ({
  entity_id: note,
  note,
  modified: null,
  block_id: null,
  kind: null,
  properties: [],
  formulas: {},
});

const edge = (source: string, target: string): SavedViewEdge => ({
  predicate: "owner",
  source,
  target,
  origins: ["authored"],
});

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");
const originalTreeRowHeight = document.documentElement.style.getPropertyValue("--tree-row-height");

beforeEach(() => {
  hostMock.inferredEdges.mockReset();
  hostMock.inferredEdges.mockResolvedValue({ edges: [], truncated: false });
  const rect = {
    x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240,
    toJSON() {},
  };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 720 });
  document.documentElement.style.setProperty("--tree-row-height", "44px");
  setState("treeParents", null);
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  setState("treeParents", null);
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  if (clientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", clientWidth);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
  if (originalTreeRowHeight) document.documentElement.style.setProperty("--tree-row-height", originalTreeRowHeight);
  else document.documentElement.style.removeProperty("--tree-row-height");
});

describe("QueryTree", () => {
  it("draws a tree that arrives after the view said the note is not in it, and follows scrolling", async () => {
    const many = Array.from({ length: 200 }, (_, index) => row(`entry-${index}.md`));
    const links = many.slice(1).map((child) => edge("entry-0.md", child.note));
    const [rows, setRows] = createSignal<QueryRow[]>([]);
    dispose = render(() => <QueryTree view={view} rows={rows()} edges={links} focusedNote="entry-0.md" />, root);
    const tick = () => new Promise((resolve) => setTimeout(resolve, 20));
    const drawn = () => [...root.querySelectorAll<HTMLElement>("[role='treeitem']")].map((element) => element.getAttribute("aria-label")!);
    await tick();
    setRows(many);
    await tick();
    expect(drawn().join()).toContain("entry-0.md");

    setRows([]);
    await tick();
    setRows(many);
    await tick();
    const scroller = root.querySelector<HTMLElement>(".query-tree-scroll")!;
    Object.defineProperty(scroller, "scrollTop", { configurable: true, get: () => 100 * 44 });
    scroller.dispatchEvent(new Event("scroll"));
    await tick();
    expect(drawn().join()).toContain("entry-10");
  });

  it("renders the focused root and reachable rows with levels and cycle protection", async () => {
    const rows = [row("entry.md"), row("item.md"), row("group.md")];
    const edges = [edge("entry.md", "item.md"), edge("item.md", "group.md"), edge("group.md", "entry.md")];
    dispose = render(() => <QueryTree view={view} rows={rows} edges={edges} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const tree = root.querySelector<HTMLElement>("[role='tree']")!;
    const nodes = [...root.querySelectorAll<HTMLElement>("[role='treeitem']")];
    expect(tree.getAttribute("aria-label")).toBe("Declared tree");
    expect(nodes.map((node) => node.getAttribute("aria-level"))).toEqual(["1", "2", "3"]);
    expect(nodes.map((node) => node.querySelector(".query-tree-entry")?.textContent?.endsWith(".md"))).toEqual([false, false, false]);
    expect(nodes[0].getAttribute("aria-setsize")).toBe("1");
    expect(nodes[1].getAttribute("aria-setsize")).toBe("1");
    expect(nodes[0].getAttribute("aria-expanded")).toBe("true");
  });

  it("says a note's name once, without .md, with its folder apart", async () => {
    const named = { ...view, fields: [{ file: "name" as const }, "status"] };
    dispose = render(() => <QueryTree view={named} rows={[row("Group/entry.md")]} edges={[]} focusedNote="Group/entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 30));

    const node = root.querySelector<HTMLElement>("[role='treeitem']")!;
    expect(node.querySelector(".query-tree-entry")?.textContent).toBe("entry");
    expect(node.querySelector(".query-tree-path")?.textContent).toBe("Group");
    expect([...node.querySelectorAll(".query-tree-field-name")].map((name) => name.textContent)).toEqual(["status"]);
    expect(node.getAttribute("aria-label")).not.toContain("name:");
  });

  it("offers inferred relations only when some exist, and marks them", async () => {
    const rows = [row("entry.md"), row("item.md"), row("group.md")];
    dispose = render(() => <QueryTree view={view} rows={rows} edges={[edge("entry.md", "item.md")]} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(hostMock.inferredEdges).toHaveBeenCalledWith("owner");
    expect(root.querySelector(".query-tree-inferred-toggle")).toBeNull();
    dispose();

    hostMock.inferredEdges.mockResolvedValue({
      truncated: false,
      edges: [
        { predicate: "owner", source_path: "entry.md", target_path: "group.md", depth: 2, rule_kind: "transitive", via: ["entry.md", "item.md", "group.md"] },
        // A stored edge is never shown as inferred.
        { predicate: "owner", source_path: "entry.md", target_path: "item.md", depth: 1, rule_kind: "symmetric", via: [] },
      ],
    });
    root.replaceChildren();
    dispose = render(() => <QueryTree view={view} rows={rows} edges={[edge("entry.md", "item.md")]} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const toggle = root.querySelector<HTMLInputElement>(".query-tree-inferred-toggle input")!;
    expect(toggle.checked).toBe(false);
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(2);
    expect(root.querySelector(".query-tree-inferred")).toBeNull();

    toggle.click();
    await new Promise((resolve) => setTimeout(resolve, 50));
    const marked = [...root.querySelectorAll<HTMLElement>("[role='treeitem']")]
      .filter((node) => node.querySelector(".query-tree-inferred"));
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(3);
    expect(marked).toHaveLength(1);
    expect(marked[0].dataset.note).toBe("group.md");
    expect(marked[0].getAttribute("aria-label")).toContain("inferred by transitive");
    expect(marked[0].querySelector(".query-tree-inferred")!.getAttribute("title")).toContain("entry.md \u2192 item.md \u2192 group.md");

    toggle.click();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(2);
  });

  it("keeps the stored hierarchy when inferred relations are shown, and marks what they add", async () => {
    const rows = [row("entry.md"), row("item.md"), row("group.md"), row("topic.md")];
    const inferred = (source_path: string, target_path: string) =>
      ({ predicate: "owner", source_path, target_path, depth: 2, rule_kind: "transitive", via: [] });
    hostMock.inferredEdges.mockResolvedValue({
      truncated: false,
      edges: [inferred("entry.md", "group.md"), inferred("entry.md", "topic.md")],
    });
    const edges = [edge("entry.md", "item.md"), edge("item.md", "group.md"), edge("group.md", "topic.md")];
    dispose = render(() => <QueryTree view={view} rows={rows} edges={edges} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    root.querySelector<HTMLInputElement>(".query-tree-inferred-toggle input")!.click();
    await new Promise((resolve) => setTimeout(resolve, 50));
    const nodes = [...root.querySelectorAll<HTMLElement>("[role='treeitem']")];
    expect(nodes.map((node) => node.getAttribute("aria-level"))).toEqual(["1", "2", "3", "4"]);
    expect(nodes.map((node) => node.querySelector(".query-tree-inferred")?.textContent ?? "")).toEqual(["", "", "+1 inferred", "+1 inferred"]);
    expect(nodes.map((node) => node.querySelector(".query-tree-also-under"))).toEqual([null, null, null, null]);
    expect(nodes[2].getAttribute("aria-label")).toContain("inferred under: entry.md");
  });

  it("emits note style tags on the tree item root", async () => {
    const styled: QueryRow = {
      ...row("entry.md"),
      rules: { styles: [{ target: "note", set: { style_tag: ["tree-note"] } }], diagnostics: [] },
    };
    dispose = render(() => <QueryTree view={view} rows={[styled]} edges={[]} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(root.querySelector<HTMLElement>("[role='treeitem']")?.getAttribute("data-style")).toBe("tree-note");
  });

  it("sizes virtual rows from the semantic tree-height token", async () => {
    document.documentElement.style.setProperty("--tree-row-height", "52px");
    const rows = [row("entry.md"), row("item.md"), row("group.md")];
    const edges = [edge("entry.md", "item.md"), edge("entry.md", "group.md")];
    dispose = render(() => <QueryTree view={view} rows={rows} edges={edges} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    expect(parseFloat(root.querySelector<HTMLElement>(".query-tree-canvas")!.style.height)).toBe(156);
  });

  it("remeasures virtual rows when appearance changes their semantic height", async () => {
    const rows = [row("entry.md"), row("item.md"), row("group.md")];
    const edges = [edge("entry.md", "item.md"), edge("entry.md", "group.md")];
    dispose = render(() => <QueryTree view={view} rows={rows} edges={edges} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const canvas = root.querySelector<HTMLElement>(".query-tree-canvas")!;
    expect(parseFloat(canvas.style.height)).toBe(132);

    document.documentElement.style.setProperty("--tree-row-height", "52px");
    notifyAppearanceChanged();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(parseFloat(canvas.style.height)).toBe(156);
  });

  it("follows incoming edges and navigates and collapses with the keyboard", async () => {
    const incomingView = { ...view, tree: { ...view.tree, dir: "incoming" } };
    const rows = [row("entry.md"), row("item.md"), row("group.md")];
    const edges = [edge("item.md", "entry.md"), edge("group.md", "item.md")];
    const open = vi.fn();
    dispose = render(() => (
      <QueryTree view={incomingView} rows={rows} edges={edges} focusedNote="entry.md" onOpenEntry={open} />
    ), root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const tree = root.querySelector<HTMLElement>("[role='tree']")!;
    const key = (name: string) => tree.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true }));
    const active = () => document.getElementById(tree.getAttribute("aria-activedescendant") ?? "");
    key("ArrowDown");
    expect(active()?.getAttribute("aria-label")).toContain("item.md");
    key("Enter");
    expect(open).toHaveBeenCalledWith(rows[1], expect.anything());
    key("ArrowLeft");
    expect(active()?.getAttribute("aria-expanded")).toBe("false");
    key("ArrowLeft");
    expect(active()?.getAttribute("aria-label")).toContain("entry.md");
    key("ArrowLeft");
    expect(active()?.getAttribute("aria-expanded")).toBe("false");
    expect(root.querySelectorAll("[role='treeitem']")).toHaveLength(1);
  });

  it("opens a clicked note, and folds a branch from its arrow without opening it", async () => {
    const rows = [row("entry.md"), row("item.md")];
    const edges = [edge("entry.md", "item.md")];
    const open = vi.fn();
    dispose = render(() => (
      <QueryTree view={view} rows={rows} edges={edges} focusedNote="entry.md" onOpenEntry={open} />
    ), root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const items = () => [...root.querySelectorAll<HTMLElement>("[role='treeitem']")];

    items()[0].querySelector<HTMLElement>(".query-tree-disclosure")!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(items()).toHaveLength(1);
    expect(items()[0].getAttribute("aria-expanded")).toBe("false");
    expect(open).not.toHaveBeenCalled();

    items()[0].querySelector<HTMLElement>(".query-tree-disclosure")!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(items()).toHaveLength(2);

    items()[1].click();
    expect(open).toHaveBeenCalledOnce();
    expect(open).toHaveBeenCalledWith(rows[1], expect.anything());
  });

  it("draws a multiply-parented note once at its shallowest depth under the first sorted parent", async () => {
    const rows = [row("entry.md"), row("Bravo.md"), row("Alpha.md"), row("item.md")];
    const edges = [
      edge("entry.md", "Bravo.md"),
      edge("entry.md", "Alpha.md"),
      edge("Bravo.md", "item.md"),
      edge("Alpha.md", "item.md"),
      edge("item.md", "entry.md"),
    ];
    dispose = render(() => <QueryTree view={view} rows={rows} edges={edges} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 30));

    const nodes = [...root.querySelectorAll<HTMLElement>("[role='treeitem']")];
    const itemRows = nodes.filter((node) => node.dataset.note === "item.md");
    expect(itemRows).toHaveLength(1);
    expect(itemRows[0].getAttribute("aria-level")).toBe("3");
    expect(itemRows[0].getAttribute("aria-label")).toContain("also under 1: Alpha.md");
    expect(itemRows[0].querySelector(".query-tree-also-under")?.textContent).toBe("also under 1");
    // Outside the part whose overflow wraps out of sight.
    expect(itemRows[0].querySelector(".query-tree-also-under")?.closest(".query-tree-title")).toBeNull();
    expect(itemRows[0].querySelector(".query-tree-title .query-tree-entry")).not.toBeNull();
    expect(itemRows[0].querySelector(".query-tree-also-under")?.getAttribute("title")).toContain("Alpha.md");
  });

  it("keeps the shallowest owner and reports an alternate parent at the same depth", async () => {
    const rows = [row("entry.md"), row("item.md"), row("Alpha.md")];
    const edges = [
      edge("entry.md", "item.md"),
      edge("entry.md", "item.md"),
      edge("entry.md", "Alpha.md"),
      edge("Alpha.md", "item.md"),
    ];
    dispose = render(() => <QueryTree view={view} rows={rows} edges={edges} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 30));

    const nodes = [...root.querySelectorAll<HTMLElement>("[role='treeitem']")];
    const itemRows = nodes.filter((node) => node.getAttribute("aria-label")?.includes("item.md"));
    expect(itemRows).toHaveLength(1);
    expect(itemRows[0].getAttribute("aria-level")).toBe("2");
    expect(itemRows[0].getAttribute("aria-label")).toContain("also under 1: Alpha.md");
    expect(itemRows[0].getAttribute("aria-setsize")).toBe("2");
  });

  it("clears only the alternate-parent selection it owns", async () => {
    const rows = [row("entry.md"), row("Bravo.md"), row("Alpha.md"), row("item.md")];
    const edges = [
      edge("entry.md", "Bravo.md"),
      edge("entry.md", "Alpha.md"),
      edge("Bravo.md", "item.md"),
      edge("Alpha.md", "item.md"),
    ];
    dispose = render(() => <QueryTree view={view} rows={rows} edges={edges} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const tree = root.querySelector<HTMLElement>("[role='tree']")!;
    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "Home", bubbles: true }));
    for (let index = 0; index < 2; index += 1) {
      tree.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    }
    expect(state.treeParents?.note).toBe("item.md");
    expect(state.treeParents?.parents).toEqual(["Alpha.md"]);

    const otherSelection = { owner: "other-tree", note: "other.md", parents: ["other-parent.md"] };
    setState("treeParents", otherSelection);
    dispose();
    dispose = undefined;
    expect(state.treeParents).toEqual(otherSelection);
  });

  it("keeps DOM items bounded for a large set of direct children", async () => {
    const largeView = { ...view, tree: { ...view.tree, depth: 1 } };
    const rows = Array.from({ length: 10_001 }, (_, index) => row(index === 0 ? "entry.md" : `item-${index}.md`));
    const edges = rows.slice(1).map((child) => edge("entry.md", child.note));
    dispose = render(() => <QueryTree view={largeView} rows={rows} edges={edges} focusedNote="entry.md" />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const canvas = root.querySelector<HTMLElement>(".query-tree-canvas")!;
    expect(parseFloat(canvas.style.height)).toBeGreaterThan(10_001 * 40);
    expect(root.querySelectorAll("[role='treeitem']").length).toBeLessThan(100);
  });

  it("announces when the focused note is missing from the view result", () => {
    dispose = render(() => <QueryTree view={view} rows={[]} edges={[]} focusedNote="entry.md" />, root);
    expect(root.querySelector("[role='status']")?.textContent).toBe("The focused note is not in this view.");
  });

  it("draws the whole relation in a note that takes no part in it", () => {
    dispose = render(() => (
      <QueryTree
        view={view}
        rows={[row("index.md"), row("alpha.md"), row("bravo.md"), row("charlie.md")]}
        edges={[edge("alpha.md", "bravo.md"), edge("charlie.md", "bravo.md")]}
        focusedNote="index.md"
        wholeWhenUnrelated
      />
    ), root);
    const names = [...root.querySelectorAll("[role='treeitem']")].map((item) => item.getAttribute("aria-label") ?? item.textContent);
    expect(names.join(" ")).toContain("alpha.md");
    expect(names.join(" ")).toContain("charlie.md");
    expect(names.join(" ")).toContain("bravo.md");
    expect(names.join(" ")).not.toContain("index.md");
    expect(names).toHaveLength(3);
  });
});
