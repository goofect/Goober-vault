// @vitest-environment jsdom
import { render } from "solid-js/web";
import { CompletionContext } from "@codemirror/autocomplete";
import { EditorState } from "@codemirror/state";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { linkSource } from "./completion";

const host = vi.hoisted(() => ({
  propertyInspector: vi.fn(),
  propertyPromote: vi.fn(),
  propertyDemote: vi.fn(),
  appProperty: vi.fn(),
  setAppProperty: vi.fn(),
  linkSuggest: vi.fn(),
  linkSuggestForProperty: vi.fn(),
  linkSuggestForNote: vi.fn(),
}));
vi.mock("../../host", () => ({
  host,
  errorText: (error: unknown) => String(error),
}));

import { PropertyInspector } from "./PropertyInspector";

const applyMarkdownPatch = vi.fn();
const revision = { size: 10, mtime_ms: 1, hash: "base" };
const target = { scope: "block", block_id: "entry" } as const;
const snapshot = {
  revision,
  target,
  breadcrumb: [
    { target: { scope: "file" }, label: "item.md" },
    { target: { scope: "block", block_id: "entry" }, label: "entry" },
  ],
  fields: [
    { key: "owner", value_type: "text", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "frontmatter", widget: null, required: true, prompt: false, computed: false },
    { key: "status", value_type: "text", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "inline", widget: null, required: true, prompt: false, computed: false },
    { key: "entry", value_type: "text", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "inline", widget: null, required: false, prompt: true, computed: false },
    { key: "group", value_type: "text", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "inline", widget: null, required: false, prompt: true, computed: false },
    { key: "item", value_type: "text", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "inline", widget: null, required: true, prompt: false, computed: true },
  ],
  properties: [
    { key: "group", value_type: "text", value: "Alpha", source_block_id: "owner", origin: "line", inheritance_depth: 1, conflicted: false, diagnostics: [] },
  ],
  diagnostics: [],
  task_statuses: [],
  transitions: [],
};

const ownerLinkField = (storage: "markdown" | "app" = "markdown", required = true) => ({
  key: "owner",
  value_type: "link",
  enum_values: [],
  minimum: null,
  maximum: null,
  storage,
  placement: "inline",
  widget: null,
  required,
  prompt: false,
  computed: false,
  relation_cardinality: "one",
});
const defaultOwner = () => ({
  key: "owner",
  value_type: "link",
  value: "[[Alpha]]",
  source_block_id: null,
  origin: "default",
  inheritance_depth: 0,
  conflicted: false,
  diagnostics: [],
});

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

async function mount() {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <PropertyInspector path="item.md" line={8} indexVersion={1} disabled={() => false} applyMarkdownPatch={applyMarkdownPatch} />, root);
  await new Promise((resolve) => setTimeout(resolve, 0));
}

function completionLabels(notes: { path: string; title: string; alias: string | null }[]) {
  const state = EditorState.create({ doc: "[[" });
  return linkSource({ notes: async () => notes, anchors: async () => null, tags: async () => [] })(
    new CompletionContext(state, 2, false),
  ).then((result) => result?.options.map(({ label, detail }) => [label, ...(detail ? [detail] : [])]));
}

function renderedLabels(options: HTMLButtonElement[]) {
  return options.map((option) => [...option.querySelectorAll("span")].map((span) => span.textContent ?? ""));
}

beforeEach(() => {
  vi.clearAllMocks();
  host.propertyInspector.mockResolvedValue(snapshot);
  applyMarkdownPatch.mockResolvedValue(true);
  host.linkSuggest.mockImplementation(() => host.linkSuggestForProperty.mock.results.at(-1)?.value ?? []);
  host.linkSuggestForNote.mockResolvedValue([]);
});
afterEach(() => {
  dispose?.();
  root?.remove();
});

