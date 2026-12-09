// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ propertyInspector: vi.fn() }));
vi.mock("../../host", () => ({
  host,
  errorText: (error: unknown) => String(error),
}));

import { PropertyInspector } from "./PropertyInspector";

describe("PropertyInspector diagnostics", () => {
  let root: HTMLDivElement | undefined;
  let dispose: (() => void) | undefined;

  afterEach(() => {
    dispose?.();
    root?.remove();
    dispose = undefined;
    root = undefined;
  });

  it("keeps informational issues in the inspector and reports the active scope to its pane", async () => {
    host.propertyInspector.mockResolvedValue({
      revision: { size: 4, mtime_ms: 1, hash: "item" },
      target: { scope: "file" },
      breadcrumb: [],
      fields: [],
      properties: [{
        key: "status",
        value_type: "text",
        value: "Alpha",
        source: null,
        source_block_id: null,
        origin: "frontmatter",
        axis: null,
        inheritance_depth: 0,
        conflicted: false,
        diagnostics: [{
          code: "value_note",
          message: "This value has an informational note.",
          block_id: null,
          span: null,
          source: null,
          severity: "info",
        }],
      }],
      diagnostics: [],
      task_statuses: [],
      transitions: [],
    });
    const onDiagnostics = vi.fn();
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => (
      <PropertyInspector
        path="item.md"
        line={1}
        indexVersion={1}
        disabled={() => false}
        onDiagnostics={onDiagnostics}
        applyMarkdownPatch={async () => true}
      />
    ), root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const inspectorIssues = root.querySelector('[aria-label="Property value diagnostics"]');
    expect(inspectorIssues?.textContent).toContain("Info");
    expect(inspectorIssues?.textContent).toContain("status");
    expect(onDiagnostics).toHaveBeenLastCalledWith([
      expect.objectContaining({
        key: "status",
        diagnostic: expect.objectContaining({ severity: "info" }),
      }),
    ]);
  });
});
