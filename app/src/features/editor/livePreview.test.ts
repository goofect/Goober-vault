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

/** The text a person sees with the cursor at `cursor` (none: no cursor in the note):
 *  hidden syntax removed, widgets as their `text`. */
function seen(doc: string, cursor?: number): string {
  const state = stateOf(doc);
  const decos = previewOf(state, cursor === undefined ? [] : [{ from: cursor, to: cursor }]);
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

function lineClasses(doc: string, line: number): string {
  const state = stateOf(doc);
  const at = state.doc.line(line).from;
  const classes: string[] = [];
  previewOf(state, []).between(at, at, (from, _to, deco) => {
    if (from === at && deco.spec.class && deco.point) classes.push(deco.spec.class);
  });
  return classes.join(" ");
}

describe("live preview", () => {
  it("shows a heading's marks only while the cursor is in the heading", () => {
    expect(seen("# Title\ntext")).toBe("Title\ntext");
    expect(seen("# Title\ntext", 4)).toBe("# Title\ntext");
    expect(seen("# Title\ntext", 9)).toBe("Title\ntext");
    expect(lineClasses("## Sub", 1)).toContain("cm-lp-h2");
  });

  it("hides emphasis, strikethrough, highlight and inline code marks", () => {
    expect(seen("**bold**, *em*, ~~old~~, ==hi== and `code`")).toBe("bold, em, old, hi and code");
  });

  it("shows only the syntax of the element the cursor is in, not the whole line", () => {
    const doc = "**bold** and *em* and [[Note|alias]]";
    expect(seen(doc, 4)).toBe("**bold** and em and alias"); // inside "bold"
    expect(seen(doc, 15)).toBe("bold and *em* and alias"); // inside "em"
    expect(seen(doc, 30)).toBe("bold and em and [[Note|alias]]"); // inside the link
    expect(seen(doc, 10)).toBe("bold and em and alias"); // in plain text between them
    expect(seen(doc, 8)).toBe("**bold** and em and alias"); // right after the closing **
  });

  it("shows links by their text", () => {
    expect(seen("[[Save contract]] [[Notes app|the app]] [docs](Notes%20app.md#Index)")).toBe(
      "Save contract the app docs",
    );
    expect(seen("[docs](a.md)", 2)).toBe("[docs](a.md)");
  });

  it("draws tasks as checkboxes and bullets as dots", () => {
    expect(seen("- [ ] open\n- [x] done\n- plain")).toBe("☐ open\n☑ done\n• plain");
    expect(seen("- [ ] open", 3)).toBe("- [ ] open");
    expect(seen("- [ ] open", 8)).toBe("☐ open"); // in the task's text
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
    previewOf(state, []);
    expect(state.doc.toString()).toBe(doc);
  });
});
