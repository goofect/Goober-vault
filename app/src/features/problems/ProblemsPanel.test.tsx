// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { WorkspaceProblem } from "../../host";

const hostMock = vi.hoisted(() => ({ workspaceProblems: vi.fn() }));

vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));

import { setState } from "../../state/vault";
import { ProblemsPanel } from "./ProblemsPanel";

function problem(index: number): WorkspaceProblem {
  return {
    path: `entries/entry-${index}.md`,
    code: "schema_value_invalid",
    message: `Entry ${index} has an invalid value.`,
    severity: index % 2 === 0 ? "warning" : "error",
    key: "field_status",
  };
}

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");

beforeEach(() => {
  vi.clearAllMocks();
  hostMock.workspaceProblems.mockResolvedValue([]);
  const rect = {
    x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240,
    toJSON() {},
  };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 720 });
  setState({ vaultKey: "Alpha", indexVersion: 0, problemsVersion: 0, diagnostics: [] });
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  if (clientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", clientWidth);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
  vi.unstubAllGlobals();
  setState({ vaultKey: null, indexVersion: 0, problemsVersion: 0, diagnostics: [] });
});

describe("ProblemsPanel", () => {
  it("keeps the DOM bounded and labels severity and row position for a large result", async () => {
    hostMock.workspaceProblems.mockResolvedValueOnce(Array.from({ length: 10_000 }, (_, index) => problem(index)));
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const list = root.querySelector<HTMLElement>("[role='list']")!;
    const rows = root.querySelectorAll("[role='listitem']");
    expect(rows.length).toBeGreaterThan(8);
    expect(rows.length).toBeLessThan(100);
    expect(list.getAttribute("aria-label")).toBe("Active diagnostics");
    expect(root.querySelector("[role='listitem']")?.getAttribute("aria-setsize")).toBe("10000");
    expect(root.querySelector("[role='listitem']")?.getAttribute("aria-label")).toContain("warning");
    expect(root.querySelector(".problems-panel-header")?.textContent).toContain("10,000 diagnostics");
  });

  it("reloads when the indexed workspace changes", async () => {
    hostMock.workspaceProblems
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([problem(1)]);
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    setState("problemsVersion", 1);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(hostMock.workspaceProblems).toHaveBeenCalledTimes(2);
    expect(root.textContent).toContain("entries/entry-1.md");
  });

  it("reports an endpoint failure in the panel", async () => {
    hostMock.workspaceProblems.mockRejectedValueOnce(new Error("index unavailable"));
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(root.querySelector("[role='alert']")?.textContent).toContain("index unavailable");
  });
});
