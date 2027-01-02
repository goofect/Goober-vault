import { describe, expect, it } from "vitest";
import {
  addOnRight, aside,
  arrangeEdit, carve, changeSpace, cut, divide, isSplit, join, keepAsDrawn, LEAST, mirrored, moveTo, newItem, onlyWith, place, readTree, rebase, remove, sameNumbers, settle, slide, space, spacesOf, styleLine, toggleKeep, trade,
  resized, withoutTakenSides, type Split, type Tree,
} from "./arrangeTree";
import { applyArrange } from "./testLayout";

const W = 1200;
const H = 800;
const FILE = {
  format: 2,
  id: "alpha",
  root: {
    type: "row", weights: [1, 3], note: "kept",
    children: [{ tabs: [{ kind: "list", name: "Alpha" }] }, { tabs: [{ kind: "editor" }], extra: 1 }],
  },
  docks: { left: { tabs: [{ kind: "file_tree" }], size: 0.25 }, bottom: { tabs: [{ kind: "diagnostics" }], hidden: true } },
};
const read = (file: unknown = FILE) => readTree(file, "alpha", W, H);
const sizes = (tree: Tree) => place(tree, W, H).spaces.map(({ x, y, w, h }) => [x, y, w, h]);
const kinds = (tree: Tree) => spacesOf(tree).map((part) => part.items.map((item) => item.panel.kind));
const covers = (tree: Tree) => place(tree, W, H).spaces.reduce((area, part) => area + part.w * part.h, 0) === W * H;

describe("reading a layout", () => {
  it("shows docks as spaces, at their sizes, and leaves a hidden one out", () => {
    const tree = read();
    expect(kinds(tree)).toEqual([["file_tree"], ["list"], ["editor"]]);
    expect(sizes(tree)).toEqual([[0, 0, 300, 800], [300, 0, 225, 800], [525, 0, 675, 800]]);
  });

  it("starts from the sizes this device shows", () => {
    const tree = readTree(FILE, "alpha", W, H, {
      splits: { "alpha:/root": { "alpha:/root/children/0": 1, "alpha:/root/children/1": 1 } },
      docks: { left: 0.5 },
    });
    expect(sizes(tree).map(([, , w]) => w)).toEqual([600, 300, 300]);
  });
});

