// The links and tags the editor draws, against spec/obsidian-syntax.json. syntaxFacts.test.ts
// checks the editor's parser; this checks the production decorations built on it, and where
// a click on each drawn link goes.

import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { type Decoration, type DecorationSet, EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import spec from "../../../../spec/obsidian-syntax.json";
import { blockDecorations, blockPreview } from "./blocks";
import { linkSpanAt } from "./linkTarget";
import { focusedField, previewHooks, previewOf } from "./livePreview";
import { obsidianMarkdown } from "./markdownSyntax";

/** `target` is null for text drawn as a link that a click cannot follow. */
type Link = [kind: string, target: string | null];

interface Drawn {
  links: Link[];
  tags: string[];
}

/** A URL with a scheme. The editor draws these as links; the spec lists only local ones. */
const EXTERNAL = /^[a-z][a-z\d+.-]*:/i;

/** What the unfocused editor draws as a link or a tag, in source order. */
function drawn(doc: string): Drawn {
  let state = EditorState.create({
    doc,
    extensions: [
      markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
      previewHooks.of({}),
      focusedField,
      blockPreview(),
    ],
  });
  ensureSyntaxTree(state, doc.length, 5000);
  // A no-op transaction lets the block field see the finished parse.
  state = state.update({}).state;
  const view = new EditorView({ state });

  const links: { at: number; link: Link }[] = [];
  const tags: { at: number; tag: string }[] = [];
  const addLink = (at: number, kind: string, target: string | null) => {
    if (target !== null && (EXTERNAL.test(target) || (kind === "markdown" && target.startsWith("#")))) return;
    links.push({ at, link: [kind, target] });
  };

  const read = (set: DecorationSet, visit: (from: number, to: number, deco: Decoration) => void) =>
    set.between(0, doc.length, (from, to, deco) => visit(from, to, deco));

  read(previewOf(state), (from, to, deco) => {
    // `![[…]]` and `![…](…)` are replaced by a widget that holds the target.
    const target = (deco.spec.widget as { target?: string } | undefined)?.target;
    if (target !== undefined) addLink(from, "embed", target);
    const classes: string[] = (deco.spec.class ?? "").split(" ");
    if (classes.includes("cm-lp-tag")) tags.push({ at: from, tag: doc.slice(from, to).slice(1) });
    if (!classes.includes("cm-lp-link")) return;
    if (EXTERNAL.test(doc.slice(from, to))) return; // a bare or `<…>` URL
    // A click follows the link that `linkSpanAt` finds there (`followAt` in extensions.ts).
    const line = state.doc.lineAt(from);
    const span = linkSpanAt(line.text, from - line.from);
    addLink(from, span && line.text.startsWith("[[", span.from) ? "wikilink" : "markdown", span?.target ?? null);
  });

  // A table is replaced by one widget, which draws its cells itself.
  read(blockDecorations(state), (from, to, deco) => {
    const widget = deco.spec.widget;
    if ((widget as { text?: string } | undefined)?.text !== "⟦table⟧") return;
    const dom: HTMLElement = widget!.toDOM(view);
    dom.querySelectorAll<HTMLElement>("[data-link]").forEach((link, i) => {
      const target = link.dataset.link!;
      addLink(from + i / 1000, doc.slice(from, to).includes(`[[${target}`) ? "wikilink" : "markdown", target);
    });
    dom.querySelectorAll<HTMLElement>(".cm-lp-tag").forEach((tag, i) => {
      tags.push({ at: from + i / 1000, tag: tag.textContent!.slice(1) });
    });
  });

  view.destroy();
  return {
    links: links.sort((a, b) => a.at - b.at).map((l) => l.link),
    tags: tags.sort((a, b) => a.at - b.at).map((t) => t.tag),
  };
}

interface Case {
  name: string;
  markdown: string;
  links?: [string, string][];
  tags?: string[];
}

describe("the editor's link and tag decorations meet the shared syntax spec", () => {
  for (const c of spec.cases as Case[]) {
    it(c.name, () => {
      const want: Drawn = { links: c.links ?? [], tags: c.tags ?? [] };
      expect(drawn(c.markdown)).toEqual(want);
    });
  }
});

describe("table cells follow the same tag and link rules as the rest of the note", () => {
  it("draws tags, also inside formatting and brackets", () => {
    const table = "| a | b |\n| - | - |\n| #one **#two** | [#three] ==#four/five_six== |";
    expect(drawn(table).tags).toEqual(["one", "two", "three", "four/five_six"]);
  });

  it("draws no tag in code, comments, link text, addresses or after a word", () => {
    const table = "| a | b |\n| - | - |\n| `#code` %% #hidden %% word#glued | [#label](item.md) https://example.com/#part #123 |";
    expect(drawn(table).tags).toEqual([]);
  });

  it("follows a link whose destination is in angle brackets", () => {
    const table = "| a |\n| - |\n| [x](<My note.md>) |";
    expect(drawn(table).links).toEqual([["markdown", "My note.md"]]);
  });
});

describe("a click on a tag in a table cell", () => {
  const doc = "| a |\n| - |\n| #one |";

  /** Presses the mouse on the drawn tag; returns the tags opened and the Markdown in the cell's box. */
  function press(open: boolean) {
    const opened: string[] = [];
    let state = EditorState.create({
      doc,
      extensions: [
        markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
        previewHooks.of(open ? { openTag: (tag) => opened.push(tag) } : {}),
        focusedField,
        blockPreview(),
      ],
    });
    ensureSyntaxTree(state, doc.length, 5000);
    state = state.update({}).state;
    const view = new EditorView({ state, parent: document.body });
    view.dom.querySelector(".cm-lp-table-widget .cm-lp-tag")!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
    const editing = view.dom.querySelector("textarea")?.value;
    view.destroy();
    return { opened, editing };
  }

  it("opens the tag, as a tag elsewhere in the note does", () => {
    expect(press(true)).toEqual({ opened: ["#one"], editing: undefined });
  });

  it("edits the cell where tags cannot be opened", () => {
    expect(press(false)).toEqual({ opened: [], editing: "#one" });
  });
});
