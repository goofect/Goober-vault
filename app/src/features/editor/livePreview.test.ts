// @vitest-environment node
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorSelection, EditorState, Text } from "@codemirror/state";
import type { Decoration, DecorationSet } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import { blockDecorations, blockPreview } from "./blocks";
import { buildDecorations, changedLineSpans, focusEffect, focusedField, replaceRanges, type PreviewHooks, previewHooks, previewOf } from "./livePreview";
import { obsidianMarkdown } from "./markdownSyntax";
import { plainLinks, readFrontMatter } from "./properties";

let hooks: PreviewHooks = {};

/** A parsed state; with `cursor`, focused with the cursor there. */
function stateOf(doc: string, cursor?: number, lineSeparator?: string) {
  let state = EditorState.create({
    doc,
    extensions: [
      ...(lineSeparator ? [EditorState.lineSeparator.of(lineSeparator)] : []),
      markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
      previewHooks.of(hooks),
      focusedField,
      blockPreview(),
    ],
  });
  ensureSyntaxTree(state, doc.length, 5000);
  // A no-op transaction lets the block field see the finished parse.
  state = state.update({ effects: focusEffect(cursor !== undefined) }).state;
  if (cursor !== undefined) state = state.update({ selection: EditorSelection.cursor(cursor) }).state;
  return state;
}

function replacements(set: DecorationSet, to: number) {
  const out: { from: number; to: number; deco: Decoration }[] = [];
  set.between(0, to, (from, end, deco) => {
    const replaces = deco.spec.widget !== undefined || (from < end && !deco.spec.class && !deco.spec.attributes && !deco.spec.tagName);
    if (replaces) out.push({ from, to: end, deco });
  });
  return out;
}

/** The text a person sees with the cursor at `cursor` (none: editor not focused):
 *  hidden syntax removed, widgets as their `text`. */
function seen(doc: string, cursor?: number): string {
  const state = stateOf(doc, cursor);
  const inline = previewOf(state, cursor === undefined ? [] : [{ from: cursor, to: cursor }]);
  const all = [...replacements(blockDecorations(state), doc.length), ...replacements(inline, doc.length)].sort(
    (a, b) => a.from - b.from || b.to - a.to,
  );
  let out = "";
  let pos = 0;
  for (const r of all) {
    if (r.from < pos) continue;
    out += doc.slice(pos, r.from) + ((r.deco.spec.widget as { text?: string } | undefined)?.text ?? "");
    pos = r.to;
  }
  return out + doc.slice(pos);
}

function lineClasses(doc: string, line: number, cursor?: number): string {
  const state = stateOf(doc, cursor);
  const at = state.doc.line(line).from;
  const classes: string[] = [];
  for (const set of [previewOf(state, cursor === undefined ? [] : [{ from: cursor, to: cursor }]), blockDecorations(state)]) {
    set.between(at, at, (from, _to, deco) => {
      if (from === at && deco.spec.class && deco.point) classes.push(deco.spec.class);
    });
  }
  return classes.join(" ");
}

function markClasses(doc: string): string[] {
  const classes: string[] = [];
  previewOf(stateOf(doc), []).between(0, doc.length, (_f, _t, deco) => {
    const cls = deco.spec.class ?? deco.spec.attributes?.class;
    if (!deco.point && cls) classes.push(cls);
  });
  return classes;
}

