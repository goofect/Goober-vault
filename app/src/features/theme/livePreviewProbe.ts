import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { noteEditorExtensions } from "../editor/extensions";
import "../../styles/index.css";
import { applyTheme } from "./apply";
import { probeRenderedLineBoxInvariant, type LineBoxProbeAction } from "./lineBoxes";
import type { ThemeLoad } from "../../host";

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
    doc: [
      "# Alpha heading",
      "## Beta heading",
      "### Gamma heading",
      "#### Delta heading",
      "##### Epsilon heading",
      "###### Zeta heading",
      "",
      "Text **strong**, *emphasis*, `code` and [[linked]] words.",
      "",
      "- item one",
      "- [ ] task entry",
      "",
      "Last line.",
    ].join("\n"),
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

async function run(): Promise<void> {
  applyTheme(null);
  const themes = [
    theme("paper", { "--text-size": "14px", "--font-text": "Arial, sans-serif", "--accent": "#2b5b84" }),
    theme("compact", { "--text-size": "11px", "--font-text": "monospace", "--accent": "#536a44" }),
    theme("large", { "--text-size": "17px", "--font-text": "Georgia, serif", "--accent": "#6a4453" }),
  ];
  const actions: LineBoxProbeAction[] = [];
  const lastLine = view.state.doc.line(view.state.doc.lines);
  actions.push({
    action: `cursor to line ${view.state.doc.lines}`,
    run: () => view.dispatch({ selection: { anchor: lastLine.from } }),
  });

  for (const selected of themes) {
    actions.push({
      action: `switch to ${selected.theme_id}`,
      run: () => applyTheme(selected),
    });

    for (let lineNumber = 1; lineNumber <= view.state.doc.lines; lineNumber += 1) {
      const line = view.state.doc.line(lineNumber);
      actions.push({
        action: `${selected.theme_id} cursor to line ${lineNumber}`,
        run: () => view.dispatch({ selection: { anchor: line.from } }),
      });
    }
  }

  const report = await probeRenderedLineBoxInvariant(view.contentDOM, actions, settleLayout);
  output.textContent = JSON.stringify({
    engine: navigator.userAgent,
    measurement: "HTMLElement.getBoundingClientRect().height for each rendered .cm-line",
    baseline: report.baseline,
    results: report.results,
    status: report.status,
  }, null, 2);
  output.dataset.status = report.status;
}

void run().catch((error: unknown) => {
  output.dataset.status = "fail";
  output.textContent = error instanceof Error ? error.stack ?? error.message : String(error);
});
