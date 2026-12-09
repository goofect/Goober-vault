// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ propertyInspector: vi.fn() }));
vi.mock("../../host", () => ({
  host,
  errorText: (error: unknown) => String(error),
}));

import { PropertyInspector } from "./PropertyInspector";

const fileTarget = { scope: "file" } as const;
const entryTarget = { scope: "block", block_id: "entry" } as const;
const applyMarkdownPatch = vi.fn();
const snapshot = {
  revision: { size: 0, mtime_ms: 0, hash: "item" },
  target: fileTarget,
  breadcrumb: [
    { target: fileTarget, label: "item.md" },
    { target: entryTarget, label: "entry" },
  ],
  fields: [],
  properties: [],
  diagnostics: [],
  task_statuses: [],
  transitions: [],
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
  vi.clearAllMocks();
  host.propertyInspector.mockResolvedValue(snapshot);
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
});

describe("PropertyInspector scope navigation", () => {
  it("loads the selected breadcrumb scope", async () => {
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

    const button = [...root.querySelectorAll<HTMLButtonElement>('[aria-label="Property scope"] button')]
      .find((item) => item.textContent === "entry");
    expect(button).toBeDefined();
    button!.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(host.propertyInspector).toHaveBeenLastCalledWith("item.md", 8, entryTarget);
  });
});