describe("live preview", () => {
  it("maps earlier changed spans through later transactions with BOM, CRLF, and Unicode", () => {
    const source = "\uFEFF😀 first\r\n\r\n**entry**\r\n\r\nlast **text**";
    const state = stateOf(source, undefined, "\r\n");
    const target = state.doc.toString().indexOf("**entry**");
    const first = state.update({ changes: { from: target, to: target + 9, insert: "entry    " } });
    const prefix = `😀${"preface ".repeat(30)}\r\n\r\n`;
    const second = first.state.update({ changes: { from: 0, insert: prefix } });
    const finalTarget = state.toText(prefix).length + target;
    const spans = changedLineSpans([first, second]);

    expect(second.state.doc.toString()).toContain("\uFEFF");
    expect(second.state.lineBreak).toBe("\r\n");
    expect(spans.some(({ from, to }) => from <= finalTarget && to >= finalTarget + 5)).toBe(true);
  });

  it("handles empty input and an insertion at its only position", () => {
    const state = stateOf("");
    expect(previewOf(state, [])).toBeDefined();

    const transaction = state.update({ changes: { from: 0, insert: "😀" } });
    expect(changedLineSpans([transaction])).toContainEqual({ from: 0, to: 2 });
  });

  it("keeps far inline decorations when replacing only the mapped changed span", () => {
    const doc = ["**entry**", ...Array.from({ length: 80 }, (_, index) => `line ${index}`), "**group**"].join("\n\n");
    const state = stateOf(doc);
    const before = previewOf(state, []);
    const far = doc.lastIndexOf("**group**");
    let beforeFar: Decoration | undefined;
    before.between(far, far + 2, (from, _to, decoration) => {
      if (from === far) beforeFar = decoration;
    });
    expect(beforeFar).toBeDefined();

    const from = doc.indexOf("entry");
    const transaction = state.update({ changes: { from, to: from + 5, insert: "topic" } });
    const spans = changedLineSpans([transaction]);
    const after = replaceRanges(
      before.map(transaction.changes),
      buildDecorations(transaction.state, [], spans),
      spans,
      transaction.state.doc.length,
    );
    let afterFar: Decoration | undefined;
    after.between(far, far + 2, (at, _to, decoration) => {
      if (at === far) afterFar = decoration;
    });

    expect(afterFar).toBe(beforeFar);
  });

  it("marks the links that name no file, and only those", () => {
    hooks = { missingLinks: () => new Set(["Gamma", "Delta.md"]) };
    const classes = markClasses("[[Beta]] [[Gamma|g]] [[part:: Gamma]] [d](Delta.md) [e](Echo.md)").filter((cls) => cls.startsWith("cm-lp-link"));
    hooks = {};

    expect(classes).toEqual([
      "cm-lp-link",
      "cm-lp-link cm-lp-link-missing",
      "cm-lp-link cm-lp-link-missing",
      "cm-lp-link cm-lp-link-missing",
      "cm-lp-link",
    ]);
  });

  it("shows a heading's marks only while the cursor is in the heading", () => {
    expect(seen("# Title\ntext")).toBe("Title\ntext");
    expect(seen("# Title\ntext", 4)).toBe("# Title\ntext");
    expect(seen("# Title\ntext", 9)).toBe("Title\ntext");
    expect(lineClasses("## Sub", 1)).toContain("cm-lp-h2");
  });

  it("hides emphasis, strikethrough, highlight and inline code marks", () => {
    expect(seen("**bold**, *em*, ~~old~~, ==hi== and `code`")).toBe("bold, em, old, hi and code");
  });

  it("reveals markers on every line touched by a selection", () => {
    const doc = "**bold** and *em* and [[Note|alias]]";
    expect(seen(`${doc}\n\n**other**`, 4)).toBe(`${doc}\n\nother`);
    expect(seen(doc, 4)).toBe(doc);
    expect(seen(doc, 15)).toBe(doc);
    expect(seen(doc, 30)).toBe(doc);
    expect(lineClasses("## Sub", 1)).toBe(lineClasses("## Sub", 1, 2));
  });

  it("shows links by their text", () => {
    expect(seen("[[Save contract]] [[Notes app|the app]] [docs](Notes%20app.md#Index)")).toBe(
      "Save contract the app docs",
    );
    expect(seen("[docs](a.md)", 2)).toBe("[docs](a.md)");
  });

  it("draws tasks as checkboxes, bullets as dots, and keeps numbers", () => {
    expect(seen("- [ ] open\n- [x] done\n- plain")).toBe("☐ open\n☑ done\n•plain"); // the dot has its own width
    expect(seen("- [ ] open", 3)).toBe("- [ ] open");
    expect(seen("- [ ] open", 8)).toBe("- [ ] open");
    expect(seen("1. one\n2. two\n10. ten")).toBe("1. one\n2. two\n10. ten");
    expect(markClasses("1. one")).toContain("cm-lp-number");
  });

  it("indents list items so wrapped lines hang under the text", () => {
    expect(lineClasses("- a\n  - b", 2)).toContain("cm-lp-list");
    expect(markClasses("- a\n  - b")).toContain("cm-lp-indent");
  });

  /** The columns each line's text starts at, or null for a line that keeps no indent. */
  function indents(doc: string): (number | null)[] {
    const state = stateOf(doc);
    const found: (number | null)[] = Array.from({ length: state.doc.lines }, () => null);
    previewOf(state, []).between(0, doc.length, (from, _to, deco) => {
      if (!deco.point || !/\bcm-lp-(list|indented)\b/.test(deco.spec.class ?? "")) return;
      found[state.doc.lineAt(from).number - 1] = Number(/--lp-indent: (\d+)/.exec(deco.spec.attributes.style)![1]);
    });
    return found;
  }

  it("keeps the indent of a paragraph on its wrapped lines", () => {
    const doc = "Entry\n    *Alpha* is a long line\n\tand a tab\n \tand both\n\u00a0\u00a0no-break spaces\nflush";
    expect(indents(doc)).toEqual([null, 4, 4, 4, 2, null]);
    expect(lineClasses(doc, 2)).toContain("cm-lp-indented");
    expect(markClasses(doc).filter((cls) => cls === "cm-lp-indent")).toHaveLength(4);
    expect(lineClasses(doc, 2, 12)).toBe(lineClasses(doc, 2));
    expect(seen(doc)).toBe(doc.replaceAll("*", ""));
  });

  it("indents text under a list item, a task and a footnote like the list, and leaves other blocks alone", () => {
    expect(indents("1. one\n   more\n\n   next\n   - sub")).toEqual([0, 3, null, 3, 3]);
    // A bullet is drawn as wide as a number, so the text under it is one column further in.
    expect(indents("- [ ] open\n  more")).toEqual([0, 3]);
    expect(indents("- one\n  - two\n    more\n  lazy")).toEqual([0, 2, 5, 2]);
    expect(indents("A[^1]\n\n[^1]: Source\n  more")).toEqual([null, null, null, 2]);
    expect(indents("- > quoted\n  > more\n  lazy")).toEqual([0, null, null]);
    expect(indents("  # Title\n\n```\n  code\n```\n\n    code\n\n  | a |\n  | - |")).toEqual(Array(10).fill(null));
  });

  it("lines up roman numerals that are a few spaces out, and shows real nesting", () => {
    const outline = "2.x\n    i. **A**\n    text\n\n ii. **B**\n\n iii. **C**\n    text\n\n iv. **D**";
    expect(indents(outline)).toEqual([null, 4, 4, null, 4, null, 4, 4, null, 4]);
    expect(indents("  3.1) Entry\n   i. A\n ii. B")).toEqual([2, 3, 3]);
    expect(indents("i. A\n  i. sub\n  ii. sub\nii. B")).toEqual([null, 2, 2, null]);
    expect(indents("i. A\n  ii. deeper")).toEqual([null, 2]);
    expect(indents("Entry\n     i. A\nii. far out")).toEqual([null, 5, null]);
    expect(indents("  i. A\n# New\nii. B")).toEqual([2, null, null]);
    expect(indents("  I. A\nii. B\nmix. word")).toEqual([2, null, null]);
  });

  it("hides quote marks and turns a callout header into its title", () => {
    expect(seen("> quoted\n> more")).toBe("quoted\nmore");
    expect(seen("> [!note] Conflicts\n> body")).toBe("Conflicts\nbody");
    expect(seen("> [!warning]\n> body")).toBe("Warning\nbody");
    expect(lineClasses("> [!tip] T\n> b", 1)).toContain("cm-lp-callout-title");
  });

  it("marks tags, comments and footnotes", () => {
    expect(markClasses("A #fixture_tag/notes tag")).toContain("cm-lp-tag");
    expect(markClasses("Not a tag: #123 or a#b")).not.toContain("cm-lp-tag");
    expect(markClasses("Text %%hidden note%% more")).toContain("cm-lp-comment");
    expect(seen("An entry.[^1]\n\n[^1]: The source.")).toBe("An entry.1\n\n[^1]: The source.");
    expect(lineClasses("A[^1]\n\n[^1]: Source.", 3)).toContain("cm-lp-footnote-def");
    expect(markClasses("[^1]: see #ref")).toContain("cm-lp-tag");
  });

  it("marks block IDs only at the end of a block", () => {
    expect(markClasses("Para ^p1")).toContain("cm-lp-blockid");
    expect(markClasses("Line ^no\nmore")).not.toContain("cm-lp-blockid");
  });

  it("draws inline math, and leaves dollar amounts alone", () => {
    expect(seen("Area $\\pi r^2$ here")).toBe("Area ⟨\\pi r^2⟩ here");
    expect(seen("Area $\\pi r^2$ here", 8)).toBe("Area $\\pi r^2$ here");
    expect(seen("It cost $5 and $10.")).toBe("It cost $5 and $10.");
  });

  it("draws math blocks and tables, and shows their source when the cursor is in them", () => {
    expect(seen("Before\n\n$$\nE = mc^2\n$$\n\nAfter")).toBe("Before\n\n⟦math: E = mc^2⟧\n\nAfter");
    const table = "| a | b |\n| - | -: |\n| 1 | **2** |";
    expect(seen(`${table}\n\nAfter`)).toBe("⟦table⟧\n\nAfter");
    expect(seen(`${table}\n\nAfter`, 3)).toBe(`${table}\n\nAfter`);
  });

  it("draws embeds", () => {
    expect(seen("![[Save contract#Index]]")).toBe("⟦Save contract#Index⟧");
    expect(seen("![[diagram.png|300]]")).toBe("⟨image diagram.png⟩");
    expect(seen("A ![alt](pics/a%20b.png) b")).toBe("A ⟨image pics/a%20b.png⟩ b");
  });

  it("draws front matter as properties, and as YAML when edited", () => {
    const fm = "---\nfield_state: draft\ntags: [a, b]\n---\n# Note";
    expect(seen(fm)).toBe("⟦properties: field_state, tags⟧\nNote");
    expect(seen(fm, 0)).toBe("⟦properties: field_state, tags⟧\nNote");
    expect(seen(fm, 8)).toBe("---\nfield_state: draft\ntags: [a, b]\n---\nNote");
    expect(lineClasses(fm, 2, 8)).toContain("cm-lp-frontmatter");
  });

  it("draws inline HTML tags with their attributes, leaving block tags inline as written", () => {
    expect(seen("Press <kbd>Ctrl</kbd> and x<sup>2</sup>")).toBe("Press Ctrl and x2");
    expect(markClasses("<kbd>Ctrl</kbd>")).toContain("cm-lp-html cm-lp-html-kbd");
    expect(seen("Press <kbd>Ctrl</kbd>", 9)).toBe("Press <kbd>Ctrl</kbd>");
    expect(seen('<span style="color:red">red</span> and <div>x</div>')).toBe("red and <div>x</div>");
    expect(markClasses("a <!-- note --> b")).toContain("cm-lp-comment");
  });

  it("draws HTML blocks, and shows their source when the cursor is in them", () => {
    const doc = "Text\n\n<div>\n<b>Hi</b>\n</div>\n\nMore";
    expect(seen(doc)).toBe("Text\n\n⟦html⟧\n\nMore");
    expect(seen(doc, 10)).toBe(doc);
  });

  it("leaves code blocks and block ids as written", () => {
    expect(seen("```js\nconst a = **b**;\n```")).toBe("```js\nconst a = **b**;\n```");
    expect(seen("A rule. ^save-rule")).toBe("A rule. ^save-rule");
  });

  it("never changes the document", () => {
    const doc = "---\na: 1\n---\n# T\n- [ ] a\n> [!note]\n[[x|y]] **b** $x$\n---\n| a |\n| - |\n";
    const state = stateOf(doc);
    previewOf(state, []);
    expect(state.doc.toString()).toBe(doc);
  });
});

