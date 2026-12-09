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
    widget: "rating",
  }],
  properties: [{
    key: "status",
    value_type: "number",
    value: 3,
    source_block_id: null,
    origin: "frontmatter",
    inheritance_depth: 0,
    conflicted: false,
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

describe("PropertyInspector rating control", () => {
  it("uses the declared bounds and writes the selected value through the revision-checked patcher", async () => {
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

    const input = root.querySelector<HTMLInputElement>('[aria-label="status"][type="range"]')!;
    expect(input.min).toBe("1");
    expect(input.max).toBe("5");
    expect(input.value).toBe("3");

    input.value = "4";
    input.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "status",
      { kind: "set", value: 4 },
      revision,
    );
  });
});
