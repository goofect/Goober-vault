// @vitest-environment jsdom
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { cursorCharRight } from "@codemirror/commands";
import { codeFolding, ensureSyntaxTree, foldCode, foldedRanges, forceParsing, syntaxTreeAvailable } from "@codemirror/language";
import { ChangeSet, Compartment, EditorSelection, EditorState, type Extension } from "@codemirror/state";
import { EditorView, type ViewUpdate } from "@codemirror/view";
import { describe, expect, it, vi } from "vitest";
import { blockDecorations, blockPreview, coreViewBlocksChanged } from "./blocks";
import { readOnly } from "./extensions";
import { obsidianMarkdown } from "./markdownSyntax";
import { composing, composingField, drawStaticViewBlocks, focusEffect, livePreview, livePreviewPlugin, previewHooks, readOnlyReconfigured, type PreviewHooks } from "./livePreview";

function makeView(doc: string, hooks: PreviewHooks = {}, extra: Extension[] = [], coreViewBlocks?: readonly number[]) {
  const parent = document.createElement("div");
  document.body.append(parent);
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc,
      extensions: [markdown({ base: markdownLanguage, extensions: obsidianMarkdown }), previewHooks.of(hooks), codeFolding(), ...extra, livePreview(), blockPreview()],
    }),
  });
  ensureSyntaxTree(view.state, doc.length, 5000);
  view.dispatch({ effects: coreViewBlocksChanged.of({ from: 0, positions: coreViewBlocks ?? [] }) });
  return { view, parent };
}

function atomicSets(view: EditorView) {
  return view.state.facet(EditorView.atomicRanges).map((provider) => provider(view));
}

function hasRange(view: EditorView, from: number, to: number): boolean {
  let found = false;
  for (const set of atomicSets(view)) {
    set.between(from, to, (a, b) => {
      if (a === from && b === to) found = true;
    });
  }
  return found;
}

function inlineDecorations(view: EditorView) {
  const decorations: Array<{ from: number; to: number; value: unknown }> = [];
  view.plugin(livePreviewPlugin)?.decorations.between(0, view.state.doc.length, (from, to, value) => {
    decorations.push({ from, to, value });
  });
  return decorations;
}

function blockWidgetAt(view: EditorView, from: number): unknown {
  let widget: unknown;
  blockDecorations(view.state).between(from, view.state.doc.length, (rangeFrom, _to, decoration) => {
    if (rangeFrom === from && decoration.spec.widget) widget = decoration.spec.widget;
  });
  return widget;
}

function expectNoInlineDecorationsReused(
  before: ReturnType<typeof inlineDecorations>,
  after: ReturnType<typeof inlineDecorations>,
) {
  const previous = new Set(before.map(({ value }) => value));
  expect(after.every(({ value }) => !previous.has(value))).toBe(true);
}

function expectInlineDecorationsRebuilt(
  before: ReturnType<typeof inlineDecorations>,
  after: ReturnType<typeof inlineDecorations>,
) {
  expect(after.map(({ from, to }) => [from, to])).toEqual(before.map(({ from, to }) => [from, to]));
  expectNoInlineDecorationsReused(before, after);
}

