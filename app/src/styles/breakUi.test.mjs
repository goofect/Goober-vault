// @vitest-environment jsdom
// Worst-case data for the shell: the stylesheets keep long names, paths and messages from
// clipping, squeezing badges or hiding the rest of the bar. The component side lives in
// src/features/breakUi.test.tsx.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("stylesheets", () => {
  const css = (name) => readFileSync(`src/styles/${name}`, "utf8");
  const rule = (source, selector) => {
    const at = source.search(new RegExp(`(^|\\n)\\s*${selector.replace(/[.[\]]/g, "\\$&")} \\{`));
    expect(at, `${selector} rule exists`).toBeGreaterThanOrEqual(0);
    return source.slice(at, source.indexOf("}", at));
  };

  it("lets the status bar wrap and its long messages break instead of clipping", () => {
    const components = css("components.css");
    const bar = rule(components, '[data-part="statusbar"]');
    expect(bar).toContain("flex-wrap");
    expect(bar).not.toContain("overflow-hidden");
    expect(bar).not.toContain("whitespace-nowrap");
    expect(components).toMatch(/\[data-part="statusbar"\] > span:not\(\[data-part="status-spacer"\]\) \{[^}]*overflow-wrap: anywhere/);
  });

  it("shortens the folders of the breadcrumb before the note's own name", () => {
    const editor = css("editor.css");
    expect(rule(editor, ".editor-crumb")).toMatch(/flex: 0 100 auto/);
    expect(rule(editor, ".editor-crumb-current")).toMatch(/flex: 0 1 auto/);
  });

  it("keeps badges, counts and shortcuts from being squeezed by long text", () => {
    expect(rule(css("editor.css"), ".backlink-lines")).toContain("shrink-0");
    expect(rule(css("components.css"), ".tag-count")).toContain("shrink-0");
    expect(css("components.css")).toMatch(/\[data-part="palette-option"\] kbd \{[^}]*flex-shrink: 0/);
  });

  it("caps a dock tab so one long panel name cannot push the others away", () => {
    expect(css("workspace.css")).toMatch(/\.dv-tabs-container \.dv-tab \{ max-width:/);
  });
});
