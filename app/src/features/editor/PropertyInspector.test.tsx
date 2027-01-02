// @vitest-environment jsdom
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  propertyInspector: vi.fn(),
  propertyPromote: vi.fn(),
  propertyDemote: vi.fn(),
  appProperty: vi.fn(),
  setAppProperty: vi.fn(),
  setAppProperties: vi.fn(),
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
const fileTarget = { scope: "file" } as const;
const transitionSnapshot = {
  ...snapshot,
  target: fileTarget,
  breadcrumb: [{ target: fileTarget, label: "item.md" }],
  fields: [{
    key: "status",
    value_type: "enum",
    enum_values: ["Alpha", "Bravo"],
    minimum: null,
    maximum: null,
    storage: "markdown",
    placement: "frontmatter",
    widget: null,
    computed: false,
  }, {
    key: "owner",
    value_type: "text",
    enum_values: [],
    minimum: null,
    maximum: null,
    storage: "markdown",
    placement: "frontmatter",
    widget: null,
    computed: false,
  }, {
    key: "group",
    value_type: "enum",
    enum_values: ["Alpha", "Bravo"],
    minimum: null,
    maximum: null,
    storage: "markdown",
    placement: "frontmatter",
    widget: null,
    computed: false,
  }],
  properties: [{
    key: "status",
    value_type: "enum",
    value: "Alpha",
    source_block_id: null,
    origin: "line",
    inheritance_depth: 0,
    conflicted: false,
    diagnostics: [],
  }],
  transitions: [{
    schema_id: "schema",
    field: "status",
    from: "Alpha",
    to: "Bravo",
    enabled: true,
    guard: null,
    disabled_reason: null,
    require_input: [],
  }],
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
  host.setAppProperties.mockResolvedValue([]);
  applyMarkdownPatch.mockResolvedValue(true);
});
afterEach(() => {
  dispose?.();
  root?.remove();
});

