// @vitest-environment jsdom
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorSelection, EditorState } from "@codemirror/state";
import { EditorView, type Decoration } from "@codemirror/view";
import { describe, expect, it, vi } from "vitest";
import { blockDecorations, blockPreview } from "./blocks";
import { drawStaticViewBlocks, focusEffect, focusedField, type PreviewHooks, previewHooks } from "./livePreview";
import { HOVER_VIEW_ROWS, linkPreviewExcerpt, previewViewBlocks } from "./linkHoverPreview";
import { obsidianMarkdown } from "./markdownSyntax";

function extensions(hooks: PreviewHooks) {
  return [markdown({ base: markdownLanguage, extensions: obsidianMarkdown }), previewHooks.of(hooks), focusedField, blockPreview()];
}

function stateOf(doc: string, cursor?: number) {
  let state = EditorState.create({ doc, extensions: extensions({}) });
  ensureSyntaxTree(state, doc.length, 5000);
  state = state.update({ effects: focusEffect(cursor !== undefined) }).state;
  if (cursor !== undefined) state = state.update({ selection: EditorSelection.cursor(cursor) }).state;
  return state;
}

function makeView(doc: string, hooks: PreviewHooks) {
  const parent = document.createElement("div");
  document.body.append(parent);
  const view = new EditorView({ parent, state: EditorState.create({ doc, extensions: extensions(hooks) }) });
  return { view, parent };
}

function viewWidgets(doc: string, cursor?: number) {
  const out: { from: number; to: number; text: string }[] = [];
  blockDecorations(stateOf(doc, cursor)).between(0, doc.length, (from, to, deco: Decoration) => {
    const text = (deco.spec.widget as { text?: string } | undefined)?.text ?? "";
    if (text.startsWith("⟦view")) out.push({ from, to, text });
  });
  return out;
}

const doc = [
  "---",
  "key: value",
  "---",
  "# Alpha",
  "",
  "```view",
  "entries",
  "```",
  "",
  "```js",
  "view",
  "```",
  "",
  "~~~view extra",
  '{"id":"inline"}',
  "~~~",
  "",
].join("\n");

