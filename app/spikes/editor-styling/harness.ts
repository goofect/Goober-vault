// W2a.2 / D102. Not shipped: exercises the production CodeMirror extension in a standalone page.
import { autocompletion, startCompletion } from "@codemirror/autocomplete";
import { EditorSelection, EditorState, StateField } from "@codemirror/state";
import {
  Decoration,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  lineNumbers,
  type DecorationSet,
} from "@codemirror/view";
import { noteEditorExtensions, type EditorHooks } from "../../src/features/editor/extensions";
import "./probe.css";

type Status = "pass" | "fail" | "not run";
type ProbeResult = { criterion: string; status: Status; note: string; evidence?: unknown };

const output = document.querySelector<HTMLElement>("#results")!;
const root = document.documentElement;
const requestedTheme = new URLSearchParams(location.search).get("theme");
if (requestedTheme === "light" || requestedTheme === "dark") root.dataset.theme = requestedTheme;
const results: ProbeResult[] = [];
const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
output.textContent = "Creating CodeMirror views…";

function record(criterion: string, passed: boolean, note: string, evidence?: unknown) {
  results.push({ criterion, status: passed ? "pass" : "fail", note, evidence });
}

function resolveToken(element: Element, property: string, token: string): string {
  const probe = document.createElement("span");
  probe.style.setProperty(property, `var(--${token})`);
  element.append(probe);
  const value = getComputedStyle(probe).getPropertyValue(property).trim();
  probe.remove();
  return value;
}

function setDecorations(state: EditorState): DecorationSet {
  const firstLine = state.doc.line(1);
  const activeLine = state.doc.line(2);
  const end = Math.min(firstLine.to, firstLine.from + 5);
  return Decoration.set([
    Decoration.mark({ class: "probe-mark-decoration probe-layer-target" }).range(firstLine.from, end),
    Decoration.line({ class: "probe-line-decoration" }).range(activeLine.from),
  ]);
}

const probeDecorations = StateField.define<DecorationSet>({
  create: setDecorations,
  update(decorations, transaction) {
    return transaction.docChanged ? setDecorations(transaction.state) : decorations;
  },
  provide: (field) => EditorView.decorations.from(field),
});

const hooks: EditorHooks = {
  onEdit: () => {},
  undo: () => false,
  redo: () => false,
  onSave: () => {},
  onBlur: () => {},
  onFollowLink: () => {},
};

const routeTheme = EditorView.theme({
  ".cm-gutters": {
    backgroundColor: "var(--surface-elevated)",
    color: "var(--text-secondary)",
    borderColor: "var(--border-subtle)",
  },
  ".cm-gutterElement": {
    fontFamily: "var(--font-code)",
    fontSize: "var(--code-size)",
  },
  ".cm-line.cm-activeLine": { backgroundColor: "var(--surface-overlay)" },
});

const completions = autocompletion({
  activateOnTyping: false,
  override: [({ pos }) => ({
    from: pos,
    options: [
      { label: "Alpha", type: "text" },
      { label: "Bravo", type: "text" },
    ],
  })],
});

function makeState(lineCount: number, selected: boolean): EditorState {
  const lines = ["Alpha entry with a marker", "Selected token for completion"];
  while (lines.length < lineCount) lines.push("entry item with a semantic token");
  const doc = lines.join("\n");
  const secondLineStart = lines[0].length + 1;
  return EditorState.create({
    doc,
    selection: selected
      ? EditorSelection.range(secondLineStart, secondLineStart + "Selected".length)
      : EditorSelection.cursor(secondLineStart + "Selected ".length),
    extensions: [
      ...noteEditorExtensions(hooks),
      lineNumbers(),
      highlightActiveLine(),
      highlightActiveLineGutter(),
      routeTheme,
      completions,
      probeDecorations,
    ],
  });
}

const shortView = new EditorView({
  parent: document.querySelector<HTMLElement>("#editor-100")!,
  state: makeState(100, false),
});
const longView = new EditorView({
  parent: document.querySelector<HTMLElement>("#editor-10000")!,
  state: makeState(10_000, true),
});
const scopeView = new EditorView({
  parent: document.querySelector<HTMLElement>("#editor-scope")!,
  state: makeState(8, false),
});
const views = [shortView, longView, scopeView];
output.textContent = "Running styling checks…";