describe("PropertyInspector empty slots", () => {
  it("renders eligible slots in schema order and focuses only on request", async () => {
    await mount();
    const slots = [...root.querySelectorAll<HTMLElement>('[data-empty-slot="true"]')];
    expect(slots.map((slot) => slot.getAttribute("aria-label"))).toEqual(["status", "entry"]);
    expect(document.activeElement).not.toBe(slots[0]);
    expect(applyMarkdownPatch).not.toHaveBeenCalled();

    root.querySelector<HTMLButtonElement>('[aria-label="Fill in properties"]')!.click();
    expect(document.activeElement).toBe(slots[0]);
  });

  it("offers a declared frontmatter slot at file scope and skips inline slots there", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      target: { scope: "file" },
      breadcrumb: [{ target: { scope: "file" }, label: "item.md" }],
    });
    await mount();
    expect([...root.querySelectorAll<HTMLElement>('[data-empty-slot="true"]')]
      .map((slot) => slot.getAttribute("aria-label")))
      .toEqual(["owner"]);
  });

  it("leaves an untouched slot unpersisted and saves a filled slot on blur", async () => {
    await mount();
    const slot = root.querySelector<HTMLInputElement>('[aria-label="status"]')!;
    slot.focus();
    slot.blur();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();

    slot.focus();
    slot.value = "Bravo";
    slot.dispatchEvent(new Event("input", { bubbles: true }));
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
    slot.blur();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "status",
      { kind: "add", value: "Bravo" },
      revision,
    );
  });

  it("saves a filled slot when Enter is pressed", async () => {
    await mount();
    const slot = root.querySelector<HTMLInputElement>('[aria-label="status"]')!;
    slot.focus();
    slot.value = "Alpha";
    slot.dispatchEvent(new Event("input", { bubbles: true }));
    slot.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "status",
      { kind: "add", value: "Alpha" },
      revision,
    );
  });

  it("opens a range-filtered link picker with [[ completion labels and writes through the revision-checked patch", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField()],
    });
    const suggestions = [
      { path: "topic/Alpha.md", title: "Alpha", alias: "Alpha alias" },
      { path: "topic/Bravo.md", title: "Bravo", alias: null },
    ];
    host.linkSuggestForProperty.mockResolvedValue(suggestions);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.linkSuggestForProperty).toHaveBeenCalledWith("item.md", "owner", "", 12);
    const options = [...root.querySelectorAll<HTMLButtonElement>('[role="option"]')];
    expect(options).toHaveLength(2);
    expect(options[0].tabIndex).toBe(-1);
    expect(renderedLabels(options)).toEqual(await completionLabels(suggestions));
    picker.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(document.activeElement).toBe(options[0]);
    options[0].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(document.activeElement).toBe(options[1]);
    options[1].click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner",
      { kind: "add", value: "[[topic/Bravo]]" },
      revision,
    );
  });

  it("keeps range matches after 201 out-of-range completion results", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField()],
    });
    const outOfRange = Array.from({ length: 201 }, (_, index) => ({
      path: `other/Item ${index + 1}.md`,
      title: `Item ${index + 1}`,
      alias: null,
    }));
    const rangeMatch = { path: "group/Entry.md", title: "Entry", alias: null };
    const completionOrder = [...outOfRange, rangeMatch];
    host.linkSuggestForProperty.mockResolvedValue([rangeMatch]);
    host.linkSuggest.mockImplementation((_query: string, limit: number) => Promise.resolve(completionOrder.slice(0, limit)));
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const options = [...root.querySelectorAll<HTMLButtonElement>('[role="option"]')];
    expect(options).toHaveLength(1);
    expect(host.linkSuggest).not.toHaveBeenCalled();
    expect(host.linkSuggestForProperty).toHaveBeenCalledWith("item.md", "owner", "", 12);
    expect(renderedLabels(options)).toEqual(await completionLabels([rangeMatch]));
  });

  it("keeps keyboard selection in the focused link slot when field keys contain different punctuation", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [
        { ...ownerLinkField(), key: "owner.name" },
        { ...ownerLinkField(), key: "owner/name" },
      ],
    });
    host.linkSuggestForProperty.mockImplementation((_path: string, field: string) => Promise.resolve([
      field === "owner.name"
        ? { path: "first/Alpha.md", title: "Alpha", alias: null }
        : { path: "second/Bravo.md", title: "Bravo", alias: null },
    ]));
    await mount();

    const pickers = [...root.querySelectorAll<HTMLInputElement>('[role="combobox"]')];
    pickers[0].focus();
    await new Promise((resolve) => setTimeout(resolve, 0));
    pickers[1].focus();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const options = [...root.querySelectorAll<HTMLButtonElement>('[role="option"]')];
    pickers[1].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(document.activeElement).toBe(options[1]);
    (document.activeElement as HTMLButtonElement).click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner/name",
      { kind: "add", value: "[[second/Bravo]]" },
      revision,
    );
  });

  it("keeps keyboard selection in the focused link slot when field keys contain Unicode", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [
        { ...ownerLinkField(), key: "owner.é" },
        { ...ownerLinkField(), key: "owner/é" },
      ],
    });
    host.linkSuggestForProperty.mockImplementation((_path: string, field: string) => Promise.resolve([
      field === "owner.é"
        ? { path: "first/Alpha.md", title: "Alpha", alias: null }
        : { path: "second/Bravo.md", title: "Bravo", alias: null },
    ]));
    await mount();

    const pickers = [...root.querySelectorAll<HTMLInputElement>('[role="combobox"]')];
    pickers[0].focus();
    await new Promise((resolve) => setTimeout(resolve, 0));
    pickers[1].focus();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const options = [...root.querySelectorAll<HTMLButtonElement>('[role="option"]')];
    pickers[1].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(document.activeElement).toBe(options[1]);
    (document.activeElement as HTMLButtonElement).click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner/é",
      { kind: "add", value: "[[second/Bravo]]" },
      revision,
    );
  });

  it("keeps empty-slot labels and writes in host suggestion order", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField()],
    });
    const completionOrder = [
      { path: "A/Alpha.md", title: "Alpha", alias: null },
      { path: "M/Alpha.md", title: "Alpha", alias: null },
    ];
    host.linkSuggestForProperty.mockResolvedValue(completionOrder);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.linkSuggestForProperty).toHaveBeenCalledWith("item.md", "owner", "", 12);
    expect(host.linkSuggest).not.toHaveBeenCalled();
    expect(host.linkSuggestForNote).not.toHaveBeenCalled();
    const options = [...root.querySelectorAll<HTMLButtonElement>('[role="option"]')];
    expect(renderedLabels(options)).toEqual(await completionLabels(completionOrder));
    options[0].click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner",
      { kind: "add", value: "[[A/Alpha]]" },
      revision,
    );
  });

  it("excludes completion candidates outside the field range", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField()],
    });
    const inRange = { path: "topic/Bravo.md", title: "Bravo", alias: null };
    host.linkSuggestForProperty.mockResolvedValue([inRange]);
    host.linkSuggest.mockResolvedValue([
      { path: "archive/Alpha.md", title: "Alpha", alias: null },
      inRange,
      { path: "other/Charlie.md", title: "Charlie", alias: null },
    ]);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(renderedLabels([...root.querySelectorAll<HTMLButtonElement>('[role="option"]')]))
      .toEqual(await completionLabels([inRange]));
    expect(root.querySelector('[role="option"]')?.textContent).toContain("Bravo");
    expect(root.textContent).not.toContain("Alpha");
    expect(root.textContent).not.toContain("Charlie");
  });

  it("keeps filled link picker labels in their existing full-path format", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [ownerLinkField()],
      properties: [{
        ...defaultOwner(),
        value: "[[Existing]]",
        source_block_id: "entry",
        origin: "line",
      }],
    });
    host.linkSuggestForNote.mockResolvedValue([
      { path: "topic/Alpha.md", title: "Alpha", alias: "Alpha alias" },
      { path: "topic/Bravo.md", title: "Bravo", alias: null },
    ]);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.value = "Alpha";
    picker.dispatchEvent(new Event("input", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(renderedLabels([...root.querySelectorAll<HTMLButtonElement>('[role="option"]')])).toEqual([
      ["Alpha alias", "topic/Alpha.md"],
      ["Bravo", "topic/Bravo.md"],
    ]);
  });

  it("uses collision labels for alias suggestions in the filled link picker", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [ownerLinkField()],
      properties: [{
        ...defaultOwner(),
        value: "[[Existing]]",
        source_block_id: "entry",
        origin: "line",
      }],
    });
    host.linkSuggestForNote.mockResolvedValue([
      { path: "topic/Alpha.md", title: "Alpha", alias: "Alpha alias", label: "Alpha — group: local" },
      { path: "topic/Bravo.md", title: "Bravo", alias: null },
    ]);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.value = "Alpha";
    picker.dispatchEvent(new Event("input", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(renderedLabels([...root.querySelectorAll<HTMLButtonElement>('[role="option"]')])).toEqual([
      ["Alpha — group: local", "topic/Alpha.md"],
      ["Bravo", "topic/Bravo.md"],
    ]);
  });

  it.each([
    { name: "inline placement in the file inspector", target: { scope: "file" } as const, placement: "inline" },
    { name: "frontmatter placement in the block inspector", target, placement: "frontmatter" },
  ])("does not offer Set value for $name", async ({ target: scope, placement }) => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      target: scope,
      breadcrumb: scope.scope === "file"
        ? [{ target: scope, label: "item.md" }]
        : snapshot.breadcrumb,
      fields: [{ ...ownerLinkField("markdown", false), placement }],
      properties: [defaultOwner()],
    });
    await mount();

    expect(root.querySelector('[aria-label="Set owner value"]')).toBeNull();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("writes a path when range filtering can hide a duplicate title", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField()],
    });
    host.linkSuggestForProperty.mockResolvedValue([{
      path: "topic/Alpha.md",
      title: "Alpha",
      alias: null,
    }]);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner",
      { kind: "add", value: "[[topic/Alpha]]" },
      revision,
    );
  });

  it("offers Set value for a default and writes it as a Markdown property", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [ownerLinkField("markdown", false)],
      properties: [defaultOwner()],
    });
    await mount();

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set owner value"]')!;
    expect(root.querySelector('[data-origin="default"] .property-inspector-value')?.classList)
      .toContain("property-inspector-muted");
    expect(action.textContent).toBe("Set value");
    action.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner",
      { kind: "add", value: "[[Alpha]]" },
      revision,
    );
  });

  it("writes a Set value default through the app storage declared by the field", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [ownerLinkField("app", false)],
      properties: [defaultOwner()],
    });
    host.appProperty.mockResolvedValue({ present: false, value: null, heads: ["head-a"], conflicted: false });
    host.setAppProperty.mockResolvedValue({ heads: ["head-b"] });
    await mount();

    root.querySelector<HTMLButtonElement>('[aria-label="Set owner value"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.setAppProperty).toHaveBeenCalledWith("entry", "owner", "[[Alpha]]", ["head-a"]);
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("does not overwrite an app value written after its default was displayed", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [ownerLinkField("app", false)],
      properties: [defaultOwner()],
    });
    host.appProperty.mockResolvedValue({
      present: true,
      value: "[[Bravo]]",
      heads: ["head-new"],
      conflicted: false,
    });
    await mount();

    root.querySelector<HTMLButtonElement>('[aria-label="Set owner value"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.appProperty).toHaveBeenCalledWith("entry", "owner");
    expect(host.setAppProperty).not.toHaveBeenCalled();
    expect(root.querySelector(".property-inspector-message")?.textContent)
      .toContain("app value changed while this default was open");
  });

  it("does not overwrite an app value written after an empty link slot was displayed", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField("app")],
    });
    host.appProperty.mockResolvedValue({
      present: true,
      value: "[[Bravo]]",
      heads: ["head-new"],
      conflicted: false,
    });
    host.linkSuggestForProperty.mockResolvedValue([{
      path: "topic/Alpha.md",
      title: "Alpha",
      alias: null,
    }]);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.appProperty).toHaveBeenCalledWith("entry", "owner");
    expect(host.setAppProperty).not.toHaveBeenCalled();
    expect(root.querySelector(".property-inspector-message")?.textContent)
      .toContain("app value changed while this empty slot was open");
  });

  it("offers Set value for an explicit null default", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [ownerLinkField()],
      properties: [{ ...defaultOwner(), value: null }],
    });
    await mount();

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set owner value"]')!;
    expect(root.querySelector('[aria-label="owner"][role="combobox"]')).toBeNull();
    expect(root.querySelector('[data-origin="default"] .property-inspector-value')?.classList)
      .toContain("property-inspector-muted");
    action.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner",
      { kind: "add", value: null },
      revision,
    );
  });

  it("offers Set value only for fields with a default", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [defaultOwner()],
      fields: [ownerLinkField("markdown", false), { ...ownerLinkField(), key: "group" }],
    });
    await mount();

    expect(root.querySelector('[aria-label="Set owner value"]')?.textContent).toBe("Set value");
    expect(root.querySelector('[aria-label="Set group value"]')).toBeNull();
  });

  it("does not display a link choice as saved when its revision-checked write conflicts", async () => {
    applyMarkdownPatch.mockResolvedValue(false);
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField()],
    });
    host.linkSuggestForProperty.mockResolvedValue([{
      path: "topic/Alpha.md",
      title: "Alpha",
      alias: null,
    }]);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner",
      { kind: "add", value: "[[topic/Alpha]]" },
      revision,
    );
    expect(picker.value).toBe("");
    expect(root.querySelector(".property-inspector-message")?.textContent)
      .toContain("changed while this edit was prepared");
  });

  it("does not let a second picker choice race and clear the first selection", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField()],
    });
    host.linkSuggestForProperty.mockResolvedValue([
      { path: "topic/Alpha.md", title: "Alpha", alias: null },
      { path: "topic/Bravo.md", title: "Bravo", alias: null },
    ]);
    let resolvePatch!: (saved: boolean) => void;
    applyMarkdownPatch.mockReturnValue(new Promise((resolve) => { resolvePatch = resolve; }));
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const options = [...root.querySelectorAll<HTMLButtonElement>('[role="option"]')];
    options[0].click();
    options[1].click();
    resolvePatch(true);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledTimes(1);
    expect(picker.value).toBe("Alpha");
  });

  it("makes a choice in one link slot wait for the write of another", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField(), { ...ownerLinkField(), key: "group" }],
    });
    host.linkSuggestForProperty.mockImplementation((_path: string, field: string) => Promise.resolve([
      { path: `topic/${field}.md`, title: field, alias: null },
    ]));
    let resolvePatch!: (saved: boolean) => void;
    applyMarkdownPatch.mockReturnValue(new Promise((resolve) => { resolvePatch = resolve; }));
    await mount();

    const owner = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    const group = root.querySelector<HTMLInputElement>('[aria-label="group"][role="combobox"]')!;
    owner.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));
    group.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const ownerOption = owner.closest(".property-inspector-link-picker")!.querySelector<HTMLButtonElement>('[role="option"]')!;
    const groupOption = group.closest(".property-inspector-link-picker")!.querySelector<HTMLButtonElement>('[role="option"]')!;
    ownerOption.click();
    expect(applyMarkdownPatch).toHaveBeenCalledTimes(1);
    expect(group.disabled).toBe(false);
    groupOption.click();
    expect(applyMarkdownPatch).toHaveBeenCalledTimes(1);

    resolvePatch(true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(applyMarkdownPatch).toHaveBeenCalledTimes(2);
    expect([owner.value, group.value]).toEqual(["owner", "group"]);
  });

  it("restores the saved link after a revision-checked replacement conflicts", async () => {
    applyMarkdownPatch.mockResolvedValue(false);
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [ownerLinkField()],
      properties: [{
        ...defaultOwner(),
        value: "[[Existing]]",
        source_block_id: "entry",
        origin: "line",
        inheritance_depth: 0,
      }],
    });
    host.linkSuggestForNote.mockResolvedValue([{
      path: "topic/Alpha.md",
      title: "Alpha",
      alias: null,
    }]);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.value = "Alpha";
    picker.dispatchEvent(new Event("input", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner",
      { kind: "set", value: "[[Alpha]]" },
      revision,
    );
    expect(picker.value).toBe("Existing");
    expect(root.querySelector(".property-inspector-message")?.textContent)
      .toContain("changed while this edit was prepared");
  });

  it("sets an app-stored default once when the action is clicked twice", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [ownerLinkField("app", false)],
      properties: [defaultOwner()],
    });
    let resolveState!: (state: { value: null; heads: string[]; conflicted: false }) => void;
    host.appProperty.mockReturnValue(new Promise((resolve) => { resolveState = resolve; }));
    await mount();

    const action = root.querySelector<HTMLButtonElement>('[aria-label="Set owner value"]')!;
    action.click();
    action.click();
    expect(host.appProperty).toHaveBeenCalledTimes(1);

    resolveState({ value: null, heads: [], conflicted: false });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(host.setAppProperty).toHaveBeenCalledWith("entry", "owner", "[[Alpha]]", []);
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("does not overwrite an app value written after the inspector loaded", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      fields: [ownerLinkField("app", false)],
      properties: [defaultOwner()],
    });
    host.appProperty.mockResolvedValue({
      value: "[[Bravo]]",
      heads: ["new-head"],
      conflicted: false,
      present: true,
    });
    await mount();

    root.querySelector<HTMLButtonElement>('[aria-label="Set owner value"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.setAppProperty).not.toHaveBeenCalled();
    expect(root.querySelector(".property-inspector-message")?.textContent)
      .toContain("app value changed while this default was open");
  });

  it("keeps Unicode note names and aliases when two candidates share a title", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField()],
    });
    host.linkSuggestForProperty.mockResolvedValue([
      { path: "topic/München.md", title: "München", alias: "München entry" },
      { path: "archive/MÜNCHEN.md", title: "MÜNCHEN", alias: null },
    ]);
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(applyMarkdownPatch).toHaveBeenCalledWith(
      target,
      "owner",
      { kind: "add", value: "[[topic/München|München entry]]" },
      revision,
    );
  });

  it("shows no choices when property suggestions are unavailable", async () => {
    host.propertyInspector.mockResolvedValue({
      ...snapshot,
      properties: [],
      fields: [ownerLinkField()],
    });
    host.linkSuggestForProperty.mockRejectedValue(new Error("The note is unavailable."));
    await mount();

    const picker = root.querySelector<HTMLInputElement>('[aria-label="owner"][role="combobox"]')!;
    picker.focus();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.linkSuggestForProperty).toHaveBeenCalledWith("item.md", "owner", "", 12);
    expect(root.querySelector('[role="option"]')).toBeNull();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });
});
