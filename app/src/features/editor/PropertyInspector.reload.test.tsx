// @vitest-environment jsdom
// An index update reads the properties again. Rows that are still there must stay the
// same elements, so focus and a half-typed value survive, and nothing is submitted by
// an element being removed.
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ propertyInspector: vi.fn(), linkSuggestForNote: vi.fn() }));
vi.mock("../../host", () => ({ host, errorText: (error: unknown) => String(error) }));

import { PropertyInspector } from "./PropertyInspector";

const field = (key: string, value_type: string, extra: object = {}) =>
  ({ key, value_type, enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: null, widget: null, ...extra });
const property = (key: string, value_type: string, value: unknown, extra: object = {}) =>
  ({ key, value_type, value, source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [], ...extra });

/** A new object each time, as each reply from the host is. */
function snapshot(hash: string, values: Record<string, unknown> = {}) {
  const all = { status: "open", group: "Alpha", owner: "[[Alpha]]", entry: ["one"], ...values };
  const fields = [field("status", "text"), field("owner", "link"), field("entry", "list", { items: { type: "string" } })];
  return {
    revision: { size: 1, mtime_ms: 1, hash },
    target: { scope: "file" },
    breadcrumb: [{ target: { scope: "file" }, label: "item.md" }],
    fields,
    properties: [
      ...fields.filter(({ key }) => key in all && all[key as keyof typeof all] !== null)
        .map(({ key, value_type }) => property(key, value_type, all[key as keyof typeof all])),
      property("group", "text", all.group, { origin: "virtual" }),
    ],
    diagnostics: [],
    task_statuses: [],
    transitions: [],
  };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const patch = vi.fn();
let root: HTMLDivElement;
let dispose: (() => void) | undefined;
let update: (values?: Record<string, unknown>, hash?: string) => Promise<void>;

const control = <T extends HTMLElement = HTMLInputElement>(label: string) => root.querySelector<T>(`[aria-label="${label}"]`)!;
const type = (input: HTMLInputElement, value: string) => {
  input.focus();
  input.value = value;
  input.dispatchEvent(new InputEvent("input", { bubbles: true }));
};
const change = (input: HTMLElement) => input.dispatchEvent(new Event("change", { bubbles: true }));

beforeEach(async () => {
  vi.clearAllMocks();
  patch.mockResolvedValue(true);
  host.propertyInspector.mockResolvedValue(snapshot("a"));
  root = document.createElement("div");
  document.body.append(root);
  const [version, setVersion] = createSignal(1);
  update = async (values, hash = "b") => {
    host.propertyInspector.mockResolvedValue(snapshot(hash, values));
    setVersion((current) => current + 1);
    await settle();
  };
  dispose = render(() => (
    <PropertyInspector path="item.md" line={null} indexVersion={version()} disabled={() => false} applyMarkdownPatch={patch} />
  ), root);
  await settle();
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
});

describe("property rows across an index update", () => {
  it("keeps focus and a half-typed value, and saves it against the new revision", async () => {
    const input = control("status");
    type(input, "open-half");

    await update();

    expect(control("status")).toBe(input);
    expect(document.activeElement).toBe(input);
    expect(input.value).toBe("open-half");
    expect(patch).not.toHaveBeenCalled();

    change(input);
    await settle();
    expect(patch.mock.calls[0]![3].hash).toBe("b");
  });

  it("keeps a half-typed list item", async () => {
    const input = control("entry item 1");
    type(input, "one-half");

    await update();

    expect(control("entry item 1")).toBe(input);
    expect(input.value).toBe("one-half");
    expect(document.activeElement).toBe(input);
  });

  it("shows a changed value in the same element", async () => {
    const input = control("status");
    input.focus();

    await update({ status: "done" });

    expect(control("status")).toBe(input);
    expect(input.value).toBe("done");
    expect(document.activeElement).toBe(input);
  });

  it("saves nothing when a removed row fires change or blur", async () => {
    const input = control("status");
    type(input, "open-half");
    const item = control("entry item 1");
    type(item, "one-half");

    await update({ status: null, entry: ["two"] });
    // A browser fires these on a focused field as it is removed.
    change(input);
    item.dispatchEvent(new FocusEvent("blur"));
    await settle();

    expect(patch).not.toHaveBeenCalled();
    expect(control("entry item 1").value).toBe("two");
  });

  it("puts the stored value back when an edit is refused", async () => {
    patch.mockResolvedValue(false);
    const input = control("status");
    type(input, "refused");
    change(input);
    await settle();
    expect(input.value).toBe("open");

    const item = control("entry item 1");
    type(item, "refused");
    item.blur();
    await settle();
    expect(item.value).toBe("one");
  });

  it("shows a link changed elsewhere after one was chosen here", async () => {
    host.linkSuggestForNote.mockResolvedValue([{ path: "entry.md", title: "entry", alias: null, label: null, concept: null }]);
    const input = control("owner");
    type(input, "ent");
    await settle();
    root.querySelector<HTMLButtonElement>('[role="option"]')!.click();
    await settle();
    expect(input.value).toBe("[[entry]]");

    await update({ owner: "[[Bravo]]" });

    expect(control("owner")).toBe(input);
    expect(input.value).toBe("[[Bravo]]");
  });

  it("keeps focus on an inherited row's button and on the scope crumb", async () => {
    for (const element of [control<HTMLButtonElement>("Override group here"), root.querySelector<HTMLButtonElement>(".property-inspector-crumb")!]) {
      element.focus();
      await update(undefined, element.textContent!);
      expect(document.activeElement).toBe(element);
    }
  });
});
