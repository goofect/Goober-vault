// @vitest-environment node
import { CompletionContext } from "@codemirror/autocomplete";
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { linkSource, type Suggestions, tagSource } from "./completion";

const index: Suggestions = {
  notes: async () => [
    { path: "Plan.md", title: "Plan", alias: null },
    { path: "Old/Plan.md", title: "Plan", alias: null },
    { path: "Road.md", title: "Road", alias: "Roadmap" },
  ],
  anchors: async (note) => (note === "Plan" ? { headings: [{ text: "Goals" }], blocks: [{ id: "b1" }] } : null),
  tags: async () => [{ name: "project", notes: 3 }],
};

function at(text: string, explicit = false) {
  const state = EditorState.create({ doc: text });
  return new CompletionContext(state, text.length, explicit);
}

describe("suggestions", () => {
  it("offers notes after [[, by path when a name is shared, with aliases", async () => {
    const r = (await linkSource(index)(at("See [[pl")))!;
    expect(r.from).toBe(6);
    expect(r.options.map((o) => [o.label, o.detail])).toEqual([
      ["Plan", undefined],
      ["Plan", "Old"],
      ["Roadmap", "Road"],
    ]);
  });

  it("offers headings after #, block IDs after #^", async () => {
    const h = (await linkSource(index)(at("[[Plan#go")))!;
    expect(h.options.map((o) => o.apply)).toEqual(["Goals]]"]);
    const b = (await linkSource(index)(at("[[Plan#^")))!;
    expect(b.options.map((o) => o.label)).toEqual(["^b1"]);
    expect(await linkSource(index)(at("[[Nope#"))).toBeNull();
  });

  it("offers tags after # once a letter is typed, not inside words", async () => {
    expect((await tagSource(index)(at("A #pr")))!.options.map((o) => o.label)).toEqual(["project"]);
    expect(await tagSource(index)(at("A #"))).toBeNull();
    expect(await tagSource(index)(at("C#pr"))).toBeNull();
  });
});