async function run() {
  shortView.focus();
  startCompletion(shortView);
  await wait(100);
  await wait(50);
  await wait(50);

  const builtInWhiteSpace = getComputedStyle(shortView.contentDOM).whiteSpace;
  const layerTarget = shortView.dom.querySelector<HTMLElement>(".probe-layer-target")!;
  const layerTargetColor = getComputedStyle(layerTarget).color;
  const expectedOverrideColor = resolveToken(layerTarget, "color", "accent");
  record(
    "1. Layer precedence",
    builtInWhiteSpace === "break-spaces" && layerTargetColor === expectedOverrideColor,
    `CodeMirror lineWrapping sets .cm-content white-space=${builtInWhiteSpace}; app-class color=${layerTargetColor}, expected user-override=${expectedOverrideColor}.`,
    { builtInWhiteSpace, layerTargetColor, expectedOverrideColor },
  );

  const editorColor = getComputedStyle(shortView.dom).color;
  const editorBackground = getComputedStyle(shortView.dom).backgroundColor;
  const scrollerStyle = getComputedStyle(shortView.scrollDOM);
  const gutters = shortView.dom.querySelector<HTMLElement>(".cm-gutters");
  const cursor = shortView.dom.querySelector<HTMLElement>(".cm-cursor");
  const selection = longView.dom.querySelector<HTMLElement>(".cm-selectionBackground");
  const activeLine = shortView.dom.querySelector<HTMLElement>(".cm-activeLine");
  const completion = document.querySelector<HTMLElement>(".cm-tooltip-autocomplete");
  const lineMark = shortView.dom.querySelector<HTMLElement>(".probe-line-decoration");
  const textMark = shortView.dom.querySelector<HTMLElement>(".probe-mark-decoration");
  const scopedText = getComputedStyle(scopeView.dom).color;
  const scopedBackground = getComputedStyle(scopeView.dom).backgroundColor;
  const expectedScopedText = resolveToken(document.querySelector("#pane-local")!, "color", "text-primary");
  const expectedScopedBackground = resolveToken(document.querySelector("#pane-local")!, "background-color", "surface-base");
  const globalPane = document.querySelector("#pane-global")!;
  const expectedEditorColor = resolveToken(globalPane, "color", "text-primary");
  const expectedEditorBackground = resolveToken(globalPane, "background-color", "surface-base");
  const expectedEditorFontSize = resolveToken(globalPane, "font-size", "text-size");
  const expectedScrollerFont = resolveToken(globalPane, "font-family", "font-text");
  const expectedScrollerLineHeight = resolveToken(globalPane, "line-height", "line-height");
  const expectedGutterColor = resolveToken(globalPane, "color", "text-secondary");
  const expectedGutterBackground = resolveToken(globalPane, "background-color", "surface-elevated");
  const expectedCursorColor = resolveToken(globalPane, "color", "text-primary");
  const expectedSelectionBackground = resolveToken(globalPane, "background-color", "selection");
  const expectedActiveLineBackground = resolveToken(globalPane, "background-color", "surface-overlay");
  const expectedCompletionColor = resolveToken(globalPane, "color", "text-primary");
  const expectedCompletionBackground = resolveToken(globalPane, "background-color", "surface-elevated");
  const styleEvidence = {
    editorColor,
    expectedEditorColor,
    editorBackground,
    expectedEditorBackground,
    editorFontSize: getComputedStyle(shortView.dom).fontSize,
    expectedEditorFontSize,
    scrollerFont: scrollerStyle.fontFamily,
    expectedScrollerFont,
    scrollerLineHeight: scrollerStyle.lineHeight,
    expectedScrollerLineHeight,
    gutterColor: gutters ? getComputedStyle(gutters).color : null,
    expectedGutterColor,
    gutterBackground: gutters ? getComputedStyle(gutters).backgroundColor : null,
    expectedGutterBackground,
    cursorColor: cursor ? getComputedStyle(cursor).borderLeftColor : null,
    expectedCursorColor,
    selectionBackground: selection ? getComputedStyle(selection).backgroundColor : null,
    expectedSelectionBackground,
    activeLineBackground: activeLine ? getComputedStyle(activeLine).backgroundColor : null,
    expectedActiveLineBackground,
    completionColor: completion ? getComputedStyle(completion).color : null,
    expectedCompletionColor,
    completionBackground: completion ? getComputedStyle(completion).backgroundColor : null,
    expectedCompletionBackground,
    lineOutline: lineMark ? getComputedStyle(lineMark).outlineStyle : null,
    lineBackground: lineMark ? getComputedStyle(lineMark).backgroundColor : null,
    markDecoration: textMark ? getComputedStyle(textMark).textDecorationLine : null,
    scopedText,
    expectedScopedText,
    scopedBackground,
    expectedScopedBackground,
  };
  const hasCoreParts = Boolean(gutters && cursor && selection && activeLine && completion && lineMark && textMark);
  const tokenReach =
    editorColor === expectedEditorColor && editorBackground === expectedEditorBackground &&
    getComputedStyle(shortView.dom).fontSize === expectedEditorFontSize &&
    scrollerStyle.fontFamily === expectedScrollerFont && scrollerStyle.lineHeight === expectedScrollerLineHeight &&
    styleEvidence.gutterColor === expectedGutterColor &&
    styleEvidence.gutterBackground === expectedGutterBackground &&
    styleEvidence.cursorColor === expectedCursorColor &&
    styleEvidence.selectionBackground === expectedSelectionBackground &&
    styleEvidence.activeLineBackground === expectedActiveLineBackground &&
    styleEvidence.completionColor === expectedCompletionColor &&
    styleEvidence.completionBackground === expectedCompletionBackground;
  record(
    "2. Reach of custom properties",
    hasCoreParts && tokenReach,
    `Production extension styles the editor, cursor, selection, and completion; the probe-only theme extension supplies gutters and active-line styling. Parts present=${hasCoreParts}; token reach=${tokenReach}.`,
    styleEvidence,
  );

  const beforeStates = views.map((view) => view.state);
  const styleMutations: Array<{ tag: string; className: string; oldStyle: string | null; newStyle: string | null; changedProperties: string[]; styleKeys: string[]; insideLine: boolean }> = [];
  const observer = new MutationObserver((records) => {
    styleMutations.push(...records.map((record) => {
      const target = record.target as HTMLElement;
      const before = new Map((record.oldValue ?? "").split(";").map((item) => item.trim()).filter(Boolean).map((item) => {
        const index = item.indexOf(":");
        return [item.slice(0, index).trim().toLowerCase(), item.slice(index + 1).trim()] as const;
      }));
      const newStyle = target.getAttribute("style");
      const after = new Map((newStyle ?? "").split(";").map((item) => item.trim()).filter(Boolean).map((item) => {
        const index = item.indexOf(":");
        return [item.slice(0, index).trim().toLowerCase(), item.slice(index + 1).trim()] as const;
      }));
      const changedProperties = [...new Set([...before.keys(), ...after.keys()])]
        .filter((property) => before.get(property) !== after.get(property));
      return {
        tag: target.tagName,
        className: target.className?.toString() ?? "",
        oldStyle: record.oldValue,
        newStyle,
        changedProperties,
        styleKeys: Array.from({ length: target.style.length }, (_, index) => target.style.item(index)),
        insideLine: target instanceof Element && target.closest(".cm-line") !== null,
      };
    }));
  });
  for (const view of views) {
    observer.observe(view.dom, { subtree: true, attributes: true, attributeOldValue: true, attributeFilter: ["style"] });
  }
  const timing: Record<string, number> = {};
  for (const [name, view] of [["100 lines", shortView], ["10,000 lines", longView]] as const) {
    const started = performance.now();
    root.dataset.theme = root.dataset.theme === "dark" ? "light" : "dark";
    root.dataset.density = root.dataset.density === "compact" ? "" : "compact";
    getComputedStyle(view.dom).color;
    getComputedStyle(view.scrollDOM).lineHeight;
    await wait(50);
    timing[name] = Math.round((performance.now() - started) * 1000) / 1000;
  }
  await wait(50);
  observer.disconnect();
  const stateStable = views.every((view, index) => view.state === beforeStates[index]);
  // Inspect the live CSSStyleDeclaration after delivery; D23 separately permits CM6's transient .cm-content height measurement writes.
  const allowedContentStyleKeys = new Set(["padding-top", "padding-bottom", "min-height", "tab-size", "height"]);
  const contentMutations = styleMutations.filter((mutation) => mutation.className.split(/\s+/).includes("cm-content"));
  const contentKeysAllowed = contentMutations.every((mutation) => mutation.styleKeys.every((property) => allowedContentStyleKeys.has(property)));
  const cmLineStyleMutations = styleMutations.filter((mutation) => mutation.insideLine);
  const otherEditorStyleMutations = styleMutations.filter((mutation) => !contentMutations.includes(mutation) && !mutation.insideLine);
  const switchingClean =
    stateStable && contentKeysAllowed && cmLineStyleMutations.length === 0 && otherEditorStyleMutations.length === 0;
  results.push({
    criterion: "3. Switching without app writes",
    status: switchingClean ? "pass" : "fail",
    note: `Root attrs restyled both views; state stable=${stateStable}, .cm-content keys allowed=${contentKeysAllowed}, .cm-line descendant style mutations=${cmLineStyleMutations.length}, other editor style mutations=${otherEditorStyleMutations.length}. CDP recalculation counts are in docs/spikes/editor-styling.md.`,
    evidence: { timingMs: timing, stateStable, allowedContentStyleKeys: [...allowedContentStyleKeys], contentMutations, cmLineStyleMutations, otherEditorStyleMutations, styleRecalculationCount: "see spike report" },
  });

  const lineStyles = lineMark ? getComputedStyle(lineMark) : null;
  const markStyles = textMark ? getComputedStyle(textMark) : null;
  const expectedActiveLine = resolveToken(document.querySelector("#pane-global")!, "background-color", "surface-overlay");
  const decorationsWork = Boolean(
    lineStyles && lineStyles.outlineStyle === "solid" &&
    lineStyles.backgroundColor === expectedActiveLine &&
    markStyles && markStyles.textDecorationLine.includes("underline"),
  );
  record(
    "4. App classes on decorations",
    decorationsWork,
    `Probe line and mark decorations use app classes; CodeMirror-provided active-line background stays owned by the theme-extension route.`,
    {
      outlineStyle: lineStyles?.outlineStyle ?? null,
      markTextDecoration: markStyles?.textDecorationLine ?? null,
      activeLineBackground: activeLine ? getComputedStyle(activeLine).backgroundColor : null,
      decorationLineBackground: lineStyles?.backgroundColor ?? null,
      expectedActiveLineBackground: expectedActiveLine,
      route: "app classes in @layer editor; conflicting active-line background through EditorView.theme",
    },
  );

  const scopeWorks = scopedText === expectedScopedText && scopedBackground === expectedScopedBackground;
  record(
    "5. Pane-root scope",
    scopeWorks,
    `A local .pane-root token set reaches its editor; nested-transclusion scope is deferred to W2b as specified.`,
    { scopedText, expectedScopedText, scopedBackground, expectedScopedBackground },
  );

  output.textContent = JSON.stringify({
    userAgent: navigator.userAgent,
    webview: "__TAURI_INTERNALS__" in window ? "Tauri embedded WebView" : "standalone browser",
    results,
    note: "CodeMirror-owned .cm-content viewport-measurement writes are reported separately from app-originated inline writes; CDP traces are in docs/spikes/editor-styling.md.",
  }, null, 2);
}

void run()
  .catch((error: unknown) => {
    output.textContent = `${error instanceof Error ? error.stack ?? error.message : String(error)}\n` + JSON.stringify(results, null, 2);
  })
  // Served by spikes/stage-4/vite.config.ts; any other server ignores it.
  .then(() => fetch("/__spike/results?name=editor-styling", { method: "POST", body: output.textContent }));