describe("writing a layout", () => {
  it("changes nothing when nothing was drawn", () => {
    const written = applyArrange(FILE, arrangeEdit(read(), W, H).edit);
    expect(written.docks).toEqual(FILE.docks);
    expect(written.root).toEqual({ ...FILE.root, weights: [0.25, 0.75] });
  });

  it("keeps a dock while its space is whole, and makes it an ordinary space once divided", () => {
    const tree = read();
    const dock = spacesOf(tree)[0];
    const divided = applyArrange(FILE, arrangeEdit(cut(tree, dock.id, "column", 500, H), W, H).edit);
    expect(divided.docks).toEqual({ bottom: FILE.docks.bottom });
    expect(divided.root).toMatchObject({ type: "row", children: [{ type: "column" }, { ...FILE.root, weights: [0.25, 0.75] }] });
    expect(JSON.stringify(divided)).not.toContain("size");
  });

  it("points a tree edited during the save at the file as written", () => {
    const tree = read();
    const [dock, list, editor] = spacesOf(tree);
    const sent = trade(cut(tree, dock.id, "column", 500, H), list.id, editor.id);
    const { edit, places } = arrangeEdit(sent, W, H);
    const file = applyArrange(FILE, edit);
    // What a space holds keeps its number when it is traded to another place.
    const later = changeSpace(sent, editor.id, (part) => ({ ...part, items: [...part.items, newItem({ kind: "record" })] }));
    const next = applyArrange(file, arrangeEdit(rebase(later, places, sent), W, H).edit);
    expect(kinds(readTree(next, "alpha", W, H))).toEqual([["file_tree"], [], ["editor", "record"], ["list"]]);
    expect(sizes(readTree(next, "alpha", W, H))).toEqual(sizes(sent));
  });

  it("moves a space beside another and along a side, and a side of the window stays one", () => {
    const tree = read();
    const [dock, list, editor] = spacesOf(tree);
    const width = place(tree, W, H).spaces[0].w;
    const right = moveTo(tree, dock.id, null, "right", W, H);
    expect(kinds(right).at(-1)).toEqual(["file_tree"]);
    expect(place(right, W, H).spaces.at(-1)).toMatchObject({ x: W - width, w: width, h: H });
    const file = applyArrange(FILE, arrangeEdit(right, W, H).edit);
    expect(Object.keys(file.docks as object).sort()).toEqual(["bottom", "right"]);
    expect(kinds(readTree(file, "alpha", W, H))).toEqual(kinds(right));
    // Beside another space it is an ordinary one.
    const inside = moveTo(tree, dock.id, editor.id, "bottom", W, H);
    expect(Object.keys(applyArrange(FILE, arrangeEdit(inside, W, H).edit).docks as object)).toEqual(["bottom"]);
    expect(moveTo(tree, list.id, list.id, "left", W, H)).toBe(tree);
  });

  it("gives what is read again the numbers of what held the same", () => {
    const before = read();
    const again = sameNumbers({ tree: before, floats: [] }, { tree: mirrored(read()), floats: [] }).tree;
    const numbers = (tree: Tree) => spacesOf(tree).map((part) => part.id);
    expect(numbers(again)).toEqual(numbers(before).reverse());
    // Two that hold the same are still two.
    const twice = readTree({ root: { type: "row", children: [{ tabs: [{ kind: "tags" }] }, { tabs: [{ kind: "tags" }] }] } }, "alpha", W, H);
    expect(new Set(numbers(sameNumbers({ tree: twice, floats: [] }, { tree: twice, floats: [] }).tree)).size).toBe(2);
  });

  it("adds a space on the right, inside a side of the window that is there", () => {
    const tree = mirrored(read());
    const next = addOnRight(tree, space([newItem({ kind: "outline" })]), 200, W, H);
    expect(kinds(next)).toEqual([["editor"], ["list"], ["outline"], ["file_tree"]]);
    expect(place(next, W, H).spaces[2].w).toBe(200);
    expect(Object.keys(applyArrange(FILE, arrangeEdit(next, W, H).edit).docks as object)).toContain("right");
  });

  it("leaves what the file has at the other side, and does not show, as it was", () => {
    const file = { ...FILE, docks: { ...FILE.docks, right: { hidden: true, tabs: [] } } };
    const tree = readTree(file, "alpha", W, H);
    const moved = withoutTakenSides(moveTo(tree, spacesOf(tree)[0].id, null, "right", W, H), file);
    const next = applyArrange(file, arrangeEdit(moved, W, H).edit);
    expect((next.docks as Record<string, unknown>).right).toEqual({ hidden: true, tabs: [] });
    expect(kinds(readTree(next, "alpha", W, H)).at(-1)).toEqual(["file_tree"]);
  });

  it("turns a layout the other way round and back, and keeps only some of its spaces", () => {
    const tree = read();
    expect(kinds(mirrored(tree))).toEqual([...kinds(tree)].reverse());
    expect(mirrored(mirrored(tree))).toEqual(tree);
    const only = onlyWith(tree, (part) => part.items.some((item) => item.panel.kind === "editor"))!;
    expect(place(only, W, H).spaces).toHaveLength(1);
    expect(onlyWith(only, () => true)).toBeNull();
    expect(onlyWith(tree, () => false)).toBeNull();
  });

  it("keeps what a panel was given during the save", () => {
    const sent = read();
    const { edit, places } = arrangeEdit(sent, W, H);
    const file = applyArrange(FILE, edit);
    const [dock] = spacesOf(sent);
    const later = changeSpace(sent, dock.id, (part) => ({ ...part, items: part.items.map(({ uid, panel }) => ({ uid, panel: { ...panel, title: "Mine" } })) }));
    const next = applyArrange(file, arrangeEdit(rebase(later, places, sent), W, H).edit);
    expect(JSON.stringify(next)).toContain('"title":"Mine"');
  });

  it("moves a node it does not know as it is", () => {
    const file = { ...FILE, docks: {}, root: { type: "row", children: [{ type: "later", value: 1 }, { tabs: [] }] } };
    const tree = read(file);
    const [first, second] = spacesOf(tree);
    expect(applyArrange(file, arrangeEdit(trade(tree, first.id, second.id), W, H).edit).root)
      .toMatchObject({ children: [{ tabs: [] }, { type: "later", value: 1 }] });
  });

  it("stays whole and readable through many random edits", () => {
    let seed = 7;
    const random = (below: number) => (seed = (seed * 48271) % 2147483647) % below;
    let file: Record<string, unknown> = FILE;
    let tree = read();
    for (let step = 0; step < 400; step += 1) {
      const { spaces, lines } = place(tree, W, H);
      const part = spaces[random(spaces.length)];
      const line = lines[random(Math.max(1, lines.length))];
      const action = random(7);
      if (action === 0 && part.w >= 2 * LEAST) tree = cut(tree, part.space.id, "row", LEAST + random(part.w - 2 * LEAST + 1), part.w);
      else if (action === 1 && part.h >= 2 * LEAST) tree = cut(tree, part.space.id, "column", LEAST + random(part.h - 2 * LEAST + 1), part.h);
      else if (action === 2 && line) tree = slide(tree, line.split.id, random(W));
      else if (action === 3 && spaces.length > 3) tree = remove(tree, part.space.id);
      else if (action === 4 && line) tree = join(tree, line.split.id)?.tree ?? tree;
      else if (action === 5) tree = trade(tree, part.space.id, spaces[random(spaces.length)].space.id);
      else if (action === 6) tree = carve(tree, part.space.id, part.w, part.h, { l: 120, t: 120, r: part.w, b: part.h - 130 })?.tree ?? tree;
      expect(covers(tree)).toBe(true);
      expect(place(tree, W, H).spaces.every(({ w, h }) => w >= LEAST && h >= LEAST)).toBe(true);
      const { edit, places } = arrangeEdit(tree, W, H);
      file = applyArrange(file, edit);
      tree = rebase(tree, places, tree);
      expect(kinds(readTree(file, "alpha", W, H))).toEqual(kinds(tree));
    }
  });
});