describe("properties", () => {
  const doc = Text.of([
    "---",
    "field_text: Sample note",
    "count: 3",
    "draft: true",
    "tags: [phase-0, editor]",
    "aliases:",
    "  - Notes",
    "  - \"App: main\"",
    "empty:",
    "nested:",
    "  a: 1",
    "---",
    "Body",
  ]);

  it("reads the YAML people write for properties", () => {
    const fm = readFrontMatter(doc)!;
    expect(fm.properties.map((p) => [p.key, p.kind])).toEqual([
      ["field_text", "text"],
      ["count", "number"],
      ["draft", "bool"],
      ["tags", "list"],
      ["aliases", "list"],
      ["empty", "empty"],
      ["nested", "complex"],
    ]);
    expect(fm.properties[3].items).toEqual(["phase-0", "editor"]);
    expect(fm.properties[4].items).toEqual(["Notes", "App: main"]);
  });

  it("says a link the way a person would", () => {
    expect(plainLinks("[[Group/Alpha]], [[Bravo|the other]] and [[Entry#part]]")).toBe("Alpha, the other and Entry#part");
    expect(plainLinks("[one] [[two")).toBe("[one] [[two");
  });

  it("is not front matter without a closing line", () => {
    expect(readFrontMatter(Text.of(["---", "a: 1", "text"]))).toBeNull();
  });
});
