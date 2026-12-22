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

/** Where the editor differs from the spec today, as what it draws instead. An entry fails
 *  once its gap is closed; delete it then. */
const KNOWN_GAPS: Record<string, (want: Drawn) => Drawn> = {
  // `[#square]` parses as a Link with no URL, and live preview does not look inside a Link.
  "tags at line start, in brackets, in lists, before punctuation": ({ links, tags }) => ({
    links,
    tags: tags.filter((tag) => tag !== "square"),
  }),
  // A table is drawn by inlineRender.ts, which does not know tags.
  "tags and links in tables, quotes and callouts": ({ links, tags }) => ({
    links,
    tags: tags.filter((tag) => tag !== "cell"),
  }),
  // `[x](<My note.md>)` is drawn as a link, but linkSpanAt stops at the space.
  "links with spaces, angle brackets and emphasis around them": ({ links, tags }) => ({
    links: links.map(([kind, target]): Link => [kind, target === "My note.md" ? null : target]),
    tags,
  }),
};

describe("the editor's link and tag decorations meet the shared syntax spec", () => {
  it("names only spec cases as known gaps", () => {
    const names = (spec.cases as Case[]).map((c) => c.name);
    expect(Object.keys(KNOWN_GAPS).filter((name) => !names.includes(name))).toEqual([]);
  });
  for (const c of spec.cases as Case[]) {
    it(c.name, () => {
      const want: Drawn = { links: c.links ?? [], tags: c.tags ?? [] };
      expect(drawn(c.markdown)).toEqual(KNOWN_GAPS[c.name]?.(want) ?? want);
    });
  }
});