describe("lines", () => {
  it("resizes only the spaces that touch the line", () => {
    const tree = divide(space(), 0, "row", 1, W);
    const three = divide(tree, tree.id, "row", 3, W) as Split;
    expect(sizes(slide(three, three.id, 500)).map(([, , w]) => w)).toEqual([500, 300, 400]);
  });

  it("stops at the least size", () => {
    const start = space();
    const two = cut(start, start.id, "row", 600, W);
    expect(sizes(slide(two, two.id, 5000)).map(([, , w]) => w)).toEqual([W - LEAST, LEAST]);
  });

  it("joins what is on both sides as tabs", () => {
    const tree = read({ ...FILE, docks: {} });
    const joined = join(tree, tree.id)!;
    expect(isSplit(joined.tree)).toBe(false);
    expect(kinds(joined.tree)).toEqual([["editor", "list"]]);
  });

  it("does not join two divided sides", () => {
    const start = space();
    const two = cut(start, start.id, "row", 600, W) as Split;
    const four = cut(cut(two, two.a.id, "column", 400, H), two.b.id, "column", 400, H);
    expect(join(four, two.id)).toBeNull();
  });
});

describe("boxes", () => {
  it("cuts a space of exactly the drawn size and keeps the rest around it", () => {
    const start = space([newItem({ kind: "editor" })]);
    const made = carve(start, start.id, W, H, { l: 200, r: 600, t: 150, b: 500 })!;
    expect(place(made.tree, W, H).spaces.find((part) => part.space.id === made.inner)).toMatchObject({ x: 200, y: 150, w: 400, h: 350 });
    expect(covers(made.tree)).toBe(true);
    expect(kinds(made.tree).flat()).toEqual(["editor"]);
  });

  it("is nothing when it is the whole space or too small", () => {
    const start = space();
    expect(carve(start, start.id, W, H, { l: 5, r: W - 5, t: 5, b: H - 5 })).toBeNull();
    expect(carve(start, start.id, W, H, { l: 300, r: 330, t: 300, b: 700 })).toBeNull();
  });
});

