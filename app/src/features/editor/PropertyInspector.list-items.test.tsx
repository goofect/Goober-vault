// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  propertyInspector: vi.fn(),
  linkSuggest: vi.fn(),
  linkSuggestForNote: vi.fn(),
  linkSuggestForProperty: vi.fn(),
  appProperty: vi.fn(),
  setAppProperty: vi.fn(),
}));
vi.mock("../../host", () => ({
  host,
  errorText: (error: unknown) => String(error),
}));

import { PropertyInspector } from "./PropertyInspector";

const target = { scope: "file" } as const;
const revision = { size: 5, mtime_ms: 1, hash: "item" };
const applyMarkdownPatch = vi.fn();

function snapshot(key: string, items: unknown, value: unknown) {
  return {
    revision,
    target,
    breadcrumb: [{ target, label: "item.md" }],
    fields: [{
      key,
      value_type: "list",
      items,
      relation_cardinality: "many",
      enum_values: [],
      minimum: null,
      maximum: null,
      storage: "markdown",
      placement: "frontmatter",
      widget: null,
      required: false,
      prompt: false,
      computed: false,
    }],
    properties: [{
      key,
      value_type: "list",
      value,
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
}

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

function mount(onEditInSource = vi.fn()) {
  dispose = render(() => (
    <PropertyInspector
      path="item.md"
      line={null}
      indexVersion={1}
      disabled={() => false}
      onEditInSource={onEditInSource}
      applyMarkdownPatch={applyMarkdownPatch}
    />
  ), root);
  return onEditInSource;
}

beforeEach(() => {
  vi.clearAllMocks();
  host.linkSuggest.mockImplementation(() => host.linkSuggestForProperty.mock.results.at(-1)?.value ?? []);
  host.linkSuggestForNote.mockResolvedValue([]);
  host.linkSuggestForProperty.mockResolvedValue([]);
  host.appProperty.mockResolvedValue({ conflicted: false, heads: [] });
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

describe("PropertyInspector list items", () => {
  it("writes an enum item with its declared scalar type", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("status", { type: "string", enum: ["Alpha", "Bravo"] }, ["Alpha", "Bravo"]));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const select = root.querySelector<HTMLSelectElement>('[aria-label="status item 1"]')!;
    select.value = "1";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "status",
      { kind: "set_list_item", value: { index: 0, value: "Bravo" } },
      revision,
    );
  });

  it("writes a boolean item as a boolean", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("status", { type: "boolean" }, [true]));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const checkbox = root.querySelector<HTMLInputElement>('[aria-label="status item 1"][type="checkbox"]')!;
    checkbox.checked = false;
    checkbox.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "status",
      { kind: "set_list_item", value: { index: 0, value: false } },
      revision,
    );
  });

  it("writes a date item as a string", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("owner", { type: "string", format: "date" }, ["2026-12-08"]));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const input = root.querySelector<HTMLInputElement>('[aria-label="owner item 1"][type="date"]')!;
    input.value = "2026-12-09";
    input.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner",
      { kind: "set_list_item", value: { index: 0, value: "2026-12-09" } },
      revision,
    );
  });

  it("writes a text item without splitting or joining list values", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("entry", { type: "string" }, ["Alpha"]));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const input = root.querySelector<HTMLInputElement>('[aria-label="entry item 1"][type="text"]')!;
    input.value = "Bravo";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("blur"));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "entry",
      { kind: "set_list_item", value: { index: 0, value: "Bravo" } },
      revision,
    );
  });

  it("adds a typed number to an empty list", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("entry", { type: "integer", minimum: 0, maximum: 8 }, []));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>(".property-inspector-add-item")!.click();

    const input = root.querySelector<HTMLInputElement>('[aria-label="entry item 1"]')!;
    input.value = "4";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("blur"));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "entry",
      { kind: "set_list_item", value: { index: 0, value: 4 } },
      revision,
    );
  });

  it("edits a list that no type describes, by what it holds", async () => {
    const undeclared = (value: unknown[]) => {
      const data = snapshot("tags", undefined, value);
      return { ...data, fields: [] };
    };
    host.propertyInspector.mockResolvedValue(undeclared(["alpha", "bravo"]));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[aria-label="Add to tags"]')!.click();
    const added = root.querySelector<HTMLInputElement>('[aria-label="tags item 3"]')!;
    expect(document.activeElement).toBe(added);
    added.value = "third";
    added.dispatchEvent(new Event("input", { bubbles: true }));
    added.dispatchEvent(new Event("blur"));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(applyMarkdownPatch).toHaveBeenCalledWith(target, "tags", { kind: "set_list_item", value: { index: 2, value: "third" } }, revision);
    dispose?.();

    host.propertyInspector.mockResolvedValue(undeclared(["[[Group/Alpha]]", "[[Bravo|B]]"]));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect([...root.querySelectorAll<HTMLInputElement>('[role="combobox"]')].map((input) => input.value)).toEqual(["Alpha", "B"]);
    dispose?.();

    // Two kinds of item in one list: which control fits is not ours to guess.
    host.propertyInspector.mockResolvedValue(undeclared(["alpha", 2]));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector(".property-inspector-list-readonly")!.textContent).toContain("alpha2");
  });

  it("takes an empty box for a new item away again", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("entry", { type: "string" }, ["Alpha"]));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>(".property-inspector-add-item")!.click();
    root.querySelector<HTMLInputElement>('[aria-label="entry item 2"]')!.dispatchEvent(new Event("blur"));
    expect(root.querySelector('[aria-label="entry item 2"]')).toBeNull();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("removes one Markdown item through the revision-checked patcher", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("status", { type: "string", enum: ["Alpha", "Bravo"] }, ["Alpha", "Bravo"]));
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[aria-label="Remove status item 2"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "status",
      { kind: "remove_list_item", value: 1 },
      revision,
    );
  });

  it("removes an app item from the current stored array", async () => {
    const data = snapshot("entry", { type: "string" }, ["Alpha", "Bravo"]);
    data.fields[0].storage = "app";
    data.properties[0].origin = "catalog";
    host.propertyInspector.mockResolvedValue(data);
    host.appProperty.mockResolvedValue({ value: ["Alpha", "Bravo"], conflicted: false, heads: ["head"] });
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[aria-label="Remove entry item 1"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.setAppProperty).toHaveBeenCalledWith("item.md", "entry", ["Bravo"], ["head"]);
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("uses the fuzzy note selector for link items", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("group", { type: "string", "x-notes": { kind: "link" } }, ["[[Alpha]]"]));
    host.linkSuggestForNote.mockResolvedValue([{ path: "Bravo.md", title: "Bravo", alias: null }]);
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const input = root.querySelector<HTMLInputElement>('[aria-label="group item 1"]')!;
    input.value = "Bra";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.linkSuggestForNote).toHaveBeenCalledWith("item.md", "group", "Bra", 12);
    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "group",
      { kind: "set_list_item", value: { index: 0, value: "[[Bravo]]" } },
      revision,
    );
  });

  it("uses the fuzzy selector for a scalar link field", async () => {
    const data = snapshot("group", { type: "string" }, "[[Alpha]]");
    data.fields[0].value_type = "link";
    data.fields[0].items = undefined;
    data.fields[0].relation_cardinality = "one";
    data.properties[0].value_type = "link";
    host.propertyInspector.mockResolvedValue(data);
    host.linkSuggestForNote.mockResolvedValue([{ path: "Bravo.md", title: "Bravo", alias: null }]);
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const input = root.querySelector<HTMLInputElement>('[aria-label="group"][role="combobox"]')!;
    input.value = "Bra";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "group",
      { kind: "set", value: "[[Bravo]]" },
      revision,
    );
  });

  it("opens the predicate-range picker for an empty link list slot", async () => {
    const data = snapshot("group", { type: "string", "x-notes": { kind: "link" } }, []);
    data.fields[0].required = true;
    data.properties = [];
    host.propertyInspector.mockResolvedValue(data);
    host.linkSuggestForProperty.mockResolvedValue([
      { path: "topic/Alpha.md", title: "Alpha", alias: null },
    ]);
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const input = root.querySelector<HTMLInputElement>('[aria-label="group item 1"][role="combobox"]')!;
    expect(input.dataset.emptySlot).toBe("true");
    input.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.linkSuggestForProperty).toHaveBeenCalledWith("item.md", "group", "", 200);
    expect(host.linkSuggestForNote).not.toHaveBeenCalled();
    expect([...root.querySelector('[role="option"]')!.querySelectorAll("span")]
      .map((span) => span.textContent))
      .toEqual(["Alpha", "topic"]);
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "group",
      { kind: "add", value: ["[[topic/Alpha]]"] },
      revision,
    );
  });

  it("clears a list link choice when its revision-checked patch conflicts", async () => {
    const data = snapshot("group", { type: "string", "x-notes": { kind: "link" } }, []);
    data.fields[0].required = true;
    data.properties = [];
    host.propertyInspector.mockResolvedValue(data);
    host.linkSuggestForProperty.mockResolvedValue([
      { path: "topic/Alpha.md", title: "Alpha", alias: null },
    ]);
    applyMarkdownPatch.mockResolvedValue(false);
    mount();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const picker = root.querySelector<HTMLInputElement>('[aria-label="group item 1"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "group",
      { kind: "add", value: ["[[topic/Alpha]]"] },
      revision,
    );
    expect(picker.value).toBe("");
    expect(root.querySelector(".property-inspector-message")?.textContent)
      .toContain("changed while this edit was prepared");
  });

  it("keeps unsupported item schemas read-only and offers source editing", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("entry", { oneOf: [{ type: "string" }, { type: "number" }] }, ["Alpha"]));
    const onEditInSource = mount();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(root.querySelector('[aria-label="entry item 1"]')).toBeNull();
    root.querySelector<HTMLButtonElement>(".property-inspector-list-readonly button")!.click();
    expect(onEditInSource).toHaveBeenCalledOnce();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });
});
