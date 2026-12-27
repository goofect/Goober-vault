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
const field = (key: string, value_type: string, extra: object = {}) => ({ key, value_type, enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "frontmatter", widget: null, ...extra });
const property = (key: string, value_type: string, value: unknown) => ({ key, value_type, value, source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] });
const snapshot = {
  revision,
  target,
  breadcrumb: [{ target, label: "item.md" }],
  fields: [
    field("status", "enum", { enum_values: ["open", "done"] }),
    field("due", "date"),
    field("flag", "boolean"),
    field("count", "number"),
    field("rank", "number", { widget: "rating", minimum: 1, maximum: 5 }),
    field("zulu", "datetime"),
    field("plain", "datetime"),
    field("topics", "list"),
    field("notes", "list"),
  ],
  properties: [
    property("status", "text", "nope"),
    property("due", "text", "soon"),
    property("flag", "text", "maybe"),
    property("count", "text", "many"),
    property("rank", "number", 9),
    property("zulu", "datetime", "2026-01-05T10:30:00+02:00"),
    property("plain", "datetime", "2026-01-05T10:30:00"),
    property("topics", "text", "Alpha"),
    property("notes", "text", "first line\nsecond line\n"),
  ],
  local: [],
  diagnostics: [],
  task_statuses: [],
  transitions: [],
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(async () => {
  vi.clearAllMocks();
  host.propertyInspector.mockResolvedValue(snapshot);
  applyMarkdownPatch.mockResolvedValue(true);
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => (
    <PropertyInspector path="item.md" line={null} indexVersion={1} disabled={() => false} applyMarkdownPatch={applyMarkdownPatch} />
  ), root);
  await settle();
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
});

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const control = (label: string) => root.querySelector<HTMLInputElement | HTMLSelectElement>(`[aria-label="${label}"]`)!;
const shown = (label: string) => {
  const element = control(label);
  return element instanceof HTMLSelectElement ? element.selectedOptions[0].textContent : element.value;
};
const hint = (label: string) => control(label).closest(".property-inspector-row")!.querySelector(".property-inspector-invalid")?.textContent;
async function change(label: string, value: string) {
  control(label).value = value;
  control(label).dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
}

describe("PropertyInspector with a stored value its control cannot hold", () => {
  it("shows the stored text and what is wrong with it, and writes nothing", () => {
    expect(shown("status")).toBe("nope");
    expect(shown("due")).toBe("soon");
    expect(shown("flag")).toBe("maybe");
    expect(shown("count")).toBe("many");
    expect(shown("rank")).toBe("9");
    for (const label of ["status", "due", "flag", "count", "rank"]) {
      expect(hint(label)).toBeTruthy();
      expect(control(label).getAttribute("aria-invalid")).toBe("true");
    }
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("shows what a list field holds when that is not a list", () => {
    for (const [key, value] of [["topics", "Alpha"], ["notes", "first line\nsecond line\n"]]) {
      const list = root.querySelector(`[aria-label="${key} read-only list"]`)!;
      expect(list.querySelector(".property-inspector-multiline")?.textContent).toBe(value);
      expect(list.textContent).toContain("Not a list.");
      expect(list.querySelector("button")!.textContent).toBe("Edit YAML");
    }
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
  });

  it("shows a datetime with a time zone as written, without calling it wrong", () => {
    expect(shown("zulu")).toBe("2026-01-05T10:30:00+02:00");
    expect(hint("zulu")).toBeUndefined();
    expect((control("plain") as HTMLInputElement).type).toBe("datetime-local");
    expect(shown("plain")).toContain("2026-01-05T10:30");
  });

  it("writes a choice made in place of the wrong value", async () => {
    await change("status", "1");
    await change("flag", "false");
    await change("due", "2026-12-09");
    await change("zulu", "2026-01-06T10:30:00Z");
    expect(applyMarkdownPatch.mock.calls.map((call) => [call[1], call[2].value])).toEqual([
      ["status", "done"], ["flag", false], ["due", "2026-12-09"], ["zulu", "2026-01-06T10:30:00Z"],
    ]);
  });

  it("refuses text that is still not of the type", async () => {
    await change("due", "later");
    await change("zulu", "noon");
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
    expect(root.querySelector(".property-inspector-message")!.textContent).toContain("not saved");
    expect(shown("due")).toBe("soon");
  });
});
