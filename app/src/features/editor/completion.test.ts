// @vitest-environment node
import { CompletionContext } from "@codemirror/autocomplete";
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { linkSource, type Suggestions, tagSource } from "./completion";

const index: Suggestions = {
  notes: async () => [
    { path: "Fixture.md", title: "Fixture", alias: null },
    { path: "Old/Fixture.md", title: "Fixture", alias: null },
    { path: "Road.md", title: "Road", alias: "Road alias" },
  ],
  anchors: async (note) => (note === "Fixture" ? { headings: [{ text: "Section" }], blocks: [{ id: "b1" }] } : null),
  tags: async () => [{ name: "fixture_tag", notes: 3 }],
};

function at(text: string, explicit = false) {
  const state = EditorState.create({ doc: text });
  return new CompletionContext(state, text.length, explicit);
}

describe("suggestions", () => {
  it("offers notes after [[, by path when a name is shared, with aliases", async () => {
    const r = (await linkSource(index)(at("See [[fix")))!;
    expect(r.from).toBe(6);
    expect(r.options.map((o) => [o.label, o.detail])).toEqual([
      ["Fixture", undefined],
      ["Fixture", "Old"],
      ["Road alias", "Road"],
    ]);
  });

  it("offers headings after #, block IDs after #^", async () => {
    const h = (await linkSource(index)(at("[[Fixture#se")))!;
    expect(h.options.map((o) => o.apply)).toEqual(["Section]]"]);
    const b = (await linkSource(index)(at("[[Fixture#^")))!;
    expect(b.options.map((o) => o.label)).toEqual(["^b1"]);
    expect(await linkSource(index)(at("[[Unknown#"))).toBeNull();
  });

  it("offers tags after # once a letter is typed, not inside words", async () => {
    expect((await tagSource(index)(at("A #fi")))!.options.map((o) => o.label)).toEqual(["fixture_tag"]);
    expect(await tagSource(index)(at("A #"))).toBeNull();
    expect(await tagSource(index)(at("C#pr"))).toBeNull();
  });
});