describe("PropertyInspector", () => {
  it("follows the cursor again when a temporary block reference has expired", async () => {
    const temporary = { scope: "block", block_id: "provisional:v3:41:00" } as const;
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      breadcrumb: [{ target: temporary, label: "Heading" }, ...snapshot.breadcrumb],
    });
    root = document.createElement("div");
    document.body.append(root);
    const [version, setVersion] = createSignal(1);
    dispose = render(() => <PropertyInspector path="A.md" line={8} indexVersion={version()} disabled={() => false} applyMarkdownPatch={applyMarkdownPatch} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const crumb = [...root.querySelectorAll('[aria-label="Property scope"] button')]
      .find((button) => button.textContent === "Heading") as HTMLButtonElement;
    crumb.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(host.propertyInspector).toHaveBeenLastCalledWith("A.md", 8, temporary);

    // The note was saved, so the reference no longer names a block.
    host.propertyInspector.mockImplementation((_path, _line, target) => target
      ? Promise.reject(new Error("property scope is not in this note"))
      : Promise.resolve(snapshot));
    setVersion(2);
    await new Promise((resolve) => setTimeout(resolve, 0));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.propertyInspector).toHaveBeenLastCalledWith("A.md", 8, undefined);
    expect(root.textContent).not.toContain("property scope is not in this note");
  });

  it("shows a scope breadcrumb and an inherited value with a source pill", async () => {
    await mount();
    expect(host.propertyInspector).toHaveBeenCalledWith("A.md", 8, undefined);
    const nav = root.querySelector('[aria-label="Property scope"]')!;
    expect(nav.textContent).toContain("Heading");
    const inherited = root.querySelector(".property-inspector-inherited") as HTMLDetailsElement;
    expect(inherited.open).toBe(true);
    expect(inherited.textContent).toContain("fixture_field");
    expect(inherited.textContent).toContain("Heading");
    expect(inherited.textContent).toContain("1 level up");
    expect(root.querySelectorAll(".property-inspector-add")).toHaveLength(1);
  });

  it("shows direct properties that no schema declares as untyped rows", async () => {
    const direct = { source_block_id: "b2", inheritance_depth: 0, conflicted: false, diagnostics: [] };
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [],
      properties: [
        { ...direct, key: "owner", value_type: "text", value: "Alpha", origin: "line" },
        { ...direct, key: "group", value_type: "text", value: { a: 1 }, origin: "line" },
        { ...direct, key: "status", value_type: "text", value: "ready", origin: "catalog" },
      ],
    });
    await mount();

    const rows = root.querySelector(".property-inspector-list")!;
    expect([...rows.querySelectorAll(".property-inspector-key")].map((key) => key.textContent)).toEqual(["owner", "group", "status"]);
    // Maps and app values have no safe control without a declaration.
    expect(rows.querySelectorAll("input, select")).toHaveLength(1);
    expect(rows.querySelectorAll("button")).toHaveLength(0);
    const input = rows.querySelector<HTMLInputElement>('[aria-label="owner"]')!;
    input.value = "Bravo";
    input.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(applyMarkdownPatch).toHaveBeenCalledWith(target, "owner", { kind: "set", value: "Bravo" }, revision);
  });

  it("edits the local list of a combining field, not the combined one", async () => {
    const list = { key: "group", value_type: "list", source_block_id: "b2", origin: "line", inheritance_depth: 0, conflicted: false, diagnostics: [] };
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [{ ...snapshot.fields[0], key: "group", value_type: "list", items: { type: "string" } }],
      properties: [{ ...list, value: ["Alpha", "Beta"] }],
      local: [{ ...list, value: ["Beta"] }],
    });
    await mount();

    const rows = root.querySelector(".property-inspector-list")!;
    expect(rows.querySelectorAll(".property-inspector-list-item")).toHaveLength(1);
    expect(rows.querySelector<HTMLInputElement>('[aria-label="group item 1"]')!.value).toBe("Beta");
    expect(root.querySelector(".property-inspector-inherited")!.textContent).toContain("Alpha, BetaCombined");
    rows.querySelector<HTMLButtonElement>('[aria-label="Remove group item 1"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(applyMarkdownPatch).toHaveBeenCalledWith(target, "group", { kind: "remove_list_item", value: 0 }, revision);
  });

  it("does not offer demote for a Markdown-stored field", async () => {
    await mount();
    expect(root.textContent).not.toContain("Demote to app");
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

  describe("defining a relation", () => {
    const linked = (key: string, value_type: string, value: unknown) => (
      { key, value_type, value, source_block_id: "b2", origin: "line", inheritance_depth: 0, conflicted: false, diagnostics: [] }
    );

    async function mountDefining(onDefineRelation?: (name: string) => void) {
      host.propertyInspector.mockResolvedValue({
        ...snapshot,
        fields: [],
        properties: [
          linked("linked", "link", "[[Bravo]]"),
          linked("many", "list", ["[[Alpha]]", "[[Bravo]]"]),
          linked("words", "list", ["one", "two"]),
          linked("owner", "text", "Alpha"),
        ],
      });
      root = document.createElement("div");
      document.body.append(root);
      dispose = render(() => <PropertyInspector path="A.md" line={8} indexVersion={1} disabled={() => true} applyMarkdownPatch={applyMarkdownPatch} onDefineRelation={onDefineRelation} />, root);
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    const defineButtons = () => [...root.querySelectorAll<HTMLButtonElement>(".property-inspector-define")];

    it("offers Define on rows whose value is a link, with the row's name", async () => {
      const define = vi.fn();
      await mountDefining(define);
      expect(defineButtons().map((button) => button.getAttribute("aria-label"))).toEqual(["Define linked", "Define many"]);
      // Unsaved text in the editor does not stop a definition.
      expect(defineButtons()[0].disabled).toBe(false);
      defineButtons()[0].click();
      expect(define).toHaveBeenCalledWith("linked");
    });

    it("offers nothing where relations cannot be defined", async () => {
      await mountDefining();
      expect(defineButtons()).toEqual([]);
    });
  });

  describe("adding any property", () => {
    const typeInto = (label: string, value: string) => {
      const element = root.querySelector<HTMLInputElement & HTMLSelectElement>(`[aria-label="${label}"]`)!;
      element.value = value;
      element.dispatchEvent(new Event("input", { bubbles: true }));
      element.dispatchEvent(new Event("change", { bubbles: true }));
    };
    const submit = () => root.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));

    it("shows the form for a note that has no type, and writes an undeclared key", async () => {
      host.propertyInspector.mockResolvedValue({ ...snapshot, fields: [], properties: [] });
      await mount();
      expect(root.querySelector('[aria-label="Add property"]')).toBeNull();
      typeInto("Property name", "owner");
      typeInto("Property value", "Alpha");
      submit();
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(applyMarkdownPatch).toHaveBeenCalledWith(target, "owner", { kind: "add", value: "Alpha" }, revision);
    });

    it("refuses a name the note already uses, in any letter case", async () => {
      await mount();
      typeInto("Property name", "FIELD_TEXT");
      submit();
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(applyMarkdownPatch).not.toHaveBeenCalled();
      expect(root.querySelector('[role="alert"]')?.textContent).toBeTruthy();
    });

    it("keeps what was typed when the note changed meanwhile", async () => {
      applyMarkdownPatch.mockResolvedValue(false);
      await mount();
      typeInto("Property name", "owner");
      typeInto("Property value", "Alpha");
      submit();
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(root.querySelector<HTMLInputElement>('[aria-label="Property name"]')!.value).toBe("owner");
      expect(root.querySelector(".property-inspector-message")?.textContent).toContain("changed");
    });

    it("forgets a half-typed property when another note opens", async () => {
      const [path, setPath] = createSignal("A.md");
      root = document.createElement("div");
      document.body.append(root);
      dispose = render(() => <PropertyInspector path={path()} line={8} indexVersion={1} disabled={() => false} applyMarkdownPatch={applyMarkdownPatch} />, root);
      await new Promise((resolve) => setTimeout(resolve, 0));
      typeInto("Property name", "owner");
      setPath("B.md");
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(root.querySelector<HTMLInputElement>('[aria-label="Property name"]')!.value).toBe("");
    });

    it("is disabled when the vault is read-only or the editor has unsaved changes", async () => {
      await mount(true);
      for (const control of root.querySelectorAll<HTMLInputElement>("form input, form select, form button")) {
        expect(control.disabled).toBe(true);
      }
    });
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

  it("drops a load error once a later load succeeds", async () => {
    host.propertyInspector.mockRejectedValueOnce({ code: "busy", message: "The index is busy." });
    const [version, setVersion] = createSignal(1);
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <PropertyInspector path="A.md" line={8} indexVersion={version()} disabled={() => false} applyMarkdownPatch={applyMarkdownPatch} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector(".property-inspector-message")!.textContent).toBe("The index is busy.");

    setVersion(2);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector(".property-inspector-list")).not.toBeNull();
    expect(root.querySelector(".property-inspector-message")).toBeNull();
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

  it("applies an enabled transition through the revision-checked patcher", async () => {
    host.propertyInspector.mockResolvedValue(transitionSnapshot);
    await mount();

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!;
    expect(action.disabled).toBe(false);
    action.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      fileTarget,
      "status",
      { kind: "set", value: "Bravo" },
      revision,
    );
  });

  it("shows a false transition guard and does not apply the edge", async () => {
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      transitions: [{
        ...transitionSnapshot.transitions[0],
        enabled: false,
        guard: "owner != null",
        disabled_reason: "Condition is not met: owner != null",
      }],
    });
    await mount();

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!;
    expect(action.disabled).toBe(true);
    expect(root.textContent).toContain("Condition is not met: owner != null");
    action.click();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("keeps a file transition with inline placement disabled", async () => {
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      fields: [{ ...transitionSnapshot.fields[0], placement: "inline" }],
    });
    await mount();

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!;
    expect(action.disabled).toBe(true);
    expect(root.textContent).toContain("cannot be written at file scope");
    action.click();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("does not apply an app transition after its value has changed", async () => {
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      fields: [{ ...transitionSnapshot.fields[0], storage: "app" }],
      properties: [{ ...transitionSnapshot.properties[0], origin: "catalog" }],
    });
    host.appProperty.mockResolvedValue({ value: "Bravo", heads: ["head"], conflicted: false });
    await mount();

    root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.setAppProperty).not.toHaveBeenCalled();
    expect(root.querySelector(".property-inspector-message")?.textContent)
      .toContain("The app value changed while this transition was open.");
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("does not apply a transition until all required inputs are collected", async () => {
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      transitions: [{ ...transitionSnapshot.transitions[0], require_input: ["owner"] }],
    });
    await mount();

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!;
    expect(action.disabled).toBe(true);
    expect(root.textContent).toContain("Enter a value for owner.");
    action.click();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("says that a transition's number cannot be read", async () => {
    const group = transitionSnapshot.fields.find((field) => field.key === "group")!;
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      fields: [...transitionSnapshot.fields, { ...group, key: "count", value_type: "number", enum_values: [] }],
      transitions: [{ ...transitionSnapshot.transitions[0], require_input: ["count"] }],
    });
    await mount();

    const count = root.querySelector<HTMLInputElement>('[aria-label="count transition input"]')!;
    const type = (text: string) => {
      count.value = text;
      count.dispatchEvent(new Event("input", { bubbles: true }));
    };
    type("1-2");
    expect(root.textContent).toContain("“1-2” is not a number.");
    type("2");
    expect(root.textContent).not.toContain("is not a number.");
    expect(root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!.disabled).toBe(false);
  });

  it("collects typed required inputs into one revision-checked patch", async () => {
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      transitions: [{ ...transitionSnapshot.transitions[0], require_input: ["owner", "group"] }],
    });
    await mount();

    const owner = root.querySelector<HTMLInputElement>('[aria-label="owner transition input"]')!;
    owner.value = "Alpha";
    owner.dispatchEvent(new Event("input", { bubbles: true }));
    const group = root.querySelector<HTMLSelectElement>('[aria-label="group transition input"]')!;
    group.value = "0";
    group.dispatchEvent(new Event("change", { bubbles: true }));

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!;
    expect(action.disabled).toBe(false);
    action.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledTimes(1);
    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      fileTarget,
      "status",
      {
        kind: "batch",
        value: [
          { key: "status", operation: { kind: "set", value: "Bravo" } },
          { key: "owner", operation: { kind: "add", value: "Alpha" } },
          { key: "group", operation: { kind: "add", value: "Alpha" } },
        ],
      },
      revision,
    );
  });

  it("collects app transition inputs into one catalog batch with a head for each key", async () => {
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      fields: transitionSnapshot.fields.map((field) => ({ ...field, storage: "app" })),
      properties: [{ ...transitionSnapshot.properties[0], origin: "catalog" }],
      transitions: [{ ...transitionSnapshot.transitions[0], require_input: ["owner", "group"] }],
    });
    const states = {
      status: { value: "Alpha", heads: ["status-head"], conflicted: false },
      owner: { value: null, heads: [], conflicted: false },
      group: { value: null, heads: [], conflicted: false },
    };
    host.appProperty.mockImplementation(async (_entity: string, key: keyof typeof states) => states[key]);
    await mount();

    const owner = root.querySelector<HTMLInputElement>('[aria-label="owner transition input"]')!;
    owner.value = "Alpha";
    owner.dispatchEvent(new Event("input", { bubbles: true }));
    const group = root.querySelector<HTMLSelectElement>('[aria-label="group transition input"]')!;
    group.value = "0";
    group.dispatchEvent(new Event("change", { bubbles: true }));

    root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.appProperty).toHaveBeenCalledTimes(3);
    expect(host.setAppProperties).toHaveBeenCalledTimes(1);
    expect(host.setAppProperties).toHaveBeenCalledWith("A.md", [
      { key: "status", value: "Bravo", expected_heads: ["status-head"] },
      { key: "owner", value: "Alpha", expected_heads: [] },
      { key: "group", value: "Alpha", expected_heads: [] },
    ]);
    expect(host.setAppProperty).not.toHaveBeenCalled();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("names every field when a transition crosses storage", async () => {
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      fields: [transitionSnapshot.fields[0], { ...transitionSnapshot.fields[1], storage: "app" }],
      transitions: [{ ...transitionSnapshot.transitions[0], require_input: ["owner"] }],
    });
    await mount();

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!;
    expect(action.disabled).toBe(true);
    expect(root.textContent).toContain("This transition spans different storage for: status, owner.");
    action.click();
    expect(host.setAppProperties).not.toHaveBeenCalled();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("uses declared list item controls and preserves untouched item positions in a transition batch", async () => {
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      fields: [...transitionSnapshot.fields, {
        key: "entries",
        value_type: "list",
        items: { type: "string" },
        enum_values: [],
        minimum: null,
        maximum: null,
        storage: "markdown",
        placement: "frontmatter",
        widget: null,
        computed: false,
      }],
      properties: [...transitionSnapshot.properties, {
        key: "entries",
        value_type: "list",
        value: ["first", "untouched", "removed"],
        source_block_id: null,
        origin: "line",
        inheritance_depth: 0,
        conflicted: false,
        diagnostics: [],
      }],
      transitions: [{ ...transitionSnapshot.transitions[0], require_input: ["entries"] }],
    });
    await mount();

    const first = root.querySelector<HTMLInputElement>('[aria-label="entries transition input item 1"]')!;
    first.value = "changed";
    first.dispatchEvent(new Event("input", { bubbles: true }));
    first.dispatchEvent(new Event("blur"));
    await new Promise((resolve) => setTimeout(resolve, 0));

    const getList = () => root.querySelector('[aria-label="entries transition list items"]')!;
    getList().querySelector<HTMLButtonElement>('[aria-label="Remove entries transition input item 3"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    getList().querySelector<HTMLButtonElement>(".property-inspector-add-item")!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const added = getList().querySelector<HTMLInputElement>('[aria-label="entries transition input item 3"]')!;
    added.value = "added";
    added.dispatchEvent(new Event("input", { bubbles: true }));
    added.dispatchEvent(new Event("blur"));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(getList().querySelectorAll(".property-inspector-list-item")).toHaveLength(3);

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!;
    expect(action.disabled).toBe(false);
    action.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      fileTarget,
      "status",
      {
        kind: "batch",
        value: [
          { key: "status", operation: { kind: "set", value: "Bravo" } },
          { key: "entries", operation: { kind: "set_list_item", value: { index: 0, value: "changed" } } },
          { key: "entries", operation: { kind: "set_list_item", value: { index: 1, value: "untouched" } } },
          { key: "entries", operation: { kind: "set_list_item", value: { index: 3, value: "added" } } },
          { key: "entries", operation: { kind: "remove_list_item", value: 2 } },
        ],
      },
      revision,
    );
  });
});

