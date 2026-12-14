// @vitest-environment jsdom
// Worst-case data for the everyday surfaces: very long unbroken names, deep folders, non-Latin
// and RTL names, emoji, an empty folder, huge and empty property values. Content that CSS has
// to shorten keeps its full text in a title; empty lists say what is missing.
import { readFileSync } from "node:fs";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({
  linkBacklinks: vi.fn(),
  propertyInspector: vi.fn(),
  tagList: vi.fn(),
}));
vi.mock("../host", async (importOriginal) => ({ ...(await importOriginal<object>()), host: hostMock }));

import { setState } from "../state/vault";
import { FileTree } from "./file-tree/FileTree";
import { SearchResults } from "./search/Search";
import { Sidebar } from "./sidebar/Sidebar";
import { Backlinks } from "./backlinks/Backlinks";
import { CommandPalette } from "./commands/CommandPalette";
import { PropertyInspector } from "./editor/PropertyInspector";

const LONG = `${"Alpha".repeat(60)}.md`;
const DEEP = `${Array.from({ length: 12 }, (_, i) => `group-${i}-${"x".repeat(20)}`).join("/")}/${LONG}`;
const RTL = "مذكرة اجتماع طويلة جدا.md";
const CJK = "项目笔记📝.md";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
const originalRect = HTMLElement.prototype.getBoundingClientRect;

beforeEach(() => {
  vi.clearAllMocks();
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
  hostMock.linkBacklinks.mockResolvedValue([]);
  hostMock.tagList.mockResolvedValue([]);
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
  setState("entries", []);
  setState("query", "");
  setState("hits", []);
  setState("opening", false);
  setState("info", null);
});

const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

describe("file tree", () => {
  it("says an empty folder is empty, but not while it is still opening", async () => {
    setState("entries", []);
    dispose = render(() => <FileTree />, root);
    await settle();
    expect(root.querySelector(".tree-empty")?.textContent).toMatch(/no notes yet/i);
    setState("opening", true);
    await settle();
    expect(root.querySelector(".tree-empty")).toBeNull();
  });

  it("keeps full names of long, deep, RTL and emoji entries in the row title", async () => {
    setState("entries", [
      { id: 0, path: DEEP, name: LONG, depth: 0, kind: "note", parent: null },
      { id: 1, path: RTL, name: RTL, depth: 0, kind: "note", parent: null },
      { id: 2, path: CJK, name: CJK, depth: 0, kind: "note", parent: null },
    ]);
    dispose = render(() => <FileTree />, root);
    await settle();
    const rows = [...root.querySelectorAll<HTMLElement>(".tree-row")];
    expect(rows.map((row) => row.title)).toEqual([DEEP, RTL, CJK]);
    expect(rows.map((row) => row.querySelector(".tree-name")?.textContent)).toEqual([LONG, RTL, CJK]);
  });
});

describe("search results", () => {
  it("gives a result its full path and snippet as a title, since the row shortens them", () => {
    setState("query", "alpha");
    setState("hits", [{ kind: "text", path: DEEP, line: 4, snippet: "a ".repeat(200), key: "k" } as never]);
    dispose = render(() => <SearchResults />, root);
    const title = root.querySelector<HTMLElement>(".result")!.title;
    expect(title).toContain(DEEP);
    expect(title).toContain(":4");
    expect(title).toContain("a a a");
  });

  it("names a long unbroken query in the empty state without padding spaces", () => {
    const query = "q".repeat(200);
    setState("query", `  ${query}  `);
    setState("hits", []);
    dispose = render(() => <SearchResults />, root);
    expect(root.querySelector(".empty")?.textContent).toBe(`Nothing matches “${query}”.`);
  });
});

describe("sidebar", () => {
  it("keeps the folder name readable in the title when the button shortens it", async () => {
    setState("info", { name: LONG, root: "/tmp/fixture", note_count: 0, scan_ms: 1 } as never);
    dispose = render(() => <Sidebar />, root);
    expect(root.querySelector<HTMLElement>(".vault-switch")!.title).toContain(LONG);
  });

  it("titles a tag row with its full name and count", async () => {
    setState("info", { name: "Alpha", root: "/tmp/fixture", note_count: 0, scan_ms: 1 } as never);
    setState("sidebarView", "tags");
    hostMock.tagList.mockResolvedValue([{ name: `topic/${"t".repeat(80)}`, notes: 1200 }]);
    dispose = render(() => <Sidebar />, root);
    await settle();
    expect(root.querySelector<HTMLElement>(".tag-row")!.title).toBe(`#topic/${"t".repeat(80)} (1200)`);
    setState("sidebarView", "files");
  });
});

