// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  propertyInspector: vi.fn(),
  appProperty: vi.fn(),
  setAppProperty: vi.fn(),
}));
vi.mock("../../host", () => ({
  host,
  errorText: (error: unknown) => String(error),
}));

import { PropertyInspector } from "./PropertyInspector";

const target = { scope: "block", block_id: "item" } as const;
const revision = { size: 5, mtime_ms: 1, hash: "item" };
const applyMarkdownPatch = vi.fn();
const snapshot = {
  revision,
  target,
  breadcrumb: [
    { target: { scope: "file" }, label: "item.md" },
    { target: { scope: "block", block_id: "entry" }, label: "entry" },
    { target, label: "item" },
  ],
  fields: [
    { key: "status", value_type: "text", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "inline", widget: null },
    { key: "owner", value_type: "text", enum_values: [], minimum: null, maximum: null, storage: "app", placement: null, widget: null },
  ],
  properties: [
    { key: "status", value_type: "text", value: "Alpha", source_block_id: "entry", origin: "line", inheritance_depth: 1, conflicted: false, diagnostics: [] },
    { key: "owner", value_type: "text", value: "Bravo", source_block_id: "entry", origin: "catalog", inheritance_depth: 1, conflicted: false, diagnostics: [] },
    { key: "group", value_type: "text", value: "Alpha", source_block_id: null, origin: "virtual", inheritance_depth: 0, conflicted: false, diagnostics: [] },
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
  host.appProperty.mockResolvedValue({ conflicted: false, heads: ["entry"] });
  host.setAppProperty.mockResolvedValue(undefined);
  applyMarkdownPatch.mockResolvedValue(true);
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
});

describe("PropertyInspector override action", () => {
  it("writes inherited and computed values at the selected scope", async () => {
    dispose = render(() => (
      <PropertyInspector
        path="item.md"
        line={8}
        indexVersion={1}
        disabled={() => false}
        applyMarkdownPatch={applyMarkdownPatch}
      />
    ), root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    root.querySelector<HTMLButtonElement>('[aria-label="Override status here"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[aria-label="Override owner here"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[aria-label="Override group here"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenNthCalledWith(
      1,
      target,
      "status",
      { kind: "add", value: "Alpha" },
      revision,
    );
    expect(host.appProperty).toHaveBeenCalledWith("item", "owner");
    expect(host.setAppProperty).toHaveBeenCalledWith("item", "owner", "Bravo", ["entry"]);
    expect(applyMarkdownPatch).toHaveBeenNthCalledWith(
      2,
      target,
      "group",
      { kind: "add", value: "Alpha" },
      revision,
    );
  });
});
