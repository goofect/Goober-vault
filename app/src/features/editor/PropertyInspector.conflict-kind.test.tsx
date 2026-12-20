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
  fields: [{
    key: "status",
    value_type: "number",
    enum_values: [],
    minimum: 1,
    maximum: 5,
    storage: "markdown",
    placement: "inline",
    widget: undefined,
  }],
  properties: [{
    key: "status",
    value_type: "number",
    value: 3,
    source_block_id: null,
    origin: "frontmatter",
    inheritance_depth: 0,
    conflicted: true,
    conflict_kind: "storage",
    diagnostics: [],
  }],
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

describe("PropertyInspector conflict kind", () => {
  it("names why a conflicted property is conflicted in the key tooltip", async () => {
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

    const row = root.querySelector<HTMLElement>(".property-inspector-row")!;
    expect(row.dataset.conflict).toBe("storage");
    expect(row.querySelector<HTMLElement>(".property-inspector-key")!.title)
      .toBe("status (conflict: set in both the note and the app)");
  });
});
