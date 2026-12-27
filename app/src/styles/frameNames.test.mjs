// The window's frame and overlays are named by data attributes, never by class names (REQ-WRK-65).
import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const FRAME = [
  "App.tsx",
  "features/commands/CommandPalette.tsx",
  "features/file-tree/ContextMenu.tsx",
  "features/icons/tooltip.ts",
  "features/metrics/StatusBar.tsx",
  "features/workspace/ActiveLayoutSelect.tsx",
  "features/workspace/ButtonsPanel.tsx",
  "features/workspace/DockArea.tsx",
  "features/workspace/FloatingPieces.tsx",
  "features/workspace/Pieces.tsx",
  "features/workspace/Workspace.tsx",
  "features/workspace/shell/docks.ts",
  "features/workspace/shell/panelContent.tsx",
];
// Looks a control shares with others wherever it sits. They name no part of the window.
const SHARED = ["empty", "icon", "link-button", "start", "visually-hidden"];
const source = (file) => readFileSync(`src/${file}`, "utf8");

describe("the window's frame", () => {
  it.each(FRAME)("%s names no part by a class", (file) => {
    const text = source(file);
    const written = [...text.matchAll(/\bclass(?:Name)?\s*=\s*"([^"]*)"/g)].flatMap(([, names]) => names.split(/\s+/));
    expect(written.filter((name) => name && !SHARED.includes(name))).toEqual([]);
    expect(text).not.toMatch(/\bclassList\b|\bclass(?:Name)?=\{/);
  });

  it("sets every part name the hooks table promises", () => {
    const row = readFileSync("../docs/free-form-css.md", "utf8").split("\n").find((line) => line.startsWith("| `data-part` |"));
    const promised = [...row.split("|")[2].matchAll(/`([a-z][a-z-]*)`/g)].map(([, name]) => name);
    const code = readdirSync("src", { recursive: true })
      .filter((file) => /\.tsx?$/.test(file) && !file.includes(".test."))
      .map(source)
      .join("\n");
    expect(promised.length).toBeGreaterThan(20);
    expect(promised.filter((name) => !code.includes(`data-part="${name}"`) && !code.includes(`dataset.part = "${name}"`) && !code.includes(`"data-part", "${name}"`))).toEqual([]);
  });
});
