import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { noteEditorExtensions } from "../editor/extensions";
import "../../styles/index.css";
import { applyTheme } from "./apply";
import { renderedLineBoxHeights } from "./lineBoxes";
import type { ThemeLoad } from "../../host";

type ProbeResult = { action: string; status: "pass" | "fail"; heights: number[] };

const output = document.querySelector<HTMLElement>("#results")
  ?? (() => { throw new Error("The Live Preview probe page is incomplete."); })();
const parent = document.querySelector<HTMLElement>("#editor")
  ?? (() => { throw new Error("The Live Preview probe page is incomplete."); })();

const hooks = {
  onEdit: () => {},
  undo: () => false,
  redo: () => false,
  onSave: () => {},
  onBlur: () => {},
  onFollowLink: () => {},
};
const view = new EditorView({
  state: EditorState.create({
    doc: "# Alpha heading\n\nText **strong** and [[linked]] words.\n\nLast line.",
    extensions: noteEditorExtensions(hooks),
  }),
  parent,
});
view.dom.classList.add("editor");

const theme = (themeId: string, cssVariables: Record<string, string>): ThemeLoad => ({
  theme_id: themeId,
  css_variables: cssVariables,
  diagnostics: [],
});

function settleLayout(): Promise<void> {
  return new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
}

function sameHeights(expected: number[], actual: number[]): boolean {
  return expected.length === actual.length
    && expected.every((height, index) => Math.abs(height - actual[index]!) <= 0.01);
}

async function run(): Promise<void> {
  applyTheme(null);
  await settleLayout();
  const baseline = renderedLineBoxHeights(view.contentDOM);
  const results: ProbeResult[] = [];
  const themes = [
    theme("paper", { "--text-size": "14px", "--font-text": "Arial, sans-serif", "--accent": "#2b5b84" }),
    theme("compact", { "--text-size": "11px", "--font-text": "monospace", "--accent": "#536a44" }),
  ];

  for (const selected of themes) {
    applyTheme(selected, { typography: true });
    await settleLayout();
    const afterSwitch = renderedLineBoxHeights(view.contentDOM);
    results.push({
      action: `switch to ${selected.theme_id}`,
      status: sameHeights(baseline, afterSwitch) ? "pass" : "fail",
      heights: afterSwitch,
    });

    for (let lineNumber = 1; lineNumber <= view.state.doc.lines; lineNumber += 1) {
      const line = view.state.doc.line(lineNumber);
      view.dispatch({ selection: { anchor: line.from } });
      await settleLayout();
      const afterCursorMove = renderedLineBoxHeights(view.contentDOM);
      results.push({
        action: `${selected.theme_id} cursor to line ${lineNumber}`,
        status: sameHeights(baseline, afterCursorMove) ? "pass" : "fail",
        heights: afterCursorMove,
      });
    }
  }

  const failed = results.some((result) => result.status === "fail");
  output.textContent = JSON.stringify({
    engine: navigator.userAgent,
    measurement: "HTMLElement.getBoundingClientRect().height for each rendered .cm-line",
    baseline,
    results,
    status: failed ? "fail" : "pass",
  }, null, 2);
  output.dataset.status = failed ? "fail" : "pass";
}

void run().catch((error: unknown) => {
  output.dataset.status = "fail";
  output.textContent = error instanceof Error ? error.stack ?? error.message : String(error);
});
