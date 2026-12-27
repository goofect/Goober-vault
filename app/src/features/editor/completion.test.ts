// @vitest-environment node
import { CompletionContext } from "@codemirror/autocomplete";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorState, type TransactionSpec } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import type { EditorView } from "@codemirror/view";
import { obsidianMarkdown } from "./markdownSyntax";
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
  const initial = EditorState.create({ doc: text });
  const position = initial.doc.length;
  const state = initial.update({ selection: { anchor: position } }).state;
  return new CompletionContext(state, position, explicit);
}

describe("New concept", () => {
  const offering = (open: (name: string, done: (inner: string) => void) => void): Suggestions => ({
    ...index,
    newConcept: async () => open,
  });

  it("is listed after every match, and inserts the link the dialog gives", async () => {
    let asked: { name: string; done: (inner: string) => void } | undefined;
    const context = at("See [[Free Will");
    const r = (await linkSource(offering((name, done) => { asked = { name, done }; }))(context))!;
    expect(r.options.map((o) => o.label).slice(-2)).toEqual(["Road alias", "New concept \u201cFree Will\u201d"]);

    let doc = context.state.doc.toString();
    const view = {
      state: { sliceDoc: (from: number, to: number) => doc.slice(from, to) },
      dispatch: (spec: { changes: { from: number; to: number; insert: string } }) => {
        doc = doc.slice(0, spec.changes.from) + spec.changes.insert + doc.slice(spec.changes.to);
      },
      focus: () => {},
    } as unknown as EditorView;
    const option = r.options.at(-1)!;
    (option.apply as (v: EditorView, c: unknown, f: number, t: number) => void)(view, option, 6, context.pos);
    // Nothing is written until the dialog answers.
    expect(doc).toBe("See [[Free Will");
    expect(asked!.name).toBe("Free Will");
    asked!.done("topics:free-will|Free Will");
    expect(doc).toBe("See [[topics:free-will|Free Will]]");
  });

  it("is not offered for an embed, for nothing typed, or where concepts are not taken", async () => {
    const labels = async (source: Suggestions, text: string) =>
      (await linkSource(source)(at(text)))!.options.map((o) => o.label);
    const source = offering(() => {});
    for (const text of ["See ![[Free", "See [[", "See [[  "]) {
      expect((await labels(source, text)).join()).not.toContain("New concept");
    }
    expect((await labels({ ...index, newConcept: async () => null }, "See [[Free")).join()).not.toContain("New concept");
  });
});