describe("live preview views", () => {
  it("keeps one indent per line as the cursor moves and the text changes", () => {
    const { view, parent } = makeView("Entry\n\n  i. **A**\n ii. B\n\n  - item\n    more\n\nlast");
    const styles = () => [...view.dom.querySelectorAll(".cm-line")].map((line) => line.getAttribute("style") ?? "");
    const count = () => inlineDecorations(view).filter(({ value }) => (value as { spec: { attributes?: { style?: string } } }).spec.attributes?.style?.includes("--lp-indent")).length;
    const first = styles();
    const marks = count();
    expect(first.map((style) => /--lp-indent: (\d+)/.exec(style)?.[1])).toEqual([undefined, undefined, "2", "2", undefined, "2", "5", undefined, undefined]);

    view.dispatch({ effects: focusEffect(true) });
    for (const line of [3, 4, 6, 7, 9, 3]) view.dispatch({ selection: { anchor: view.state.doc.line(line).to } });
    expect(styles()).toEqual(first);
    expect(count()).toBe(marks);

    view.dispatch({ changes: { from: view.state.doc.line(3).from, insert: " " } });
    expect(styles().slice(2, 4).map((style) => /--lp-indent: (\d+)/.exec(style)?.[1])).toEqual(["3", "3"]);
    expect(count()).toBe(marks);
    view.destroy();
    parent.remove();
  });

  it("marks static view block roots for scoped styles", () => {
    const root = document.createElement("div");
    root.innerHTML = '<pre data-sourcepos="2:1-2:14"><code class="language-view">item-view</code></pre>';
    const disposeView = vi.fn();
    const draw = vi.fn(() => disposeView);

    const dispose = drawStaticViewBlocks(root, "item.md", draw);
    try {
      expect(root.querySelector<HTMLElement>(".cm-lp-view-block")?.dataset.scopeId).toBe("view-block");
      expect(draw).toHaveBeenCalledWith("item.md", 2, "item-view", expect.any(HTMLElement));
    } finally {
      dispose();
    }
    expect(disposeView).toHaveBeenCalledOnce();
  });

  it("preserves distant view widgets when prose changes", () => {
    const source = [
      "Before",
      "",
      "```view",
      "item-view",
      "```",
      "",
      "middle prose",
      "",
      "```view",
      "other-view",
      "```",
    ].join("\n");
    const positions = [...source.matchAll(/^```view/gmu)].map((match) => match.index!);
    const { view, parent } = makeView(source, {}, [], positions);
    try {
      const before = positions.map((position) => blockWidgetAt(view, position));
      expect(before.every(Boolean)).toBe(true);

      const proseFrom = source.indexOf("middle prose");
      view.dispatch({ changes: { from: proseFrom, to: proseFrom + "middle prose".length, insert: "changed prose" } });

      const updated = view.state.doc.toString();
      const updatedPositions = [...updated.matchAll(/^```view/gmu)].map((match) => match.index!);
      expect(updatedPositions).toHaveLength(before.length);
      expect(updatedPositions.map((position) => blockWidgetAt(view, position))).toEqual(before);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("rebuilds state-backed decorations when parsing advances without edits", () => {
    const source = [...Array.from({ length: 600 }, (_, index) => `entry ${index.toString().padStart(4, "0")}`), "", "---"].join("\n");
    const parent = document.createElement("div");
    const markdownSupport = markdown({ base: markdownLanguage, extensions: obsidianMarkdown });
    const originalStartParse = markdownSupport.language.parser.startParse.bind(markdownSupport.language.parser);
    let partialParsing = true;
    let parseStarts = 0;
    const parser = vi.spyOn(markdownSupport.language.parser, "startParse").mockImplementation((input, fragments, ranges) => {
      const parse = originalStartParse(input, fragments, ranges);
      if (partialParsing && parseStarts++ > 0) parse.stopAt(3000);
      return parse;
    });
    const now = vi.spyOn(Date, "now");
    let time = 0;
    let view: EditorView | undefined;
    try {
      now.mockImplementation(() => (time += 6000));
      const state = EditorState.create({
        doc: source,
        extensions: [markdownSupport, previewHooks.of({}), livePreview(), blockPreview()],
      });
      partialParsing = false;
      now.mockRestore();
      expect(parseStarts).toBeGreaterThan(1);
      expect(syntaxTreeAvailable(state, source.length)).toBe(false);
      view = new EditorView({ parent, state });
      const hasHorizontalRuleWidget = () => view!.state.facet(EditorView.decorations).some((value) => {
        const set = typeof value === "function" ? value(view!) : value;
        let found = false;
        const from = source.lastIndexOf("---");
        set.between(from, source.length, (a, b, decoration) => {
          if (a === from && b === source.length && decoration.spec.widget) found = true;
        });
        return found;
      });
      expect(hasHorizontalRuleWidget()).toBe(false);

      expect(forceParsing(view, source.length, 500)).toBe(true);
      expect(syntaxTreeAvailable(view.state, source.length)).toBe(true);
      expect(hasHorizontalRuleWidget()).toBe(true);
    } finally {
      now.mockRestore();
      parser.mockRestore();
      view?.destroy();
      parent.remove();
    }
  });

  it("keeps line decorations steady during composition, then applies the pending selection", async () => {
    const source = "**bold**\nplain";
    const { view, parent } = makeView(source);
    try {
      view.dispatch({ effects: focusEffect(true), selection: { anchor: source.indexOf("plain") + 2 } });
      expect(hasRange(view, 0, 2)).toBe(true);

      view.contentDOM.dispatchEvent(new Event("compositionstart", { bubbles: true }));
      expect(composing(view.state)).toBe(true);
      view.dispatch({ selection: { anchor: 2 } });
      expect(hasRange(view, 0, 2)).toBe(true);
      expect(view.state.doc.toString()).toBe(source);

      view.contentDOM.dispatchEvent(new Event("compositionend", { bubbles: true }));
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(view.state.field(composingField)).toBe(false);
      expect(hasRange(view, 0, 2)).toBe(false);
      expect(view.state.doc.toString()).toBe(source); // canceled input did not alter committed text
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("keeps block widgets in state decorations and reuses equal widget DOM", () => {
    const { view, parent } = makeView("Before\n\n![[Entry]]\n\nAfter");
    try {
      const widget = view.dom.querySelector(".cm-lp-embed");
      expect(widget).not.toBeNull();
      expect(view.plugin(livePreviewPlugin)).toBeTruthy();
      view.dispatch({ changes: { from: view.state.doc.length, insert: "\nmore" } });
      expect(view.dom.querySelector(".cm-lp-embed")).toBe(widget);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("keeps line styling fixed as selection reveals inline Markdown", () => {
    const source = "# Heading\n\nplain **text**\n\nlast line";
    const { view, parent } = makeView(source);
    try {
      const lineStyles = () => [...view.dom.querySelectorAll(".cm-line")].map((line) =>
        [...line.classList].filter((name) => name.startsWith("cm-lp-")),
      );
      const before = lineStyles();
      expect(before.some((classes) => classes.includes("cm-lp-heading") && classes.includes("cm-lp-h1"))).toBe(true);

      view.dispatch({ effects: focusEffect(true), selection: { anchor: source.indexOf("text") } });

      expect(lineStyles()).toEqual(before);
      expect(view.state.doc.toString()).toBe(source);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("hides a view block until the edited revision is reparsed and records build cost", () => {
    const source = [
      "**entry**",
      ...Array.from({ length: 80 }, (_, index) => `line ${index}`),
      "",
      "```view",
      "item-view",
      "```",
    ].join("\n");
    const theme = new Compartment();
    const viewFrom = source.lastIndexOf("```view");
    const { view, parent } = makeView(source, {}, [theme.of(EditorView.theme({}))], [viewFrom]);
    try {
      ensureSyntaxTree(view.state, source.length, 5000);
      view.dispatch({ effects: focusEffect(false) });
      const fullStarted = performance.now();
      view.dispatch({ effects: theme.reconfigure(EditorView.theme({ ".cm-content": { lineHeight: "2em" } })) });
      const fullRebuild = performance.now() - fullStarted;
      let before: unknown;
      blockDecorations(view.state).between(viewFrom, source.length, (_from, _to, deco) => {
        if (deco.spec.widget) before = deco.spec.widget;
      });
      expect(before).toBeDefined();

      view.dispatch({ changes: { from: source.indexOf("entry"), to: source.indexOf("entry") + 5, insert: "item" } });
      const updatedFrom = view.state.doc.toString().lastIndexOf("```view");
      expect(blockWidgetAt(view, updatedFrom)).toBe(before);

      const bodyFrom = view.state.doc.toString().indexOf("item-view");
      view.dispatch({ changes: { from: bodyFrom, to: bodyFrom + "item-view".length, insert: "updated-view" } });
      let afterEdit: unknown;
      blockDecorations(view.state).between(updatedFrom, view.state.doc.length, (_from, _to, deco) => {
        if (deco.spec.widget) afterEdit = deco.spec.widget;
      });
      expect(afterEdit).toBeUndefined();

      view.dispatch({ effects: coreViewBlocksChanged.of({ from: 0, positions: [updatedFrom] }) });
      let after: unknown;
      blockDecorations(view.state).between(updatedFrom, view.state.doc.length, (_from, _to, deco) => {
        if (deco.spec.widget) after = deco.spec.widget;
      });

      const buildTimes: number[] = [];
      let word = "item";
      for (let index = 0; index < 20; index++) {
        const nextWord = word === "item" ? "entry" : "item";
        const started = performance.now();
        view.dispatch({ changes: { from: source.indexOf("entry"), to: source.indexOf("entry") + word.length, insert: nextWord } });
        buildTimes.push(performance.now() - started);
        word = nextWord;
      }
      const average = buildTimes.reduce((sum, value) => sum + value, 0) / buildTimes.length;
      console.info(`D146 decoration build cost: full ${fullRebuild.toFixed(3)} ms; edit ${average.toFixed(3)} ms average; ${source.length} characters`);

      expect(after).toBeDefined();
      expect((after as { body?: string }).body).toBe("updated-view");
      expect(updatedFrom).toBe(viewFrom - 1);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("builds inline decorations when text is inserted into an empty document", () => {
    const { view, parent } = makeView("");
    try {
      expect(inlineDecorations(view)).toEqual([]);

      view.dispatch({ changes: { from: 0, insert: "**item**" } });

      expect(inlineDecorations(view).some(({ from, to }) => from === 0 && to === 2)).toBe(true);
      expect(inlineDecorations(view).some(({ from, to }) => from === 6 && to === 8)).toBe(true);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("keeps decorations between disjoint edits in one transaction", () => {
    const source = [
      "| first |",
      "| --- |",
      "",
      "| middle |",
      "| --- |",
      "",
      "| last |",
      "| --- |",
    ].join("\n");
    const { view, parent } = makeView(source);
    const widgetFor = (body: string) => {
      const from = view.state.doc.toString().indexOf(body);
      let widget: unknown;
      blockDecorations(view.state).between(from, from + body.length, (_from, _to, deco) => {
        if (deco.spec.widget) widget = deco.spec.widget;
      });
      return widget;
    };
    try {
      ensureSyntaxTree(view.state, source.length, 5000);
      const before = widgetFor("middle");
      expect(before).toBeDefined();

      view.dispatch({ changes: [
        { from: source.indexOf("first"), to: source.indexOf("first") + 5, insert: "entry" },
        { from: source.indexOf("last"), to: source.indexOf("last") + 4, insert: "item" },
      ] });

      expect(widgetFor("middle")).toBe(before);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("builds inline decorations through the viewport margin", () => {
    const source = [...Array.from({ length: 40 }, (_, index) => `line ${index}`), "**entry**"].join("\n");
    const from = source.indexOf("**entry**");
    const { view, parent } = makeView(source);
    try {
      const plugin = view.plugin(livePreviewPlugin)!;
      Object.defineProperty(view, "visibleRanges", { configurable: true, value: [{ from: 0, to: 1 }] });
      Object.defineProperty(view, "viewport", { configurable: true, value: { from, to: from + 9 } });

      const update: ViewUpdate = {
        view,
        state: view.state,
        startState: view.state,
        transactions: [],
        changes: ChangeSet.empty(view.state.doc.length),
        viewportChanged: true,
        viewportMoved: true,
        heightChanged: false,
        geometryChanged: false,
        focusChanged: false,
        docChanged: false,
        selectionSet: false,
      };
      plugin.update(update);

      expect(hasRange(view, from, from + 2)).toBe(true);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("rebuilds every inline viewport decoration when the theme changes", () => {
    const source = "#alpha\n\n#beta";
    const theme = new Compartment();
    const { view, parent } = makeView(source, {}, [theme.of(EditorView.theme({}))]);
    try {
      const before = inlineDecorations(view);
      expect(before).toHaveLength(2);

      view.dispatch({ effects: theme.reconfigure(EditorView.theme({ ".cm-content": { lineHeight: "2em" } })) });

      const after = inlineDecorations(view);
      expectInlineDecorationsRebuilt(before, after);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("maps changed decorations through later transactions in one view update", () => {
    const source = ["entry", ...Array.from({ length: 80 }, (_, index) => `line ${index}`), "", "| item |", "| --- |"].join("\n");
    const { view, parent } = makeView(source);
    try {
      ensureSyntaxTree(view.state, source.length, 5000);
      view.dispatch({ effects: focusEffect(false) });

      const first = view.state.update({ changes: { from: 0, to: 5, insert: "**entry**" } });
      const prefix = `😀${"entry ".repeat(30)}\n\n`;
      const second = first.state.update({ changes: { from: 0, insert: prefix } });
      view.update([first, second]);

      expect(hasRange(view, prefix.length, prefix.length + 2)).toBe(true);
      expect(hasRange(view, prefix.length + 7, prefix.length + 9)).toBe(true);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("keeps distant block decorations across mapped transactions", () => {
    const source = ["**entry**", ...Array.from({ length: 80 }, (_, index) => `line ${index}`), "", "| item |", "| --- |"].join("\n");
    const { view, parent } = makeView(source);
    try {
      ensureSyntaxTree(view.state, source.length, 5000);
      view.dispatch({ effects: focusEffect(false) });
      const findFar = () => {
        let widget: unknown;
        const from = view.state.doc.toString().lastIndexOf("| item |");
        blockDecorations(view.state).between(from, view.state.doc.length, (_at, _to, value) => {
          if (value.spec.widget) widget = value.spec.widget;
        });
        return widget;
      };
      const before = findFar();
      expect(before).toBeDefined();

      const first = view.state.update({ changes: { from: source.indexOf("entry"), to: source.indexOf("entry") + 5, insert: "topic" } });
      const prefix = `😀${"item ".repeat(30)}\n\n`;
      const second = first.state.update({ changes: { from: 0, insert: prefix } });
      view.update([first, second]);

      expect(findFar()).toBe(before);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("rebuilds decorations when the theme compartment changes", () => {
    const source = "```view\nitem\n```";
    const theme = new Compartment();
    const parent = document.createElement("div");
    document.body.append(parent);
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: source,
        extensions: [
          markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
          previewHooks.of({}),
          theme.of(EditorView.theme({})),
          livePreview(),
          blockPreview(),
        ],
      }),
    });
    try {
      ensureSyntaxTree(view.state, source.length, 5000);
      view.dispatch({ effects: coreViewBlocksChanged.of({ from: 0, positions: [source.indexOf("```view")] }) });
      view.dispatch({ effects: focusEffect(false) });
      const widget = () => {
        let found: unknown;
        blockDecorations(view.state).between(0, view.state.doc.length, (_from, _to, deco) => {
          if (deco.spec.widget) found = deco.spec.widget;
        });
        return found;
      };
      const before = widget();

      view.dispatch({ effects: theme.reconfigure(EditorView.theme({ ".cm-content": { lineHeight: "2em" } })) });

      expect(widget()).not.toBe(before);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("defers full decoration rebuilds until composition commits", async () => {
    const source = "# Entry\n\n| item |\n| --- |";
    const theme = new Compartment();
    const { view, parent } = makeView(source, {}, [theme.of(EditorView.theme({}))]);
    const widget = () => {
      let found: unknown;
      blockDecorations(view.state).between(0, view.state.doc.length, (_from, _to, deco) => {
        if (deco.spec.widget) found = deco.spec.widget;
      });
      return found;
    };
    try {
      ensureSyntaxTree(view.state, source.length, 5000);
      const before = widget();
      expect(before).toBeDefined();
      expect(view.dom.querySelector(".cm-line")?.classList.contains("cm-lp-h1")).toBe(true);

      view.contentDOM.dispatchEvent(new Event("compositionstart", { bubbles: true }));
      view.dispatch({ changes: [
        { from: 0, to: 0, insert: "#" },
        { from: source.indexOf("---"), to: source.indexOf("---") + 3, insert: "text" },
      ] });
      ensureSyntaxTree(view.state, view.state.doc.length, 5000);
      view.dispatch({ effects: theme.reconfigure(EditorView.theme({ ".cm-content": { lineHeight: "2em" } })) });

      expect(view.dom.querySelector(".cm-line")?.classList.contains("cm-lp-h1")).toBe(true);
      expect(widget()).toBe(before);

      view.contentDOM.dispatchEvent(new Event("compositionend", { bubbles: true }));
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(view.dom.querySelector(".cm-line")?.classList.contains("cm-lp-h2")).toBe(true);
      expect(widget()).toBeUndefined();
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("does not rebuild decorations when the read-only compartment changes", () => {
    const source = ["**entry**", ...Array.from({ length: 80 }, (_, index) => `line ${index}`), "", "```view", "item", "```"].join("\n");
    const { view, parent } = makeView(source, {}, [readOnly.of(EditorState.readOnly.of(false))], [source.lastIndexOf("```view")]);
    try {
      ensureSyntaxTree(view.state, source.length, 5000);
      view.dispatch({ effects: focusEffect(false) });
      const inline = view.plugin(livePreviewPlugin)?.decorations;
      const blocks = blockDecorations(view.state);

      const reconfigureReadOnly = (value: boolean) => view.dispatch({
        effects: [readOnly.reconfigure(EditorState.readOnly.of(value)), readOnlyReconfigured.of(null)],
      });
      reconfigureReadOnly(true);

      expect(view.plugin(livePreviewPlugin)?.decorations).toBe(inline);
      expect(blockDecorations(view.state)).toBe(blocks);

      reconfigureReadOnly(true);

      expect(view.plugin(livePreviewPlugin)?.decorations).toBe(inline);
      expect(blockDecorations(view.state)).toBe(blocks);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("builds decorations for a newly loaded file", () => {
    const initial = "#alpha\n\n#beta";
    const loaded = `${initial}\n\n\`\`\`view\nitem\n\`\`\``;
    const { view, parent } = makeView(initial);
    try {
      const beforeInline = inlineDecorations(view);
      expect(beforeInline).toHaveLength(2);
      const widget = () => {
        let found: unknown;
        blockDecorations(view.state).between(0, view.state.doc.length, (_from, _to, deco) => {
          if (deco.spec.widget) found = deco.spec.widget;
        });
        return found;
      };
      expect(widget()).toBeUndefined();

      view.setState(EditorState.create({
        doc: loaded,
        extensions: [
          markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
          previewHooks.of({}),
          codeFolding(),
          livePreview(),
          blockPreview(),
        ],
      }));
      view.dispatch({ effects: coreViewBlocksChanged.of({ from: 0, positions: [loaded.indexOf("```view")] }) });

      expect(widget()).toBeDefined();
      const afterInline = inlineDecorations(view);
      expect(afterInline.length).toBeGreaterThan(beforeInline.length);
      const loadedInline = afterInline.filter(({ to }) => to <= initial.length);
      expectInlineDecorationsRebuilt(beforeInline, loadedInline);
      expectNoInlineDecorationsReused(beforeInline, afterInline);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("treats hidden inline markers as atomic for cursor motion", () => {
    const doc = "Alpha **bold** entry\n\nItem **strong** text\n";
    const parent = document.createElement("div");
    document.body.append(parent);
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc,
        extensions: [
          markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
          previewHooks.of({}),
          codeFolding(),
          livePreview(),
          EditorState.allowMultipleSelections.of(true),
        ],
      }),
    });
    try {
      const start = doc.indexOf("**bold");
      view.dispatch({ selection: { anchor: doc.length - 2 } });
      expect(hasRange(view, start, start + 2)).toBe(true);

      view.dispatch({
        selection: EditorSelection.create([
          EditorSelection.cursor(start),
          EditorSelection.cursor(doc.length - 2),
        ], 1),
      });
      cursorCharRight(view);

      expect(view.state.selection.ranges[0]!.head).toBe(start + 2);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("mounts editable mirrors only near the viewport and cleans them up when they leave", async () => {
    class FakeIntersectionObserver {
      static instances: FakeIntersectionObserver[] = [];
      constructor(private readonly callback: IntersectionObserverCallback) { FakeIntersectionObserver.instances.push(this); }
      observe() {}
      disconnect() {}
      unobserve() {}
      takeRecords(): IntersectionObserverEntry[] { return []; }
      trigger(isIntersecting: boolean) {
        this.callback([{ isIntersecting, target: document.body } as unknown as IntersectionObserverEntry], this as unknown as IntersectionObserver);
      }
    }
    vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);
    let mounted = 0;
    let cleaned = 0;
    const hooks: PreviewHooks = {
      embed: async () => ({ path: "Target.md", html: "<p>Static text</p>", line: null }),
      ancestorPaths: () => new Set(["Parent.md"]),
      mountMirror: (_content, _container, ancestors) => {
        mounted++;
        expect([...ancestors]).toEqual(["Parent.md", "Target.md"]);
        return () => { cleaned++; };
      },
    };
    const { view, parent } = makeView("![[Target]]", hooks);
    try {
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(mounted).toBe(0);
      expect(view.dom.querySelector(".cm-lp-embed-static")?.textContent).toBe("Static text");
      FakeIntersectionObserver.instances.at(-1)?.trigger(true);
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(mounted).toBe(1);
      FakeIntersectionObserver.instances.at(-1)?.trigger(false);
      expect(cleaned).toBe(1);
    } finally {
      view.destroy();
      parent.remove();
      vi.unstubAllGlobals();
    }
  });

  it("keeps a 50-embed note viewport-bounded", async () => {
    class FakeIntersectionObserver {
      static instances: FakeIntersectionObserver[] = [];
      active = false;
      constructor(private readonly callback: IntersectionObserverCallback) { FakeIntersectionObserver.instances.push(this); }
      observe(target: Element) { this.target = target; this.active = true; }
      disconnect() { this.active = false; }
      unobserve() {}
      takeRecords(): IntersectionObserverEntry[] { return []; }
      private target: Element | undefined;
      trigger(isIntersecting: boolean) {
        this.callback([{ isIntersecting, target: this.target ?? document.body } as unknown as IntersectionObserverEntry], this as unknown as IntersectionObserver);
      }
    }
    vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);
    let mounted = 0;
    let maxMounted = 0;
    const hooks: PreviewHooks = {
      embed: async (target) => ({ path: `${target}.md`, html: "<p>Static text</p>", line: null }),
      ancestorPaths: () => new Set(["Parent.md"]),
      mountMirror: () => {
        mounted++;
        maxMounted = Math.max(maxMounted, mounted);
        return () => { mounted--; };
      },
    };
    const source = Array.from({ length: 50 }, () => "![[Target]]").join("\n\n");
    const { view, parent } = makeView(source, hooks);
    try {
      for (let attempt = 0; attempt < 10; attempt++) {
        // Allow the visible embed widgets to finish their asynchronous static render.
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      const visibleMirrors = view.dom.querySelectorAll(".cm-lp-embed-static").length;
      expect(visibleMirrors).toBeGreaterThan(0);
      expect(visibleMirrors).toBeLessThan(50);
      expect(mounted).toBe(0);
      const activeObservers = FakeIntersectionObserver.instances.filter((observer) => observer.active);
      expect(activeObservers.length).toBeGreaterThan(0);
      expect(activeObservers.length).toBeLessThan(50);

      const nearViewport = activeObservers.slice(0, 5);
      for (const observer of nearViewport) observer.trigger(true);
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(mounted).toBeGreaterThan(0);
      expect(mounted).toBeLessThan(50);
      expect(maxMounted).toBeLessThan(50);

      for (const observer of nearViewport) observer.trigger(false);
      expect(mounted).toBe(0);
      expect(view.dom.querySelectorAll(".cm-lp-embed-static")).toHaveLength(visibleMirrors);
    } finally {
      view.destroy();
      parent.remove();
      vi.unstubAllGlobals();
    }
  });

  it("stops recursive mirrors when a target is already in the path-scoped ancestor set", async () => {
    const mountMirror = vi.fn(() => () => {});
    const { view, parent } = makeView("![[Target]]", {
      embed: async () => ({ path: "Target.md", html: "<p>Target</p>", line: null }),
      ancestorPaths: () => new Set(["Target.md"]),
      mountMirror,
    });
    try {
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(view.dom.querySelector(".cm-lp-embed-message")?.textContent).toBe("Embed cycle stopped.");
      expect(mountMirror).not.toHaveBeenCalled();
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("stops A-to-B-to-A cycles and keeps sibling ancestry sets independent", async () => {
    class ImmediateIntersectionObserver {
      static instances: ImmediateIntersectionObserver[] = [];
      constructor(private readonly callback: IntersectionObserverCallback) {
        ImmediateIntersectionObserver.instances.push(this);
      }
      observe(target: Element) {
        queueMicrotask(() => this.callback(
          [{ isIntersecting: true, target } as unknown as IntersectionObserverEntry],
          this as unknown as IntersectionObserver,
        ));
      }
      disconnect() {}
      unobserve() {}
      takeRecords(): IntersectionObserverEntry[] { return []; }
    }
    vi.stubGlobal("IntersectionObserver", ImmediateIntersectionObserver);

    const childViews: EditorView[] = [];
    let mounted = 0;
    const nestedHooks = (ancestors: ReadonlySet<string>): PreviewHooks => ({
      embed: async (target) => ({ path: `${target}.md`, html: "<p>Target</p>", line: null }),
      ancestorPaths: () => ancestors,
      mountMirror: (content, container, nextAncestors) => {
        mounted++;
        const view = new EditorView({
          parent: container,
          state: EditorState.create({
            doc: content.path === "B.md" ? "![[A]]" : "Target",
            extensions: [
              markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
              previewHooks.of(nestedHooks(nextAncestors)),
              codeFolding(),
              livePreview(),
            ],
          }),
        });
        childViews.push(view);
        return () => view.destroy();
      },
    });

    const seenSiblings: string[][] = [];
    const rootHooks: PreviewHooks = {
      embed: async (target) => ({ path: `${target}.md`, html: "<p>Target</p>", line: null }),
      ancestorPaths: () => new Set(["A.md"]),
      mountMirror: (_content, _container, ancestors) => {
        seenSiblings.push([...ancestors]);
        (ancestors as Set<string>).add("mutated by sibling");
        return () => {};
      },
    };

    const { view, parent } = makeView("![[B]]\n\n![[C]]", rootHooks);
    let cycleRoot: ReturnType<typeof makeView> | undefined;
    try {
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(seenSiblings).toEqual([["A.md", "B.md"], ["A.md", "C.md"]]);

      cycleRoot = makeView("![[B]]", {
        embed: async (target) => ({ path: `${target}.md`, html: "<p>Target</p>", line: null }),
        ancestorPaths: () => new Set(["A.md"]),
        mountMirror: (content, container, ancestors) => {
          mounted++;
          const hooks = nestedHooks(ancestors);
          const child = new EditorView({
            parent: container,
            state: EditorState.create({
              doc: content.path === "B.md" ? "![[A]]" : "Target",
              extensions: [
                markdown({ base: markdownLanguage, extensions: obsidianMarkdown }),
                previewHooks.of(hooks),
                codeFolding(),
                livePreview(),
              ],
            }),
          });
          childViews.push(child);
          return () => child.destroy();
        },
      });
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(cycleRoot.view.dom.querySelector(".cm-lp-embed-message")?.textContent).toBe("Embed cycle stopped.");
      expect(mounted).toBe(1);
    } finally {
      view.destroy();
      parent.remove();
      cycleRoot?.view.destroy();
      cycleRoot?.parent.remove();
      childViews.forEach((child) => child.destroy());
      vi.unstubAllGlobals();
    }
  });

  it("uses the state-backed folding field for Markdown folds", () => {
    const { view, parent } = makeView("# Heading\nbody\n\n## Next\nend");
    try {
      expect(foldCode(view)).toBe(true);
      let count = 0;
      foldedRanges(view.state).between(0, view.state.doc.length, () => {
        count++;
      });
      expect(count).toBe(1);
    } finally {
      view.destroy();
      parent.remove();
    }
  });

  it("provides multi-line marks from state decorations", () => {
    const { view, parent } = makeView("<!-- first\nsecond -->");
    try {
      expect(view.dom.querySelector(".cm-lp-comment")).not.toBeNull();
    } finally {
      view.destroy();
      parent.remove();
    }
  });
});
