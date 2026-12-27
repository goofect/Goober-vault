// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (name) => readFileSync(new URL(name, import.meta.url), "utf8");
const css = read("./workspace.css");

describe("a layout that hides the note bar", () => {
  const selector = /^\s*(\[data-part="shell"\]\[data-note-bar="hidden"\].*?) \{ display: none; \}/m.exec(css)?.[1];
  const hidden = (inside) => {
    document.body.innerHTML = `<div data-part="shell" data-note-bar="hidden"><header class="editor-bar">${inside}</header></div>`;
    return document.querySelector(".editor-bar").matches(selector);
  };

  it("hides it while there is nothing to act on", () => {
    expect(selector).toBeTruthy();
    expect(hidden(`<span class="editor-status" data-state="saved"></span>`)).toBe(true);
  });

  it("brings it back while it holds something to act on", () => {
    for (const state of ["read_only", "error", "conflict"]) expect(hidden(`<span data-state="${state}"></span>`)).toBe(false);
    expect(hidden(`<span data-collab="waiting"></span>`)).toBe(false);
    expect(hidden(`<span class="editor-notice"></span>`)).toBe(false);
  });
});
