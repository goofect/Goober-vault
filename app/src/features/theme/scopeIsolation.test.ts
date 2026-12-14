// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
// @ts-expect-error Vitest provides Node's built-in filesystem module at test runtime.
import { readFileSync } from "node:fs";
import { CANVAS_CARD_SCOPE_ID, VIEW_BLOCK_SCOPE_ID } from "./scope";

const editorCss = readFileSync("src/styles/editor.css", "utf8");
const canvasCss = readFileSync("src/features/canvas/canvas.css", "utf8");

function fallbackSelector(scopeId: string, target: string): string {
  const root = `[data-scope-id="${scopeId}"]`;
  return `${root} ${target}:not(${root} [data-scope-id] ${target})`;
}

afterEach(() => {
  document.body.replaceChildren();
});

describe("view block and canvas CSS scopes", () => {
  it("uses @scope and a nested-boundary attribute fallback for both components", () => {
    expect(editorCss).toContain(`@scope ([data-scope-id="${VIEW_BLOCK_SCOPE_ID}"]) to ([data-scope-id])`);
    expect(canvasCss).toContain(`@scope ([data-scope-id="${CANVAS_CARD_SCOPE_ID}"]) to ([data-scope-id])`);
    for (const target of [
      ".cm-lp-view-block-label",
      ".cm-lp-view-block-content",
      ".cm-lp-view-block-content .view-block-body",
      ".cm-lp-view-block-content .view-block-message",
      ".view-block-header",
      ".view-block-caption",
      ".view-block-info",
      ".view-block-save",
      ".view-block-save-status",
      ".view-block-static-table",
      ".view-block-static-table :is(th, td)",
      ".view-block-static-list",
      ".view-block-more",
    ]) {
      expect(editorCss).toContain(fallbackSelector(VIEW_BLOCK_SCOPE_ID, target));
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

    const fallback = fallbackSelector(VIEW_BLOCK_SCOPE_ID, ".cm-lp-view-block-label");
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

    const fallback = fallbackSelector(CANVAS_CARD_SCOPE_ID, ".spatial-canvas-card-title");
    expect([...document.querySelectorAll(fallback)]).toEqual([outerTitle]);
  });
});
