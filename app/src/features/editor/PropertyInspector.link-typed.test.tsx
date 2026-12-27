// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ propertyInspector: vi.fn(), linkSuggestForNote: vi.fn(), linkSuggestForProperty: vi.fn() }));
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
  fields: [{ key: "owner", value_type: "link", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "frontmatter", widget: null }],
  properties: [{ key: "owner", value_type: "link", value: "[[Gone]]", source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] }],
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
  host.linkSuggestForNote.mockResolvedValue([]);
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
const box = () => root.querySelector<HTMLInputElement>('[aria-label="owner"]')!;
async function type(text: string) {
  box().focus();
  box().value = text;
  box().dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
}
const enter = async () => {
  box().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  await settle();
};

describe("PropertyInspector link box", () => {
  it("shows the stored link again, and says so, when typed text is left without picking a note", async () => {
    await type("Gonex");
    box().blur();
    await settle();
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
    expect(box().value).toBe("Gone");
    expect(root.querySelector(".property-inspector-message")!.textContent).toContain("owner was not saved");
  });

  it("links to a typed name that no note matches on Enter", async () => {
    await type("Gamma");
    await enter();
    expect(applyMarkdownPatch).toHaveBeenCalledWith(target, "owner", { kind: "set", value: "[[Gamma]]" }, revision);
  });

  it("leaves the Enter that accepts an input method's candidate to the input method", async () => {
    await type("Gam");
    // WebKit's form: sent after the composition ended, marked only by the key code.
    for (const init of [{ isComposing: true }, { keyCode: 229 }]) {
      box().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, ...init }));
      await settle();
    }
    expect(applyMarkdownPatch).not.toHaveBeenCalled();
    expect(box().value).toBe("Gam");
  });

  it("keeps the typed text while the focus is on a suggestion", async () => {
    host.linkSuggestForNote.mockResolvedValue([{ path: "Gamma.md", title: "Gamma", alias: null, concept: null, label: null }]);
    await type("Gam");
    box().dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }));
    await settle();
    expect((document.activeElement as HTMLElement).getAttribute("role")).toBe("option");
    expect(box().value).toBe("Gam");
    (document.activeElement as HTMLElement).click();
    await settle();
    expect(applyMarkdownPatch).toHaveBeenCalledWith(target, "owner", { kind: "set", value: "[[Gamma]]" }, revision);
  });
});
