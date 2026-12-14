// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
// @ts-expect-error Vitest provides Node's built-in filesystem module at test runtime.
import { readFileSync } from "node:fs";
import { CANVAS_CARD_SCOPE_ID, VIEW_BLOCK_SCOPE_ID } from "./scope";

const editorCss = readFileSync("src/styles/editor.css", "utf8");
const canvasCss = readFileSync("src/features/canvas/canvas.css", "utf8");

function fallbackSelector(scopeId: string, target: string, subject = target): string {
  const root = `[data-scope-id="${scopeId}"]`;
  return `${root} ${target}:not(${root} [data-scope-id]:not(${root}) ${subject})`;
}

function actualFallbackSelector(css: string, scopeId: string, target: string): string {
  const prefix = `[data-scope-id="${scopeId}"] `;
  const rule = css.split(/\r?\n/).find((line) => line.trimStart().startsWith(prefix) && line.includes(`${target}:not(`));
  if (!rule) throw new Error(`Missing fallback selector for ${target}`);
  return rule.slice(0, rule.indexOf(" {")).trim();
}

afterEach(() => {
  document.body.replaceChildren();
});

describe("view block and canvas CSS scopes", () => {
  it("uses @scope and a nested-boundary attribute fallback for both components", () => {
    expect(editorCss).toContain(`@scope ([data-scope-id="${VIEW_BLOCK_SCOPE_ID}"]) to ([data-scope-id])`);
    expect(canvasCss).toContain(`@scope ([data-scope-id="${CANVAS_CARD_SCOPE_ID}"]) to ([data-scope-id])`);
    for (const [target, subject] of [
      [".cm-lp-view-block-label", ".cm-lp-view-block-label"],
      [".cm-lp-view-block-content", ".cm-lp-view-block-content"],
      [".cm-lp-view-block-content .view-block-body", ".view-block-body"],
      [".cm-lp-view-block-content .view-block-message", ".view-block-message"],
      [".view-block-header", ".view-block-header"],
      [".view-block-caption", ".view-block-caption"],
      [".view-block-info", ".view-block-info"],
      [".view-block-save", ".view-block-save"],
      [".view-block-save-status", ".view-block-save-status"],
      [".view-block-static-table", ".view-block-static-table"],
      [".view-block-static-table :is(th, td)", ":is(th, td)"],
      [".view-block-static-list", ".view-block-static-list"],
      [".view-block-more", ".view-block-more"],
    ]) {
      expect(editorCss).toContain(fallbackSelector(VIEW_BLOCK_SCOPE_ID, target, subject));
    }
    expect(editorCss).toContain(`.cm-lp-view-block-static[data-scope-id="${VIEW_BLOCK_SCOPE_ID}"]`);
    for (const target of [
      ".spatial-canvas-card-title",
      ".spatial-canvas-card-body",
      ".spatial-canvas-card-session:focus-visible",
      ".spatial-canvas-card-text",
    ]) {
      expect(canvasCss).toContain(fallbackSelector(CANVAS_CARD_SCOPE_ID, target));
    }
  });

  it("keeps fallback descendants inside their nearest view-block scope", () => {
    const outer = document.createElement("article");
    outer.dataset.scopeId = VIEW_BLOCK_SCOPE_ID;
    const outerLabel = document.createElement("span");
    outerLabel.className = "cm-lp-view-block-label";
    const nested = document.createElement("article");
    nested.dataset.scopeId = CANVAS_CARD_SCOPE_ID;
    const nestedLabel = document.createElement("span");
    nestedLabel.className = "cm-lp-view-block-label";
    nested.append(nestedLabel);
    outer.append(outerLabel, nested);
    document.body.append(outer);

    const fallback = actualFallbackSelector(editorCss, VIEW_BLOCK_SCOPE_ID, ".cm-lp-view-block-label");
    expect([...document.querySelectorAll(fallback)]).toEqual([outerLabel]);
  });

  it("keeps fallback card descendants inside their nearest canvas-card scope", () => {
    const outer = document.createElement("article");
    outer.dataset.scopeId = CANVAS_CARD_SCOPE_ID;
    const outerTitle = document.createElement("span");
    outerTitle.className = "spatial-canvas-card-title";
    const nested = document.createElement("article");
    nested.dataset.scopeId = VIEW_BLOCK_SCOPE_ID;
    const nestedTitle = document.createElement("span");
    nestedTitle.className = "spatial-canvas-card-title";
    nested.append(nestedTitle);
    outer.append(outerTitle, nested);
    document.body.append(outer);

    const fallback = actualFallbackSelector(canvasCss, CANVAS_CARD_SCOPE_ID, ".spatial-canvas-card-title");
    expect([...document.querySelectorAll(fallback)]).toEqual([outerTitle]);
  });

  it("styles nested instances of the same scope without leaking through a different scope", () => {
    const outer = document.createElement("article");
    outer.dataset.scopeId = VIEW_BLOCK_SCOPE_ID;
    const outerContent = document.createElement("section");
    outerContent.className = "cm-lp-view-block-content";
    const outerBody = document.createElement("div");
    outerBody.className = "view-block-body";
    outerBody.textContent = "項目 🗺️";

    const nestedView = document.createElement("article");
    nestedView.dataset.scopeId = VIEW_BLOCK_SCOPE_ID;
    const nestedContent = document.createElement("section");
    nestedContent.className = "cm-lp-view-block-content";
    const nestedBody = document.createElement("div");
    nestedBody.className = "view-block-body";
    nestedBody.textContent = "項目 🗺️";
    nestedContent.append(nestedBody);
    nestedView.append(nestedContent);

    const nestedCanvasCard = document.createElement("article");
    nestedCanvasCard.dataset.scopeId = CANVAS_CARD_SCOPE_ID;
    const nestedCanvasBody = document.createElement("div");
    nestedCanvasBody.className = "view-block-body";
    nestedCanvasCard.append(nestedCanvasBody);

    outerContent.append(outerBody, nestedView, nestedCanvasCard);
    outer.append(outerContent);
    document.body.append(outer);

    const fallback = actualFallbackSelector(
      editorCss,
      VIEW_BLOCK_SCOPE_ID,
      ".cm-lp-view-block-content .view-block-body",
    );
    expect([...document.querySelectorAll(fallback)]).toEqual([outerBody, nestedBody]);
  });

  it("does not match unscoped targets when no scope roots are present", () => {
    const fallback = actualFallbackSelector(editorCss, VIEW_BLOCK_SCOPE_ID, ".cm-lp-view-block-label");
    expect(document.querySelectorAll(fallback)).toHaveLength(0);

    const label = document.createElement("span");
    label.className = "cm-lp-view-block-label";
    label.textContent = "項目 🗺️";
    document.body.append(label);

    expect(document.querySelectorAll(fallback)).toHaveLength(0);
  });
});