describe("fenced view blocks", () => {
  it("draws only fences whose first info word is view, and shows the source under the cursor", () => {
    const widgets = viewWidgets(doc);
    expect(widgets.map((w) => w.text)).toEqual(["⟦view: entries⟧", '⟦view: {"id":"inline"}⟧']);
    expect(doc.slice(widgets[0].from, widgets[0].to)).toBe("```view\nentries\n```");

    const inFirst = doc.indexOf("entries") + 2;
    expect(viewWidgets(doc, inFirst).map((w) => w.text)).toEqual(['⟦view: {"id":"inline"}⟧']);
  });

  it("passes each live view block's current source position and body, disposes it, and leaves the text alone", () => {
    const disposers = [vi.fn(), vi.fn()];
    const coreViewBlocks = [doc.indexOf("```view"), doc.indexOf("~~~view")];
    const calls: { from: () => number; body: string }[] = [];
    const parent = document.createElement("div");
    document.body.append(parent);
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc,
        extensions: extensions({
          viewBlock(from, body, container) {
            const index = calls.length;
            calls.push({ from, body });
            container.textContent = `drawn ${index}`;
            return disposers[index];
          },
        }),
      }),
    });
    try {
      ensureSyntaxTree(view.state, doc.length, 5000);
      view.dispatch({ effects: focusEffect(false) });
      expect(calls.map(({ from, body }) => [coreViewBlocks.indexOf(from()), body])).toEqual([[0, "entries"], [1, '{"id":"inline"}']]);
      expect([...parent.querySelectorAll(".cm-lp-view-block-content")].map((n) => n.textContent)).toEqual(["drawn 0", "drawn 1"]);

      // Clicking the label reveals the block's source; the widget is removed and disposed.
      view.dispatch({ effects: focusEffect(true) });
      (parent.querySelector(".cm-lp-view-block-label") as HTMLButtonElement).click();
      expect(view.state.selection.main.head).toBe(doc.indexOf("```view"));
      expect(disposers[0]).toHaveBeenCalledOnce();
      expect(disposers[1]).not.toHaveBeenCalled();
      expect(view.state.doc.toString()).toBe(doc);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("uses the core view ordinal when front matter ends with an unsupported delimiter", () => {
    const source = [
      "---",
      "item: value",
      "",
      "  ```view",
      "ignored",
      "  ```",
      "...",
      "```view",
      "item",
      "```",
    ].join("\n");
    const coreViewBlocks = [source.indexOf("  ```view"), source.indexOf("```view", source.indexOf("..."))];
    const positions: (() => number)[] = [];
    const { view, parent } = makeView(source, {
      viewBlock(from) {
        positions.push(from);
        return () => {};
      },
    });
    try {
      ensureSyntaxTree(view.state, source.length, 5000);
      view.dispatch({ effects: focusEffect(false) });
      expect(positions.map((from) => coreViewBlocks.indexOf(from()))).toEqual([1]);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("matches editor view fences to the core's whitespace rule", () => {
    const source = [
      "```view",
      "item",
      "```",
      "",
      "```\uFEFFview",
      "ignored",
      "```",
      "",
      "```view",
      "item",
      "```",
    ].join("\n");
    const coreViewBlocks = [source.indexOf("```view"), source.lastIndexOf("```view")];
    const positions: (() => number)[] = [];
    const { view, parent } = makeView(source, {
      viewBlock(from) {
        positions.push(from);
        return () => {};
      },
    });
    try {
      ensureSyntaxTree(view.state, source.length, 5000);
      view.dispatch({ effects: focusEffect(false) });

      expect(positions.map((from) => coreViewBlocks.indexOf(from()))).toEqual([0, 1]);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("draws view blocks in rendered HTML as static blocks by source line, and disposes them", () => {
    const html = '<p data-sourcepos="1:1-1:5">Intro</p>\n<pre data-sourcepos="3:1-5:3"><code class="language-view">entries\n</code></pre>\n<pre data-sourcepos="7:1-9:3"><code class="language-js">view\n</code></pre>';
    const root = document.createElement("div");
    root.innerHTML = html;
    const dispose = vi.fn();
    const draw = vi.fn((_path: string, _line: number, _body: string, container: HTMLElement, _rowLimit: number) => {
      container.textContent = "drawn";
      return dispose;
    });
    const disposeAll = drawStaticViewBlocks(root, "Host.md", draw, 50);
    expect(draw).toHaveBeenCalledOnce();
    expect(draw.mock.calls[0].slice(0, 3)).toEqual(["Host.md", 3, "entries\n"]);
    expect(draw.mock.calls[0][4]).toBe(50);
    expect(root.querySelector(".cm-lp-view-block-static")?.textContent).toBe("drawn");
    expect(root.querySelector("code.language-js")).not.toBeNull();
    disposeAll();
    expect(dispose).toHaveBeenCalledOnce();
  });

  it("finds a hover preview's view blocks without inserting note markup, and keeps their bodies out of the excerpt", () => {
    const content = {
      path: "Host.md",
      html: '<p data-sourcepos="1:1-1:5">Intro</p><pre data-sourcepos="3:1-5:3"><code class="language-view">{"kind":"list","source":"focus"}\n</code></pre><p data-sourcepos="7:1-7:5">After</p>',
      line: null,
    } as unknown as Parameters<typeof previewViewBlocks>[0];
    expect(previewViewBlocks(content)).toEqual([{ line: 3, body: '{"kind":"list","source":"focus"}\n' }]);
    expect(linkPreviewExcerpt(content)).toBe("Intro After");
    expect(HOVER_VIEW_ROWS).toBe(20);
    expect(document.body.innerHTML).not.toContain("language-view");
  });
});
