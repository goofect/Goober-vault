import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const source = (path) => readFileSync(path, "utf8");

const hooks = [
  ["workbench", "src/App.tsx", /data-part="workbench"/],
  ["titlebar", "src/features/editor/Editor.tsx", /data-part="titlebar"/],
  ["sidebar", "src/features/sidebar/Sidebar.tsx", /data-part="sidebar"/],
  ["dock", "src/features/workspace/DockArea.tsx", /data-part="dock"/],
  ["pane", "src/features/workspace/Workspace.tsx", /dataset\.part\s*=\s*"pane"/],
  ["tab", "src/features/workspace/DockArea.tsx", /dataset\.part\s*=\s*"tab"/],
  ["statusbar", "src/features/metrics/StatusBar.tsx", /data-part="statusbar"/],
  ["palette", "src/features/commands/CommandPalette.tsx", /data-part="palette"/],
  ["editor", "src/features/editor/Editor.tsx", /data-part="editor"/],
];

const way = ["visibility", "opacity", "pointer-events", "filter", "clip-path", "transform"];
const protectedRules = [
  {
    name: "display of the document entry points and the open palette",
    file: "src/styles/workspace.css",
    layer: "shell",
    selector: /:is\(:root, body, \[data-part="palette"\]\[open\]\)\s*\{([^}]*)\}/,
    properties: ["display"],
  },
  {
    name: "display of the workbench root",
    file: "src/styles/workspace.css",
    layer: "shell",
    selector: /\[data-part="workbench"\]\s*\{([^}]*)\}/,
    properties: ["display"],
  },
  {
    name: "the way in on :root, body, the workbench root, and the open palette",
    file: "src/styles/workspace.css",
    layer: "shell",
    selector: /:is\(:root, body, \[data-part="workbench"\], \[data-part="palette"\]\[open\]\)\s*\{([^}]*)\}/,
    properties: way,
  },
  {
    name: "editor lines",
    file: "src/styles/workspace.css",
    layer: "editor",
    selector: /\.cm-editor \.cm-line\s*\{([^}]*)\}/,
    properties: ["line-height", "padding-block", "margin-block", "height", "min-height", "max-height"],
  },
  {
    name: "heading lines",
    file: "src/styles/workspace.css",
    layer: "editor",
    selector: /\.cm-editor \.cm-line\.cm-lp-heading\s*\{([^}]*)\}/,
    properties: ["line-height", "padding-block"],
  },
  {
    name: "inline syntax markers",
    file: "src/styles/workspace.css",
    layer: "editor",
    selector: /\.cm-editor \.cm-line span\[class\*="tok-"\]\s*\{([^}]*)\}/,
    properties: ["line-height"],
  },
];

describe("free-form CSS hooks", () => {
  it.each(hooks)("exposes the $0 hook on its app element", (name, path, pattern) => {
    expect(source(path)).toMatch(pattern);
  });

  it("publishes scoped isolation hooks for view blocks and canvas cards", () => {
    expect(source("src/features/editor/livePreview.ts")).toMatch(/box\.dataset\.scopeId\s*=\s*VIEW_BLOCK_SCOPE_ID/);
    expect(source("src/features/canvas/CanvasPanel.tsx")).toMatch(/data-scope-id=\{CANVAS_CARD_SCOPE_ID\}/);
  });

  it("keeps theme and density selectors on the document root", () => {
    expect(source("src/features/theme/apply.ts")).toMatch(/root\.setAttribute\("data-theme",\s*theme\.theme_id\)/);
    expect(source("src/commands.ts")).toMatch(/root\.dataset\.density\s*=/);
  });
});

describe("free-form CSS protected cascade rules", () => {
  const index = source("src/styles/index.css");
  const layerOrder = index.match(/@layer\s+([^;]+);/)?.[1].split(",").map((layer) => layer.trim()) ?? [];

  it("declares the user override layer after the protected app layers", () => {
    expect(layerOrder).toEqual(["reset", "tokens", "shell", "editor", "plugin", "user-override"]);
    expect(index).toContain('@import "./components.css" layer(shell);');
    expect(index).toContain('@import "./editor.css" layer(editor);');
  });

  it.each(protectedRules)("makes $name defeat a later important user rule", ({ file, layer, selector, properties }) => {
    const text = source(file);
    const found = text.match(selector);
    const declarations = found?.[1] ?? "";
    expect(declarations).not.toBe("");
    // The rule sits inside the named app layer, which is declared before user-override.
    const layers = [...text.slice(0, found.index).matchAll(/@layer (\w+) \{/g)];
    expect(layers.at(-1)?.[1]).toBe(layer);

    const protectedLayer = layerOrder.indexOf(layer);
    const overrideLayer = layerOrder.indexOf("user-override");
    expect(protectedLayer).toBeGreaterThanOrEqual(0);
    expect(overrideLayer).toBeGreaterThan(protectedLayer);
    for (const property of properties) {
      expect(declarations).toMatch(new RegExp(`(?:^|;)\\s*${property}\\s*:[^;]*!important\\s*(?:;|$)`));
      // For important declarations, CSS reverses layer order, so the earlier
      // protected layer outranks the later user-override layer.
      expect(-protectedLayer).toBeGreaterThan(-overrideLayer);
    }
  });
});

describe("free-form CSS style tag hook", () => {
  it("writes data-style from visual rule tags and nothing when there are none", () => {
    expect(source("src/features/views/QueryTable.tsx")).toMatch(/data-style=\{ruleStyleTags\(/);
    expect(source("src/features/rules/styleTokens.ts")).toMatch(/return tags\.length \? tags\.join\(" "\) : undefined/);
  });
});