describe("backlinks", () => {
  it("titles a long source path that the row truncates", async () => {
    hostMock.linkBacklinks.mockResolvedValue([{ source_path: DEEP, target: "item", line: 3 }]);
    dispose = render(() => <Backlinks path="item.md" />, root);
    await settle();
    expect(root.querySelector<HTMLElement>(".backlink-path")!.title).toBe(DEEP);
  });
});

describe("command palette", () => {
  it("wraps a long command title in its own shrinkable element", () => {
    dispose = render(() => (
      <CommandPalette commands={[{ id: "item.run", title: LONG, keys: "Mod+Shift+K", run() {} } as never]} />
    ), root);
    const title = root.querySelector(".command-palette-title");
    expect(title?.textContent).toBe(LONG);
    expect(root.querySelector(".command-palette-option kbd")?.textContent).toBe("Mod+Shift+K");
  });
});

describe("property inspector", () => {
  const snapshot = (value: unknown) => ({
    revision: { size: 1, mtime_ms: 1, hash: "h" },
    target: { scope: "file" },
    breadcrumb: [{ target: { scope: "file" }, label: LONG }],
    fields: [],
    properties: [{
      key: "k".repeat(80), value_type: "text", value, source_block_id: null, origin: "default",
      inheritance_depth: 1, conflicted: false, diagnostics: [],
    }],
    diagnostics: [],
  });

  it("keeps a huge value and a long key readable in titles", async () => {
    const huge = "word ".repeat(500);
    hostMock.propertyInspector.mockResolvedValue(snapshot(huge));
    dispose = render(() => (
      <PropertyInspector path="A.md" line={1} indexVersion={1} disabled={() => false} applyMarkdownPatch={vi.fn()} />
    ), root);
    await settle();
    expect(root.querySelector<HTMLElement>(".property-inspector-key")!.title).toBe("k".repeat(80));
    expect(root.querySelector<HTMLElement>(".property-inspector-value")!.title).toBe(huge);
  });

  it("renders an empty value as an empty element that CSS marks with a dash", async () => {
    hostMock.propertyInspector.mockResolvedValue(snapshot(""));
    dispose = render(() => (
      <PropertyInspector path="A.md" line={1} indexVersion={1} disabled={() => false} applyMarkdownPatch={vi.fn()} />
    ), root);
    await settle();
    const value = root.querySelector<HTMLElement>(".property-inspector-value")!;
    expect(value.matches(":empty")).toBe(true);
  });
});

describe("stylesheets", () => {
  const css = (name: string) => readFileSync(`src/styles/${name}`, "utf8");
  const rule = (source: string, selector: string) => {
    const at = source.search(new RegExp(`(^|\\n)\\s*${selector.replace(/\./g, "\\.")} \\{`));
    expect(at, `${selector} rule exists`).toBeGreaterThanOrEqual(0);
    return source.slice(at, source.indexOf("}", at));
  };

  it("lets the status bar wrap and its long messages break instead of clipping", () => {
    const components = css("components.css");
    const bar = rule(components, ".status-bar");
    expect(bar).toContain("flex-wrap");
    expect(bar).not.toContain("overflow-hidden");
    expect(bar).not.toContain("whitespace-nowrap");
    expect(components).toMatch(/\.status-bar > span:not\(\.status-spacer\) \{[^}]*overflow-wrap: anywhere/);
  });

  it("shortens the folders of the breadcrumb before the note's own name", () => {
    const editor = css("editor.css");
    expect(rule(editor, ".editor-crumb")).toMatch(/flex: 0 100 auto/);
    expect(rule(editor, ".editor-crumb-current")).toMatch(/flex: 0 1 auto/);
  });

  it("keeps badges, counts and shortcuts from being squeezed by long text", () => {
    expect(rule(css("editor.css"), ".backlink-lines")).toContain("shrink-0");
    expect(rule(css("components.css"), ".tag-count")).toContain("shrink-0");
    expect(css("components.css")).toMatch(/\.command-palette-option kbd \{[^}]*flex-shrink: 0/);
  });

  it("caps a dock tab so one long panel name cannot push the others away", () => {
    expect(css("workspace.css")).toMatch(/\.dv-tabs-container \.dv-tab \{ max-width:/);
  });
});
