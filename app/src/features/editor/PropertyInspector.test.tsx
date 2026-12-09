// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  propertyInspector: vi.fn(),
  propertyPromote: vi.fn(),
  propertyDemote: vi.fn(),
  appProperty: vi.fn(),
  setAppProperty: vi.fn(),
}));
vi.mock("../../host", () => ({
  host,
  errorText: (error: unknown) => (error && typeof error === "object" && "message" in error ? String(error.message) : String(error)),
}));

import { PropertyInspector } from "./PropertyInspector";

const applyMarkdownPatch = vi.fn();

const revision = { size: 10, mtime_ms: 1, hash: "base" };
const target = { scope: "block", block_id: "b2" } as const;
const snapshot = {
  revision,
  target,
  breadcrumb: [
    { target: { scope: "file" }, label: "A.md" },
    { target: { scope: "block", block_id: "b1" }, label: "Heading" },
    { target, label: "list_item · 8" },
  ],
  fields: [
    { key: "field_text", value_type: "text", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "inline", widget: null },
    { key: "fixture_field", value_type: "number", enum_values: [], minimum: 1, maximum: 5, storage: "markdown", placement: "inline", widget: null },
  ],
  properties: [
    { key: "field_text", value_type: "text", value: "Local", source_block_id: "b2", origin: "line", inheritance_depth: 0, conflicted: false, diagnostics: [] },
    { key: "fixture_field", value_type: "number", value: 3, source_block_id: "b1", origin: "line", inheritance_depth: 1, conflicted: false, diagnostics: [] },
  ],
  diagnostics: [],
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

async function mount(disabled = false) {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <PropertyInspector path="A.md" line={8} indexVersion={1} disabled={() => disabled} applyMarkdownPatch={applyMarkdownPatch} />, root);
  await new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
  vi.clearAllMocks();
  host.propertyInspector.mockResolvedValue(snapshot);
  applyMarkdownPatch.mockResolvedValue(true);
});
afterEach(() => {
  dispose?.();
  root?.remove();
});

describe("PropertyInspector", () => {
  it("shows a scope breadcrumb and an inherited value with a source pill", async () => {
    await mount();
    expect(host.propertyInspector).toHaveBeenCalledWith("A.md", 8, undefined);
    const nav = root.querySelector('[aria-label="Property scope"]')!;
    expect(nav.textContent).toContain("Heading");
    const inherited = root.querySelector(".property-inspector-inherited") as HTMLDetailsElement;
    expect(inherited.open).toBe(true);
    expect(inherited.textContent).toContain("fixture_field");
    expect(inherited.textContent).toContain("Heading");
    expect(inherited.textContent).toContain("depth 1");
    expect(root.querySelectorAll(".property-inspector-add")).toHaveLength(1);
  });

  it("keeps five inherited values expanded", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [],
      properties: Array.from({ length: 5 }, (_, index) => ({
        ...snapshot.properties[1],
        key: `field_${index + 1}`,
        value: index + 1,
      })),
    });
    await mount();
    const inherited = root.querySelector(".property-inspector-inherited") as HTMLDetailsElement;
    expect(inherited.open).toBe(true);
    expect(inherited.querySelectorAll(".property-inspector-row")).toHaveLength(5);
  });

  it("collapses inherited values when there are more than five", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [],
      properties: Array.from({ length: 6 }, (_, index) => ({
        ...snapshot.properties[1],
        key: `field_${index + 1}`,
        value: index + 1,
      })),
    });
    await mount();
    const inherited = root.querySelector(".property-inspector-inherited") as HTMLDetailsElement;
    expect(inherited.open).toBe(false);
    expect(inherited.querySelectorAll(".property-inspector-row")).toHaveLength(6);
  });

  it("shows a computed rule warning with its source and reason", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [...snapshot.properties, {
        key: "field_computed",
        value_type: "text",
        value: null,
        source: "rule:measure_rule",
        source_block_id: null,
        origin: "virtual",
        inheritance_depth: 0,
        conflicted: false,
        diagnostics: [{
          code: "derive_type_error",
          message: "Rule 'measure_rule' could not be evaluated: this value is not numeric.",
          block_id: null,
          span: null,
          source: "rule:measure_rule",
          severity: "warning",
        }],
      }],
    });
    await mount();
    const warnings = root.querySelector('[aria-label="Computed rule warnings"]')!;
    expect(warnings.textContent).toContain("field_computed");
    expect(warnings.textContent).toContain("rule:measure_rule");
    expect(warnings.textContent).toContain("Warning");
    expect(warnings.textContent).toContain("this value is not numeric");
  });

  it("adds a declared field through the revision-checked patcher", async () => {
    await mount();
    const add = root.querySelector<HTMLSelectElement>('[aria-label="Add property"]')!;
    add.value = "fixture_field";
    add.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "fixture_field",
      { kind: "add", value: 3 },
      revision,
    );
  });

  it("shows a host error's message, not the error object", async () => {
    applyMarkdownPatch.mockRejectedValue({ code: "unsafe_patch", message: "This value cannot be patched." });
    await mount();
    const add = root.querySelector<HTMLSelectElement>('[aria-label="Add property"]')!;
    add.value = "fixture_field";
    add.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector(".property-inspector-message")!.textContent).toBe("This value cannot be patched.");
  });

  it("routes edits while the open note is dirty through its session callback", async () => {
    await mount(false);
    const add = root.querySelector<HTMLSelectElement>('[aria-label="Add property"]')!;
    add.value = "fixture_field";
    add.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(applyMarkdownPatch).toHaveBeenCalledTimes(1);
    expect(host.propertyInspector).toHaveBeenCalledTimes(1);
  });

  it("disables controls while the editor has unsaved changes", async () => {
    await mount(true);
    expect(root.querySelector<HTMLInputElement>('[aria-label="field_text"]')!.disabled).toBe(true);
    expect(root.querySelector<HTMLSelectElement>('[aria-label="Add property"]')!.disabled).toBe(true);
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });
});
