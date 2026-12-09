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
const snapshot = {
  revision,
  target,
  breadcrumb: [{ target, label: "item.md" }],
  fields: [
    { key: "status", value_type: "enum", enum_values: ["Alpha", "Bravo"], minimum: null, maximum: null, storage: "markdown", placement: "frontmatter", widget: null },
    { key: "owner", value_type: "date", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "frontmatter", widget: null },
    { key: "group", value_type: "boolean", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "frontmatter", widget: null },
  ],
  properties: [
    { key: "status", value_type: "enum", value: "Alpha", source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] },
    { key: "owner", value_type: "date", value: "2026-12-08", source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] },
    { key: "group", value_type: "boolean", value: true, source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] },
  ],
  diagnostics: [],
  task_statuses: [],
  transitions: [],
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
  vi.clearAllMocks();
  host.propertyInspector.mockResolvedValue(snapshot);
  applyMarkdownPatch.mockResolvedValue(true);
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
});

describe("PropertyInspector typed controls", () => {
  it("writes enum, date, and boolean values through the revision-checked patcher", async () => {
    dispose = render(() => (
      <PropertyInspector
        path="item.md"
        line={null}
        indexVersion={1}
        disabled={() => false}
        applyMarkdownPatch={applyMarkdownPatch}
      />
    ), root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const select = root.querySelector<HTMLSelectElement>('[aria-label="status"]')!;
    select.value = "1";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    const date = root.querySelector<HTMLInputElement>('[aria-label="owner"][type="date"]')!;
    date.value = "2026-12-09";
    date.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    const checkbox = root.querySelector<HTMLInputElement>('[aria-label="group"][type="checkbox"]')!;
    checkbox.checked = false;
    checkbox.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenNthCalledWith(1, target, "status", { kind: "set", value: "Bravo" }, revision);
    expect(applyMarkdownPatch).toHaveBeenNthCalledWith(2, target, "owner", { kind: "set", value: "2026-12-09" }, revision);
    expect(applyMarkdownPatch).toHaveBeenNthCalledWith(3, target, "group", { kind: "set", value: false }, revision);
  });
});
