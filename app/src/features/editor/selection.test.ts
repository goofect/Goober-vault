// @vitest-environment jsdom
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";
import { noteEditorExtensions } from "./extensions";

const parent = document.createElement("div");
let view: EditorView | undefined;
afterEach(() => {
  view?.destroy();
  parent.remove();
});

/** The background the browser would draw. jsdom takes the last rule and ignores specificity, which decides here. */
function winningBackground(element: Element): string | undefined {
  const rules = [...document.styleSheets].flatMap((sheet) => [...sheet.cssRules])
    .filter((rule): rule is CSSStyleRule => rule instanceof CSSStyleRule)
    .flatMap((rule) => rule.selectorText.split(",").map((selector) => ({ selector, value: rule.style.background || rule.style.backgroundColor })))
    .filter(({ selector, value }) => value && element.matches(selector));
  const classes = (selector: string) => selector.match(/\./g)?.length ?? 0;
  return rules.sort((a, b) => classes(a.selector) - classes(b.selector)).at(-1)?.value;
}

describe("selected text in a note", () => {
  it("takes its color from the theme, with the keyboard in the note or elsewhere", () => {
    document.body.append(parent);
    view = new EditorView({ parent, state: EditorState.create({ doc: "Alpha", extensions: noteEditorExtensions({ onFollowLink: () => {}, preview: async () => undefined } as never) }) });
    const layer = document.createElement("div");
    layer.className = "cm-selectionLayer";
    const selection = layer.appendChild(document.createElement("div"));
    selection.className = "cm-selectionBackground";
    view.scrollDOM.append(layer);

    view.dom.classList.remove("cm-focused");
    expect(winningBackground(selection)).toBe("var(--text-selection)");
    view.dom.classList.add("cm-focused");
    expect(winningBackground(selection)).toBe("var(--text-selection)");
  });
});
