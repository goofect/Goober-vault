// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  propertyInspector: vi.fn(),
  linkSuggestForNote: vi.fn().mockResolvedValue([]),
  linkSuggestForProperty: vi.fn().mockResolvedValue([]),
}));
vi.mock("../../host", () => ({
  host,
  errorText: (error: unknown) => String(error),
}));

import { PropertyInspector } from "./PropertyInspector";

const target = { scope: "file" } as const;
const revision = { size: 5, mtime_ms: 1, hash: "item" };
const applyMarkdownPatch = vi.fn();
const row = (key: string, value: unknown, origin: string) => ({ key, value_type: "list", value, source_block_id: null, origin, inheritance_depth: 0, conflicted: false, diagnostics: [] });
const snapshot = {
  revision,
  target,
  breadcrumb: [{ target, label: "item.md" }],
  fields: [],
  local: [],
  properties: [
    row("owner", ["[[Zed]]", "[[Gamma]]"], "frontmatter"),
    row("owner", ["[[Eta]]"], "virtual"),
  ],
  diagnostics: [],
  task_statuses: [],
  transitions: [],
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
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

describe("PropertyInspector with a note that others point at", () => {
  it("edits only the note's own items and offers no override of them", async () => {
    dispose = render(() => (
      <PropertyInspector path="item.md" line={null} indexVersion={1} disabled={() => false} applyMarkdownPatch={applyMarkdownPatch} />
    ), root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const chips = [...root.querySelectorAll<HTMLInputElement>('[aria-label="owner list items"] input')];
    expect(chips.map((chip) => chip.value)).toEqual(["Zed", "Gamma"]);
    expect(root.querySelector('[aria-label="Override owner here"]')).toBeNull();
    expect(root.querySelector(".property-inspector-list-inherited")!.textContent).toContain("Eta");

    root.querySelector<HTMLButtonElement>('[aria-label="Remove owner item 1"]')!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(applyMarkdownPatch).toHaveBeenCalledWith(target, "owner", { kind: "remove_list_item", value: 0 }, revision);
  });
});