describe("suggestions", () => {
  it("writes the bar of a link as \\| inside a table cell, and plainly outside one", async () => {
    const insertedBy = async (text: string, cursor: number, source: Suggestions, label: string) => {
      const state = EditorState.create({
        doc: text,
        selection: { anchor: cursor },
        extensions: markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
      });
      const context = new CompletionContext(state, cursor, false);
      const result = (await linkSource(source)(context))!;
      let next = state;
      const view = {
        get state() { return next; },
        dispatch: (spec: TransactionSpec) => { next = next.update(spec).state; },
        focus: () => {},
      } as unknown as EditorView;
      const option = result.options.find((each) => each.label === label)!;
      if (typeof option.apply === "string") view.dispatch({ changes: { from: result.from, to: cursor, insert: option.apply } });
      else option.apply!(view, option, result.from, cursor);
      return next.doc.toString();
    };
    const table = "| A | B |\n| - | - |\n| x | y [[Ro |\n\nzz\n";
    const inCell = table.indexOf("[[Ro") + 4;

    expect(await insertedBy(table, inCell, index, "Road alias"))
      .toBe("| A | B |\n| - | - |\n| x | y [[Road\\|Road alias]] |\n\nzz\n");
    expect(await insertedBy("See [[Ro", 8, index, "Road alias")).toBe("See [[Road|Road alias]]");

    const concepts: Suggestions = {
      ...index,
      notes: async () => [{ path: "", title: "Free Will", alias: null, concept: "topics:free-will" }],
      newConcept: async () => (_name, done) => done("topics:new|New"),
    };
    expect(await insertedBy(table, inCell, concepts, "Free Will")).toContain("[[topics:free-will\\|Free Will]]");
    expect(await insertedBy(table, inCell, concepts, "New concept \u201cRo\u201d")).toContain("[[topics:new\\|New]]");

    const piped: Suggestions = { ...index, anchors: async () => ({ headings: [{ text: "A | B" }], blocks: [] }) };
    const headingTable = table.replace("[[Ro", "[[Fixture#");
    expect(await insertedBy(headingTable, headingTable.indexOf("#") + 1, piped, "A | B")).toContain("[[Fixture#A \\| B]]");
  });

  it("offers notes after [[, by path when a name is shared, with aliases", async () => {
    const r = (await linkSource(index)(at("See [[fix")))!;
    expect(r.from).toBe(6);
    expect(r.options.map((o) => [o.label, o.detail])).toEqual([
      ["Fixture", undefined],
      ["Fixture", "Old"],
      ["Road alias", "Road"],
    ]);
  });

  it("offers declared concepts by their scheme:id, labelled with the scheme, and leaves note names alone", async () => {
    const source: Suggestions = {
      ...index,
      notes: async () => [
        { path: "Fixture.md", title: "Fixture", alias: null },
        { path: "", title: "Fixture", alias: null, label: "Alpha: algebra", concept: "alpha:k1" },
        { path: "", title: "Field", alias: "Corps", label: "Alpha", concept: "alpha:k2" },
      ],
    };
    const r = (await linkSource(source)(at("See [[fix")))!;
    expect(r.options.map((o) => [o.label, o.detail])).toEqual([
      ["Fixture", undefined],
      ["Fixture", "Alpha: algebra"],
      ["Corps", "Alpha"],
    ]);
    const applied: string[] = [];
    const view = { dispatch: (spec: { changes: { insert: string } }) => applied.push(spec.changes.insert) } as unknown as EditorView;
    for (const option of r.options) (option.apply as (v: EditorView, c: unknown, f: number, t: number) => void)(view, option, 6, 9);
    expect(applied).toEqual(["Fixture]]", "alpha:k1|Fixture]]", "alpha:k2|Corps]]"]);
  });

  it("shows a suggestion's badge before its folder, and nothing extra without one", async () => {
    const source: Suggestions = {
      ...index,
      notes: async () => [
        { path: "old/Item.md", title: "Item", alias: null, badge: "merged \u2192 Entry" },
        { path: "Entry.md", title: "Entry", alias: null, badge: null },
      ],
    };
    const r = (await linkSource(source)(at("See [[i")))!;
    expect(r.options.map((o) => [o.label, o.detail])).toEqual([
      ["Item", "merged \u2192 Entry \u00b7 old"],
      ["Entry", undefined],
    ]);
  });

  it("uses the active link field for ranking and leaves prose unranked", async () => {
    const calls: [string, string | undefined][] = [];
    const source: Suggestions = {
      ...index,
      notes: async (query, field?) => {
        calls.push([query, field]);
        return [];
      },
    };

    await linkSource(source)(at("---\nowner: \"[[Al"));
    expect(calls).toEqual([["Al", "owner"]]);

    calls.length = 0;
    await linkSource(source)(at('---\nowner:\n  - "[[Al'));
    expect(calls).toEqual([["Al", "owner"]]);

    calls.length = 0;
    await linkSource(source)(at("owner:: [[Al"));
    expect(calls).toEqual([["Al", "owner"]]);

    calls.length = 0;
    await linkSource(source)(at("A paragraph [[Al"));
    expect(calls).toEqual([["Al", undefined]]);
  });

  it("uses the key from an unclosed inline field span containing a wiki link", async () => {
    const calls: [string, string | undefined][] = [];
    const source: Suggestions = {
      ...index,
      notes: async (query, field?) => {
        calls.push([query, field]);
        return [];
      },
    };

    await linkSource(source)(at("text [owner:: [[Al"));
    await linkSource(source)(at("text [owner:: [[Target]] then [[Al"));
    await linkSource(source)(at("text (owner:: [[Al"));
    await linkSource(source)(at("text [group:: (owner:: [[Al"));
    expect(calls).toEqual([
      ["Al", "owner"],
      ["Al", "owner"],
      ["Al", "owner"],
      ["Al", "owner"],
    ]);
  });

  it("treats prose after a closed inline field span as unranked", async () => {
    const calls: [string, string | undefined][] = [];
    const source: Suggestions = {
      ...index,
      notes: async (query, field?) => {
        calls.push([query, field]);
        return [];
      },
    };

    await linkSource(source)(at("[owner:: x] then prose [[Al"));
    expect(calls).toEqual([["Al", undefined]]);
  });

  it("keeps line properties working with and without a list marker", async () => {
    const calls: [string, string | undefined][] = [];
    const source: Suggestions = {
      ...index,
      notes: async (query, field?) => {
        calls.push([query, field]);
        return [];
      },
    };

    await linkSource(source)(at("owner:: [[Al"));
    await linkSource(source)(at("- owner:: [[Al"));
    expect(calls).toEqual([["Al", "owner"], ["Al", "owner"]]);
  });

  it("keeps field ranking for links in multiline YAML sequence values", async () => {
    const calls: [string, string | undefined][] = [];
    const source: Suggestions = {
      ...index,
      notes: async (query, field?) => {
        calls.push([query, field]);
        return [];
      },
    };

    await linkSource(source)(at('---\nowner:\n  - "[[Al:pha'));
    expect(calls).toEqual([["Al:pha", "owner"]]);
  });

  it("keeps empty and Unicode queries attached to BOM/CRLF frontmatter fields", async () => {
    const calls: [string, string | undefined][] = [];
    const source: Suggestions = {
      ...index,
      notes: async (query, field?) => {
        calls.push([query, field]);
        return [];
      },
    };

    await linkSource(source)(at("\uFEFF---\r\nowner: [["));
    expect(calls).toEqual([["", "owner"]]);

    calls.length = 0;
    await linkSource(source)(at("\uFEFF---\r\nowner: \"[[東京"));
    expect(calls).toEqual([["東京", "owner"]]);
  });

  it("discards an older completion when a newer request resolves first", async () => {
    type Results = Awaited<ReturnType<Suggestions["notes"]>>;
    const pending = new Map<string, (results: Results) => void>();
    const source: Suggestions = {
      ...index,
      notes: (query) => new Promise((resolve) => pending.set(query, resolve)),
    };

    const older = at("owner: [[Al");
    let olderAborted = false;
    Object.defineProperty(older, "aborted", { get: () => olderAborted });
    const olderResult = linkSource(source)(older);
    const newerResult = linkSource(source)(at("owner: [[Alp"));

    olderAborted = true;
    pending.get("Alp")!([{ path: "Alpha.md", title: "Alpha", alias: null }]);
    expect((await newerResult)?.options.map((option) => option.label)).toEqual(["Alpha"]);

    pending.get("Al")!([{ path: "Alpine.md", title: "Alpine", alias: null }]);
    expect(await olderResult).toBeNull();
  });

  it("uses a collision label while keeping alias insertion intact", async () => {
    const candidate = {
      path: "topic/Alpha.md",
      title: "Alpha",
      alias: "Shared name",
      label: "Alpha — group: local",
    };
    const context = at("[[Shared");
    const result = (await linkSource({ ...index, notes: async () => [candidate] })(context))!;

    expect(result.options[0]?.label).toBe("Alpha — group: local");
    const fakeView = {
      state: context.state,
      dispatch(spec: Parameters<EditorState["update"]>[0]) {
        fakeView.state = fakeView.state.update(spec).state;
      },
    };
    const view = fakeView as unknown as EditorView;
    const apply = result.options[0]!.apply as (view: EditorView, completion: never, from: number, to: number) => void;
    apply(view, undefined as never, result.from, context.pos);
    expect(view.state.doc.toString()).toBe("[[Alpha|Shared name]]");
  });

  it("offers headings after #, block IDs after #^", async () => {
    const h = (await linkSource(index)(at("[[Fixture#se")))!;
    expect(h.options.map((o) => o.apply)).toEqual(["Section]]"]);
    const b = (await linkSource(index)(at("[[Fixture#^")))!;
    expect(b.options.map((o) => o.label)).toEqual(["^b1"]);
    expect(await linkSource(index)(at("[[Unknown#"))).toBeNull();
  });

  it("creates a portable anchor before inserting a link to an unanchored block", async () => {
    const makePortable = async () => ({ anchor: "portable", sourceAfter: "![[]]" });
    const source: Suggestions = {
      ...index,
      anchors: async () => ({
        path: "Target.md",
        headings: [],
        blocks: [{ id: "", blockId: "block-1", line: 3, portable: false }],
      }),
      makePortable,
    };
    const context = at("![[Target#^");
    const result = (await linkSource(source)(context))!;
    expect(result.options[0]?.label).toBe("Block at line 3");
    const state = context.state;
    const fakeView = {
      state,
      dispatch(spec: Parameters<EditorState["update"]>[0]) { fakeView.state = fakeView.state.update(spec).state; },
    };
    const view = fakeView as unknown as EditorView;
    const apply = result.options[0]!.apply as (view: EditorView, completion: never, from: number, to: number) => void;
    apply(view, undefined as never, result.from, context.pos);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(view.state.doc.toString()).toBe("![[Target#^portable]]");
  });

  it("offers tags after # once a letter is typed, not inside words", async () => {
    expect((await tagSource(index)(at("A #fi")))!.options.map((o) => o.label)).toEqual(["fixture_tag"]);
    expect(await tagSource(index)(at("A #"))).toBeNull();
    expect(await tagSource(index)(at("C#pr"))).toBeNull();
  });
});
