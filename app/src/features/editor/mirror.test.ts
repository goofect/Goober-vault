// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { LiveParse } from "../../host/types";
import type { EmbedContent } from "./livePreview";
import { mapSliceEdits, resolveMirrorRange } from "./mirror";

describe("live mirror binding", () => {
  it("maps edits before, inside, and after a slice in UTF-16 coordinates", () => {
    const from = 8;
    const to = 18;
    const sourceLength = 30;

    const before = mapSliceEdits(from, to, sourceLength, [{ from: 2, to: 2, insert: "wide " }]);
    expect([before.from, before.to]).toEqual([13, 23]);
    expect(before.local).toEqual([]);
    expect(before.requiresResolve).toBe(false);

    const inside = mapSliceEdits(from, to, sourceLength, [{ from: 10, to: 12, insert: "🙂" }]);
    expect(inside.local).toEqual([{ from: 2, to: 4, insert: "🙂" }]);
    expect([inside.from, inside.to]).toEqual([from, to]);
    expect(inside.requiresResolve).toBe(false);

    const after = mapSliceEdits(from, to, sourceLength, [{ from: 25, to: 25, insert: "tail" }]);
    expect([after.from, after.to]).toEqual([from, to]);
    expect(after.local).toEqual([]);
    expect(after.requiresResolve).toBe(false);

    const boundary = mapSliceEdits(from, to, sourceLength, [{ from, to: from + 1, insert: "" }]);
    expect(boundary.requiresResolve).toBe(true);
  });

  it("maps a multi-line Unicode edit inside the slice and leaves later text outside", () => {
    const mapped = mapSliceEdits(10, 30, 40, [
      { from: 14, to: 16, insert: "🙂\nnext" },
      { from: 35, to: 35, insert: "tail" },
    ]);

    expect(mapped.local).toEqual([{ from: 4, to: 6, insert: "🙂\nnext" }]);
    expect([mapped.from, mapped.to]).toEqual([10, 35]);
    expect(mapped.requiresResolve).toBe(false);
  });

  it("re-resolves moved anchors and heading sections from the latest LiveParse", () => {
    const content: EmbedContent = {
      path: "Target.md",
      html: "",
      line: 2,
      blockId: "block-1",
      ordinal: 3,
      anchor: "stable",
      headingPath: null,
    };
    const parse: LiveParse = {
      revision: 4,
      pages: [], view_blocks: [],
      blocks: [{
        ordinal: 3,
        kind: "paragraph",
        parent: null,
        from: 22,
        to: 38,
        anchor: "stable",
        heading_path: null,
        heading_level: null,
        section_to: null,
        task_status: null,
      }],
    };
    expect(resolveMirrorRange(content, parse, "before\n\nmoved ^stable\n")).toEqual({ from: 22, to: 38 });
    expect(resolveMirrorRange(content, { revision: 5, blocks: [], pages: [], view_blocks: [] }, "before\n")).toBeNull();

    const heading = resolveMirrorRange({
      ...content,
      ordinal: 1,
      anchor: null,
      headingPath: "Alpha#Entry",
    }, {
      revision: 6,
      pages: [], view_blocks: [],
      blocks: [{
        ordinal: 1,
        kind: "heading",
        parent: null,
        from: 9,
        to: 16,
        anchor: null,
        heading_path: "Alpha#Entry",
        heading_level: 2,
        section_to: 40,
        task_status: null,
      }],
    }, "text");
    expect(heading).toEqual({ from: 9, to: 40 });
  });

  it("uses a canonical heading identity before its stale heading path", () => {
    const range = resolveMirrorRange({
      path: "Target.md",
      html: "",
      line: 2,
      blockId: "heading-canonical",
      ordinal: 4,
      anchor: null,
      headingPath: "Heading",
    }, {
      revision: 7,
      pages: [], view_blocks: [], blocks: [{
        ordinal: 4,
        kind: "heading",
        parent: null,
        from: 12,
        to: 21,
        anchor: null,
        heading_path: "Renamed",
        heading_level: 2,
        section_to: 48,
        task_status: null,
      }],
    }, "text");

    expect(range).toEqual({ from: 12, to: 48 });
  });

  it("falls back to an authored anchor when a restored draft has no live ordinal", () => {
    const content: EmbedContent = {
      path: "Target.md",
      html: "",
      line: 2,
      blockId: "block-canonical",
      ordinal: null,
      anchor: "authored-anchor",
      headingPath: null,
    };
    const parse: LiveParse = {
      revision: 8,
      pages: [], view_blocks: [], blocks: [{
        ordinal: 5,
        kind: "paragraph",
        parent: null,
        from: 8,
        to: 44,
        anchor: "authored-anchor",
        heading_path: null,
        heading_level: null,
        section_to: null,
        task_status: null,
      }],
    };

    expect(resolveMirrorRange(content, parse, "before\n\nRestored draft text ^authored-anchor\n"))
      .toEqual({ from: 8, to: 44 });
  });

  it("does not bind when an anchor or heading path matches more than one block", () => {
    const block = {
      ordinal: 1, kind: "heading", parent: null, from: 0, to: 4, anchor: "Twin",
      heading_path: "Alpha#Entry", heading_level: 2, section_to: 4, task_status: null,
    };
    const parse: LiveParse = { revision: 1, blocks: [block, { ...block, ordinal: 2, from: 5, to: 9, anchor: "twin", section_to: 9 }], pages: [], view_blocks: [] };
    const content = { path: "Target.md", html: "", line: null };
    expect(resolveMirrorRange({ ...content, anchor: "twin" }, parse, "text text")).toBeNull();
    expect(resolveMirrorRange({ ...content, headingPath: "alpha#entry" }, parse, "text text")).toBeNull();
  });
});
