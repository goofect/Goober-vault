import { describe, expect, it } from "vitest";
import { newFloat, newItem, rectOf, type Float } from "./arrangeTree";
import { align, copies, flagged, group, heldStill, reorder, spaceOut, ungroup, unitOf, unitsOf } from "./groups";

const size = { w: 1000, h: 800 };
const piece = (left: number, top: number, width = 100, height = 50): Float =>
  newFloat([newItem({ kind: "heading", text: "Alpha", id: "one" })], { x: left, y: top, width, height, anchor: "top-left", bare: false });
const at = (floats: readonly Float[]) => floats.map(({ place }) => {
  const { left, top } = rectOf(place, size.w, size.h);
  return [left, top];
});
const all = (floats: readonly Float[]) => new Set(floats.map(({ id }) => id));

describe("groups and picked pieces", () => {
  it("lines up several with each other, and one alone with the window", () => {
    const floats = [piece(10, 10), piece(200, 100, 300)];
    expect(at(align(floats, all(floats), size, "left"))).toEqual([[10, 10], [10, 100]]);
    expect(at(align(floats, all(floats), size, "bottom"))).toEqual([[10, 100], [200, 100]]);
    expect(at(align(floats, new Set([floats[0].id]), size, "centre"))[0]).toEqual([450, 10]);
    expect(at(align(floats, new Set([floats[0].id]), size, "middle"))[0]).toEqual([10, 375]);
  });

  it("puts equal gaps between three", () => {
    const floats = [piece(0, 0), piece(110, 0), piece(400, 0)];
    expect(at(spaceOut(floats, all(floats), size, "across"))).toEqual([[0, 0], [200, 0], [400, 0]]);
    expect(spaceOut(floats, new Set([floats[0].id, floats[1].id]), size, "across")).toEqual(floats);
  });

  it("treats a group as one thing, and drops a group of one", () => {
    const floats = [piece(10, 10), piece(20, 100), piece(500, 10)];
    const grouped = group(floats, new Set([floats[0].id, floats[1].id]));
    expect(grouped.map(({ place }) => place.group)).toEqual([1, 1, undefined]);
    expect(unitOf(grouped, floats[1].id)).toEqual([floats[0].id, floats[1].id]);
    expect(unitsOf(grouped, all(grouped))).toHaveLength(2);
    // The two of the group keep their places to each other.
    expect(at(align(grouped, all(grouped), size, "right"))).toEqual([[490, 10], [500, 100], [500, 10]]);
    expect(ungroup(grouped, new Set([floats[0].id])).map(({ place }) => place.group)).toEqual([undefined, undefined, undefined]);
  });

  it("changes which piece lies on which", () => {
    const floats = [piece(0, 0), piece(1, 1), piece(2, 2)];
    const [a, b, c] = floats.map(({ id }) => id);
    const order = (next: readonly Float[]) => next.map(({ id }) => id);
    expect(order(reorder(floats, new Set([a]), "front"))).toEqual([b, c, a]);
    expect(order(reorder(floats, new Set([c]), "back"))).toEqual([c, a, b]);
    expect(order(reorder(floats, new Set([a]), "forward"))).toEqual([b, a, c]);
    expect(order(reorder(floats, new Set([c]), "backward"))).toEqual([a, c, b]);
    expect(order(reorder(floats, new Set([a, b]), "forward"))).toEqual([c, a, b]);
  });

  it("copies pieces a little aside, with their look, in a group of their own", () => {
    const floats = group([{ ...piece(10, 10), look: "loud" }, piece(200, 10)], new Set());
    const grouped = group(floats, all(floats));
    const [one, two] = copies(grouped, grouped, size);
    expect(at([one, two])).toEqual([[26, 26], [216, 26]]);
    expect([one.look, two.look, one.from]).toEqual(["loud", undefined, undefined]);
    expect([one.place.group, two.place.group]).toEqual([2, 2]);
    expect(one.items[0].panel).toEqual({ kind: "heading", text: "Alpha" });
    expect(one.items[0].uid).not.toBe(grouped[0].items[0].uid);
  });

  it("holds a whole group still when one of it is locked, and copies come unlocked and shown", () => {
    const floats = group([piece(10, 10), piece(200, 100), piece(400, 10)], new Set());
    const joined = group(floats, new Set([floats[0].id, floats[1].id]));
    const locked = flagged(joined, new Set([joined[0].id]), "locked", true);
    expect([...heldStill(locked)]).toEqual([joined[0].id, joined[1].id]);
    const hidden = flagged(locked, new Set([joined[0].id]), "hidden", true);
    expect(copies(hidden, [hidden[0]], size)[0].place).not.toHaveProperty("locked");
    expect(copies(hidden, [hidden[0]], size)[0].place).not.toHaveProperty("hidden");
    expect(flagged(hidden, new Set([joined[0].id]), "hidden", false)[0].place).not.toHaveProperty("hidden");
  });
});