describe("spaces that keep their size", () => {
  const kept = (axis: "width" | "height", index: number) => {
    const tree = read();
    const part = place(tree, W, H).spaces[index];
    return toggleKeep(tree, part.space.id, axis, axis === "width" ? part.w : part.h);
  };

  it("stay as they are in another window, and the others stretch", () => {
    expect(place(settle(kept("width", 0), 1500, H), 1500, H).spaces.map(({ w }) => w)).toEqual([300, 300, 900]);
  });

  it("are written in pixels of the workbench, and read back", () => {
    const scale = { x: 0.5, y: 1 };
    const file = applyArrange(FILE, arrangeEdit(kept("width", 0), W, H, scale).edit);
    expect((file.docks as Record<string, unknown>).left).toMatchObject({ keep: { width: 600 } });
    const back = readTree(file, "alpha", W, H, undefined, scale);
    expect(spacesOf(back)[0].keep).toEqual({ width: 300 });
    expect(spacesOf(readTree(file, "alpha", W, H, { splits: {}, docks: {}, kept: { left: { width: 500 } } }, scale))[0].keep).toEqual({ width: 250 });
  });

  it("keep the size a line is dragged to, and let go when asked", () => {
    const tree = kept("width", 0);
    if (!isSplit(tree)) throw new Error("expected a line");
    const dragged = keepAsDrawn(slide(tree, tree.id, 360), W, H);
    const [first] = spacesOf(dragged);
    expect(first.keep).toEqual({ width: 360 });
    expect(spacesOf(toggleKeep(dragged, first.id, "width", 360))[0].keep).toBeUndefined();
  });
});

describe("lines with a style of their own", () => {
  const DASHED = { width: 2, style: "dashed" as const, color: "#336699" };
  const lines = (tree: Tree) => place(tree, W, H).lines.map((line) => line.split.line);
  const written = (tree: Tree) => applyArrange(FILE, arrangeEdit(tree, W, H).edit) as typeof FILE & { root: { children: unknown[] } };

  it("are read, written back to the same line, and taken off again", () => {
    const tree = read();
    const [dock, middle] = place(tree, W, H).lines.map((line) => line.split.id);
    const styled = styleLine(styleLine(tree, dock, DASHED), middle, { width: 0 });
    const file = written(styled);
    expect(file.docks.left).toMatchObject({ line: DASHED });
    expect(file.root.children).toMatchObject([{ tabs: [{ kind: "list" }] }, { line: { width: 0 }, extra: 1 }]);
    expect(lines(read(file))).toEqual([DASHED, { width: 0 }]);
    expect(written(styleLine(styled, middle, { width: undefined })).root.children[1]).not.toHaveProperty("line");
  });

  it("stay on their line when a space before it is divided", () => {
    const tree = read();
    const [, middle] = place(tree, W, H).lines.map((line) => line.split.id);
    const first = spacesOf(tree)[1];
    const next = cut(styleLine(tree, middle, DASHED), first.id, "row", 110, 225);
    expect(written(next).root.children.map((child) => (child as { line?: unknown }).line)).toEqual([undefined, undefined, DASHED]);
  });

  it("leave out what the core cannot use", () => {
    const file = structuredClone(FILE) as unknown as { root: { children: Array<Record<string, unknown>> } };
    file.root.children[1].line = { width: 99, style: "wavy", color: "#336699" };
    expect(lines(read(file))).toEqual([undefined, { color: "#336699" }]);
  });
});

describe("pulling a side or corner", () => {
  const rect = { left: 100, top: 100, width: 200, height: 100 };

  it("moves only what was pulled, and stops at the least size and at the window", () => {
    expect(resized(rect, "e", 50, 50, 1000, 800)).toEqual({ ...rect, width: 250 });
    expect(resized(rect, "nw", -20, -30, 1000, 800)).toEqual({ left: 80, top: 70, width: 220, height: 130 });
    expect(resized(rect, "w", 500, 0, 1000, 800)).toEqual({ ...rect, left: 260, width: 40 });
    expect(resized(rect, "n", 0, -500, 1000, 800)).toEqual({ ...rect, top: 0, height: 200 });
    expect(resized(rect, "se", 5000, 5000, 1000, 800)).toEqual({ ...rect, width: 900, height: 700 });
  });
});

describe("where a new piece starts", () => {
  const rect = { left: 40, top: 40, width: 100, height: 50 };

  it("steps up and to the left when there is no room below, and stays in the window", () => {
    expect(aside(rect, [], 140, 90)).toEqual(rect);
    expect(aside(rect, [rect], 140, 90)).toEqual({ ...rect, left: 16, top: 16 });
    // With no room either way it goes where it was asked to.
    expect(aside(rect, [rect], 100, 50)).toEqual(rect);
  });
});
