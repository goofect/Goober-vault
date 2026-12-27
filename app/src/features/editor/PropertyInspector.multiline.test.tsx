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
const field = (key: string, value_type: string) => ({ key, value_type, enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "frontmatter", widget: null });
const property = (key: string, value_type: string, value: unknown) => ({ key, value_type, value, source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] });
const snapshot = {
  revision,
  target,
  breadcrumb: [{ target, label: "item.md" }],
  fields: [field("block", "text")],
  properties: [
    property("block", "text", "line1\nline2\n"),
    property("note", "text", "first line\nsecond line"),
    property("entries", "list", ["one\ntwo"]),
  ],
  local: [],
  diagnostics: [],
  task_statuses: [],
  transitions: [],
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const onEditInSource = vi.fn();

beforeEach(async () => {
  host.propertyInspector.mockResolvedValue(snapshot);
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => (
    <PropertyInspector path="item.md" line={null} indexVersion={1} disabled={() => false} applyMarkdownPatch={vi.fn()} onEditInSource={onEditInSource} />
  ), root);
  await new Promise((resolve) => setTimeout(resolve, 0));
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
});

describe("PropertyInspector with a value on several lines", () => {
  it("shows it with its lines and offers no one-line box that would drop them", () => {
    const rows = [...root.querySelectorAll(".property-inspector-row")];
    expect(rows).toHaveLength(3);
    for (const row of rows) expect(row.querySelector("input, select")).toBeNull();
    expect(rows[0].querySelector(".property-inspector-multiline")!.textContent).toBe("line1\nline2\n");
    expect(rows[1].querySelector(".property-inspector-multiline")!.textContent).toBe("first line\nsecond line");
    rows[0].querySelector<HTMLButtonElement>(".property-inspector-transfer")!.click();
    expect(onEditInSource).toHaveBeenCalled();
  });
});