describe("PropertyInspector undo steps (D98)", () => {
  async function mountWithSession(recordAppStep = vi.fn(), moveProperty = vi.fn()) {
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => (
      <PropertyInspector
        path="A.md"
        line={8}
        indexVersion={1}
        disabled={() => false}
        applyMarkdownPatch={applyMarkdownPatch}
        recordAppStep={recordAppStep}
        moveProperty={moveProperty}
      />
    ), root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    return { recordAppStep, moveProperty };
  }

  it("records an app transition batch as one step with the heads it wrote", async () => {
    host.propertyInspector.mockResolvedValue({
      ...transitionSnapshot,
      fields: transitionSnapshot.fields.map((field) => ({ ...field, storage: "app" })),
      properties: [{ ...transitionSnapshot.properties[0], origin: "catalog" }],
      transitions: [{ ...transitionSnapshot.transitions[0], require_input: ["owner", "group"] }],
    });
    const states = {
      status: { value: "Alpha", heads: ["status-head"], conflicted: false, present: true },
      owner: { value: null, heads: [], conflicted: false, present: false },
      group: { value: null, heads: ["group-head"], conflicted: false, present: true },
    };
    host.appProperty.mockImplementation(async (_entity: string, key: keyof typeof states) => states[key]);
    host.setAppProperties.mockResolvedValue([
      { value: "Bravo", heads: ["w1"], conflicted: false, present: true },
      { value: "Alpha", heads: ["w2"], conflicted: false, present: true },
      { value: "Alpha", heads: ["w3"], conflicted: false, present: true },
    ]);
    const { recordAppStep } = await mountWithSession();

    const owner = root.querySelector<HTMLInputElement>('[aria-label="owner transition input"]')!;
    owner.value = "Alpha";
    owner.dispatchEvent(new Event("input", { bubbles: true }));
    const group = root.querySelector<HTMLSelectElement>('[aria-label="group transition input"]')!;
    group.value = "0";
    group.dispatchEvent(new Event("change", { bubbles: true }));
    root.querySelector<HTMLButtonElement>('[aria-label="Set status to Bravo"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(recordAppStep).toHaveBeenCalledTimes(1);
    expect(recordAppStep).toHaveBeenCalledWith({
      entity: "A.md",
      keys: [
        { key: "status", before: { present: true, value: "Alpha" }, after: { present: true, value: "Bravo" }, heads: ["w1"] },
        { key: "owner", before: { present: false, value: null }, after: { present: true, value: "Alpha" }, heads: ["w2"] },
        { key: "group", before: { present: true, value: null }, after: { present: true, value: "Alpha" }, heads: ["w3"] },
      ],
    });
  });

  it("runs a demote through the open note's session so it becomes one step", async () => {
    host.appProperty.mockResolvedValue({ value: null, heads: ["app-head"], conflicted: false, present: false });
    const moveProperty = vi.fn().mockResolvedValue({ outcome: "saved", source_revision: revision, destination_revision: revision });
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: snapshot.fields.map((field) => ({ ...field, storage: "app" })),
    });
    await mountWithSession(vi.fn(), moveProperty);

    [...root.querySelectorAll<HTMLButtonElement>(".property-inspector-transfer")]
      .find((button) => button.textContent === "Demote to app")!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.propertyDemote).not.toHaveBeenCalled();
    expect(moveProperty).toHaveBeenCalledWith({
      source_path: "A.md",
      source_revision: revision,
      source_target: target,
      source_storage: "markdown",
      source_app_revision: null,
      destination_path: "A.md",
      destination_revision: revision,
      destination_target: target,
      destination_storage: "app",
      destination_app_revision: ["app-head"],
      key: "field_text",
    });
  });
});
