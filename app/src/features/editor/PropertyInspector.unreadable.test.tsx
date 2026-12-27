// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ propertyInspector: vi.fn() }));
vi.mock("../../host", () => ({
  host,
  errorText: (error: unknown) => String(error),
}));

import { PropertyInspector } from "./PropertyInspector";

const target = { scope: "file" } as const;
const revision = { size: 5, mtime_ms: 1, hash: "item" };
const applyMarkdownPatch = vi.fn();
const field = (key: string, value_type: string, extra: object = {}) => ({ key, value_type, enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "frontmatter", widget: null, ...extra });
const property = (key: string, value_type: string, value: unknown) => ({ key, value_type, value, source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] });
const snapshot = {
  revision,
  target,
  breadcrumb: [{ target, label: "item.md" }],
  fields: [
    field("count", "number"),
    field("due", "date"),
    field("score", "number", { prompt: true }),
    field("sizes", "list", { items: { type: "integer" } }),
  ],
  properties: [
    property("count", "number", 12),
    property("due", "date", "2026-01-05"),
    property("sizes", "list", [3]),
  ],
  local: [],
  diagnostics: [],
  task_statuses: [],
  transitions: [],
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(async () => {
  vi.clearAllMocks();
  host.propertyInspector.mockResolvedValue(snapshot);
  applyMarkdownPatch.mockResolvedValue(true);
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => (
    <PropertyInspector path="item.md" line={null} indexVersion={1} disabled={() => false} applyMarkdownPatch={applyMarkdownPatch} />
  ), root);
  await settle();
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
});

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const box = (label: string) => root.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)!;
const message = () => root.querySelector(".property-inspector-message")?.textContent ?? "";

/** Types into a box and leaves it, firing what a browser fires. */
async function enter(input: HTMLInputElement, text: string) {
  input.value = text;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new Event("change", { bubbles: true }));
  input.dispatchEvent(new Event("blur"));
  await settle();
}

describe("PropertyInspector with text a box cannot read", () => {
  it.each([
    ["count", "abc", "12"],
    ["sizes item 1", "abc", "3"],
    ["sizes item 1", "1.5", "3"],
  ])("writes nothing for %s and shows the stored value again", async (label, text, stored) => {
    await enter(box(label), text);
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
    expect(message()).toContain("not saved");
    expect(message()).toContain(text);
    expect(box(label).value).toBe(stored);
  });

  it("keeps the text in an empty box and says it was not saved", async () => {
    await enter(box("score"), "1e");
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
    expect(message()).toContain("not saved");
    expect(box("score").value).toBe("1e");
  });

  it("writes nothing for a date with a part missing", async () => {
    // A browser reports an incomplete date as an empty value with `badInput`.
    Object.defineProperty(box("due"), "validity", { value: { badInput: true } });
    await enter(box("due"), "");
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
    expect(message()).toContain("due was not saved");
  });

  it("still clears a number when the box is emptied", async () => {
    await enter(box("count"), "");
    expect(applyMarkdownPatch).toHaveBeenCalledWith(target, "count", { kind: "set", value: null }, revision);
  });
});
