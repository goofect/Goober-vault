import { describe, expect, it } from "vitest";
import { resolveMerge, threeWayMerge, type MergeChoice } from "./threeWay";

describe("three way comparison", () => {
  it("combines edits to separate lines without asking for a choice", () => {
    const plan = threeWayMerge("one\ntwo\nthree\n", "ONE\ntwo\nthree\n", "one\ntwo\nTHREE\n");
    expect(plan.conflicts).toHaveLength(0);
    expect(resolveMerge(plan, {})).toBe("ONE\ntwo\nTHREE\n");
  });

  it("asks for an explicit per-hunk choice and leaves the base untouched", () => {
    const plan = threeWayMerge("one\ntwo\nthree\n", "one\nDRAFT\nthree\n", "one\nDISK\nthree\n");
    expect(plan.conflicts).toHaveLength(1);
    expect(plan.conflicts[0]).toMatchObject({ base: "two\n", draft: "DRAFT\n", disk: "DISK\n" });
    expect(resolveMerge(plan, {})).toBeNull();
    expect(resolveMerge(plan, { 0: "draft" })).toBe("one\nDRAFT\nthree\n");
    expect(resolveMerge(plan, { 0: "disk" })).toBe("one\nDISK\nthree\n");
  });

  it("keeps multiple independent conflict hunks separate", () => {
    const plan = threeWayMerge(
      "a\nb\nc\nd\ne\n",
      "a\nB1\nc\nD1\ne\n",
      "a\nB2\nc\nD2\ne\n",
    );
    expect(plan.conflicts).toHaveLength(2);
    const choices: Record<number, MergeChoice> = { 0: "draft", 1: "disk" };
    expect(resolveMerge(plan, choices)).toBe("a\nB1\nc\nD2\ne\n");
  });

  it("recognizes identical overlapping edits and handles Unicode and final newlines", () => {
    const same = threeWayMerge("a\n", "😀\n", "😀\n");
    expect(same.conflicts).toHaveLength(0);
    expect(resolveMerge(same, {})).toBe("😀\n");

    const finalLine = threeWayMerge("a\nlast", "a\nnew", "a\nlast!");
    expect(finalLine.conflicts).toHaveLength(1);
    expect(resolveMerge(finalLine, { 0: "disk" })).toBe("a\nlast!");
  });

  it("treats a large changed span as one safe hunk", () => {
    const base = Array.from({ length: 1_100 }, (_, i) => `line ${i}\n`).join("");
    const draft = base.replace("line 100\n", "draft\n").replace("line 900\n", "draft end\n");
    const disk = base.replace("line 100\n", "disk\n").replace("line 900\n", "disk end\n");
    const plan = threeWayMerge(base, draft, disk);
    expect(plan.conflicts.length).toBeGreaterThanOrEqual(1);
    expect(resolveMerge(plan, Object.fromEntries(plan.conflicts.map(({ index }) => [index, "draft"]))))
      .toBe(draft);
  });
});
