// @vitest-environment node
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorSelection, EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { Highlight, previewOf, Wikilink } from "./livePreview";

function stateOf(doc: string, cursor?: number) {
  return EditorState.create({
    doc,
    selection: cursor === undefined ? undefined : EditorSelection.cursor(cursor),
    extensions: markdown({ base: markdownLanguage, extensions: [Wikilink, Highlight] }),
  });
}

/** The text a person sees: hidden syntax removed, widgets as their `text`. */
function seen(doc: string, active: number[] = []): string {
  const state = stateOf(doc);
  const decos = previewOf(state, new Set(active));
  let out = "";
  let pos = 0;
  decos.between(0, doc.length, (from, to, deco) => {
    const widget = deco.spec.widget as { text?: string } | undefined;
    const replaces = deco.spec.widget !== undefined || (from < to && !deco.spec.class && !deco.spec.attributes);
    if (!replaces || from < pos) return;
    out += doc.slice(pos, from) + (widget?.text ?? "");
    pos = to;
  });
  return out + doc.slice(pos);
}

function lineClasses(doc: string, line: number, active: number[] = []): string {
  const state = stateOf(doc);
  const at = state.doc.line(line).from;
  const classes: string[] = [];
  previewOf(state, new Set(active)).between(at, at, (from, _to, deco) => {
    if (from === at && deco.spec.class && deco.point) classes.push(deco.spec.class);
  });
  return classes.join(" ");
}

describe("live preview", () => {
  it("hides heading marks except on the line being edited", () => {
    expect(seen("# Title\ntext")).toBe("Title\ntext");
    expect(seen("# Title\ntext", [1])).toBe("# Title\ntext");
    expect(lineClasses("## Sub", 1)).toContain("cm-lp-h2");
  });

  it("hides emphasis, strikethrough, highlight and inline code marks", () => {
    expect(seen("**bold**, *em*, ~~old~~, ==hi== and `code`")).toBe("bold, em, old, hi and code");
  });

  it("shows links by their text", () => {
    expect(seen("[[Save contract]] [[Notes app|the app]] [docs](Notes%20app.md#Index)")).toBe(
      "Save contract the app docs",
    );
    expect(seen("[docs](a.md)", [1])).toBe("[docs](a.md)");
  });

  it("draws tasks as checkboxes and bullets as dots", () => {
    expect(seen("- [ ] open\n- [x] done\n- plain")).toBe("☐ open\n☑ done\n• plain");
    expect(seen("- [ ] open", [1])).toBe("- [ ] open");
  });

  it("hides quote marks and turns a callout header into its title", () => {
    expect(seen("> quoted\n> more")).toBe("quoted\nmore");
    expect(seen("> [!note] Conflicts\n> body")).toBe("Conflicts\nbody");
    expect(seen("> [!warning]\n> body")).toBe("Warning\nbody");
    expect(lineClasses("> [!tip] T\n> b", 1)).toContain("cm-lp-callout-title");
  });

  it("leaves front matter, code blocks and block ids as written", () => {
    const fm = "---\nstatus: draft\n---\n# Note";
    expect(seen(fm)).toBe("---\nstatus: draft\n---\nNote");
    expect(lineClasses(fm, 2)).toContain("cm-lp-frontmatter");
    expect(seen("```js\nconst a = **b**;\n```")).toBe("```js\nconst a = **b**;\n```");
    expect(seen("A rule. ^save-rule")).toBe("A rule. ^save-rule");
  });

  it("never changes the document", () => {
    const doc = "# T\n- [ ] a\n> [!note]\n[[x|y]] **b**\n---\n";
    const state = stateOf(doc);
    previewOf(state, new Set());
    expect(state.doc.toString()).toBe(doc);
  });
});
