// Tries to break the tree Arrange draws on: odd files, and long runs of edits in any order.

import { describe, expect, it } from "vitest";
import {
  arrangeEdit, carve, cut, divide, isSplit, join, keepAsDrawn, LEAST, mirrored, moveTo, place, readFloats, readTree, remove, slide, spacesOf, toggleKeep, trade,
  type Split, type Tree,
} from "./arrangeTree";
import { applyArrange } from "./testLayout";

const W = 1200;
const H = 800;

const editor = { tabs: [{ kind: "editor" }] };
const file = (root: unknown, more: Record<string, unknown> = {}) => ({ format: 2, id: "alpha", root, ...more });
const read = (raw: unknown) => readTree(raw, "alpha", W, H);

const sound = (tree: Tree) => {
  const { spaces } = place(tree, W, H);
  for (const { x, y, w, h } of spaces) {
    expect([x, y, w, h].every(Number.isInteger)).toBe(true);
    expect(x >= 0 && y >= 0 && w >= 0 && h >= 0 && x + w <= W && y + h <= H).toBe(true);
  }
  expect(spaces.reduce((area, part) => area + part.w * part.h, 0)).toBe(W * H);
};

describe("odd layout files", () => {
  it("reads a space whose type is not a word as a space, as the core does", () => {
    for (const type of [null, 5, true, {}]) {
      const tree = read(file({ type, ...editor }));
      expect(spacesOf(tree).map((part) => [part.unknown ?? false, part.items.length])).toEqual([[false, 1]]);
    }
  });

  it("draws any other odd node as one that cannot be read", () => {
    for (const node of [null, 3, "editor", [], {}, { type: "tabs", ...editor }, { type: "row" }, { type: "row", children: [] }, { type: "row", children: 4 }]) {
      const tree = read(file({ type: "row", children: [editor, node] }));
      expect(spacesOf(tree)[1].unknown, JSON.stringify(node)).toBe(true);
      sound(tree);
    }
  });

  it("copes with shares, kept sizes and docks that make no sense", () => {
    const hostile = [
      file({ type: "row", weights: [1e308, 1e308], children: [editor, editor] }),
      file({ type: "row", weights: [0, -4], children: [editor, editor] }),
      file({ type: "row", weights: "wide", children: [editor, editor] }),
      file({ type: "row", weights: [1], children: [editor, editor, editor] }),
      file({ type: "row", children: [editor] }),
      file({ ...editor, keep: { width: 1e12, height: -1 } }),
      file({ type: "row", children: [{ ...editor, keep: { width: 10_000 } }, { ...editor, keep: { width: 10_000 } }] }),
      file(editor, { docks: { left: { tabs: [], size: 0.9 }, right: { tabs: [], size: 0.9 } } }),
      file(editor, { docks: { left: 4, right: { tabs: "x" }, top: editor } }),
      file(editor, { docks: [] }),
    ];
    for (const raw of hostile) {
      const tree = read(raw);
      expect(() => applyArrange(raw as never, arrangeEdit(tree, W, H).edit), JSON.stringify(raw)).not.toThrow();
    }
  });

  it("leaves out floating entries it cannot use", () => {
    const good = { tabs: [], x: 0, y: 0, width: 40, height: 16 };
    const bad = [
      null, 4, "piece", [], {}, { ...good, x: -1 }, { ...good, x: 0.5 }, { ...good, width: 39 }, { ...good, height: 1e9 },
      { ...good, anchor: "middle" }, { ...good, locked: "yes" }, { ...good, group: 0 }, { ...good, group: null }, { ...good, tabs: {} },
    ];
    expect(readFloats({ floating: bad })).toEqual([]);
    expect(readFloats({ floating: [...bad, good] }).map((piece) => piece.from)).toEqual([["floating", bad.length]]);
  });
});

/** The same run of numbers every time, so a failure can be run again. */
const numbers = (seed: number) => () => {
  seed = (seed * 48_271) % 2_147_483_647;
  return seed / 2_147_483_647;
};

describe("edits in any order", () => {
  it("keeps the window covered and writes a file that reads back as drawn", () => {
    for (let seed = 1; seed <= 200; seed += 1) {
      const next = numbers(seed);
      const pick = <T,>(of: readonly T[]) => of[Math.floor(next() * of.length)];
      let raw: Record<string, unknown> = file(editor, { docks: { left: { tabs: [{ kind: "file_tree" }], size: 0.2 } } });
      let tree = read(raw);
      const done: string[] = [];
      for (let step = 0; step < 12; step += 1) {
        const at = pick(place(tree, W, H).spaces);
        const line = pick<{ split: Split } | undefined>(place(tree, W, H).lines);
        const dir = pick(["row", "column"] as const);
        const size = dir === "row" ? at.w : at.h;
        const edits: Array<[string, () => Tree]> = [
          ["divide", () => size >= 3 * LEAST ? divide(tree, at.space.id, dir, pick([2, 3]), size) : tree],
          ["cut", () => size >= 2 * LEAST ? cut(tree, at.space.id, dir, LEAST + next() * (size - 2 * LEAST), size) : tree],
          ["carve", () => carve(tree, at.space.id, at.w, at.h, { l: next() * at.w / 2, r: at.w / 2 + next() * at.w / 2, t: next() * at.h / 2, b: at.h / 2 + next() * at.h / 2 })?.tree ?? tree],
          ["remove", () => remove(tree, at.space.id)],
          ["slide", () => line ? slide(tree, line.split.id, next() * W * 2 - W / 2) : tree],
          ["join", () => line ? join(tree, line.split.id)?.tree ?? tree : tree],
          ["moveTo", () => moveTo(tree, at.space.id, next() < 0.5 ? null : pick(spacesOf(tree)).id, pick(["left", "right", "top", "bottom"] as const), W, H)],
          ["mirrored", () => mirrored(tree)],
          ["trade", () => trade(tree, at.space.id, pick(spacesOf(tree)).id)],
          ["keep", () => toggleKeep(tree, at.space.id, pick(["width", "height"] as const), size)],
        ];
        const [name, run] = pick(edits);
        done.push(name);
        const changed = run();
        if (changed === tree) continue;
        tree = keepAsDrawn(changed, W, H);
        const why = `seed ${seed}: ${done.join(", ")}`;
        sound(tree);
        const { edit } = arrangeEdit(tree, W, H);
        raw = applyArrange(raw, edit);
        const back = read(raw);
        const shape = (of: Tree) => place(of, W, H).spaces.map(({ x, y, w, h, space }) => ({ x, y, w, h, kinds: space.items.map((item) => item.panel.kind) }));
        const [drawn, written] = [shape(tree), shape(back)];
        expect(written.map((part) => part.kinds), why).toEqual(drawn.map((part) => part.kinds));
        written.forEach((part, index) => {
          for (const side of ["x", "y", "w", "h"] as const) expect(Math.abs(part[side] - drawn[index][side]), why).toBeLessThanOrEqual(2);
        });
        // Every part of the tree now has its place in the file.
        tree = back;
      }
      expect(isSplit(tree) || spacesOf(tree).length === 1).toBe(true);
    }
  });
});
