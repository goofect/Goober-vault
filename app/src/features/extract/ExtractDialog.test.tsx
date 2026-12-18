// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { hostMock } = vi.hoisted(() => ({
  hostMock: {
    constructorSelection: vi.fn(),
    blockExtractPlan: vi.fn(),
    blockExtractCommit: vi.fn(),
  },
}));
vi.mock("../../host", () => ({ host: hostMock, errorText: (error: unknown) => String(error) }));

import { ExtractDialog } from "./ExtractDialog";
import { openExtractDialog, suggestedTitle } from "./extractState";

const revision = { hash: "h", size: 1, mtime_ms: 1 } as never;
const source = { note: "Source.md", block_id: "b1" };
const summary = {
  move_id: "m1",
  source,
  destination: "Topic.md",
  title: "Topic",
  source_revision: revision,
  referrers: [{ note: "Source.md", revision }, { note: "Ref.md", revision }],
};
let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  root = document.createElement("div");
  document.body.append(root);
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", {
    configurable: true,
    value(this: HTMLDialogElement) { this.setAttribute("open", ""); },
  });
  Object.defineProperty(HTMLDialogElement.prototype, "close", {
    configurable: true,
    value(this: HTMLDialogElement) {
      this.removeAttribute("open");
      this.dispatchEvent(new Event("close"));
    },
  });
  for (const mock of Object.values(hostMock)) mock.mockReset();
  hostMock.constructorSelection.mockResolvedValue({ schema_ids: ["alpha"], selected_schema_id: null });
  dispose = render(() => <ExtractDialog />, root);
});

afterEach(() => {
  dispose?.();
  root.remove();
});

describe("suggestedTitle", () => {
  it("strips markers, anchors and path characters", () => {
    expect(suggestedTitle("## Topic ^abc")).toBe("Topic");
    expect(suggestedTitle("- [ ] Do a/b")).toBe("Do a b");
    expect(suggestedTitle("> quote")).toBe("quote");
  });
});

describe("ExtractDialog", () => {
  it("plans with the confirmed title and no schema, shows the destination, then commits that plan", async () => {
    hostMock.blockExtractPlan.mockResolvedValue(summary);
    hostMock.blockExtractCommit.mockResolvedValue({});
    const onExtracted = vi.fn();
    openExtractDialog({ source, expectedSource: revision, title: "Topic", onExtracted });
    await flush();

    root.querySelector("form")!.requestSubmit();
    await flush();
    expect(hostMock.blockExtractPlan).toHaveBeenCalledWith(source, null, "Topic", revision);
    expect(root.textContent).toContain("Topic.md");
    expect(root.textContent).toContain("Ref.md");

    root.querySelector<HTMLButtonElement>("[data-extract-commit]")!.click();
    await flush();
    expect(hostMock.blockExtractCommit).toHaveBeenCalledWith("m1");
    expect(onExtracted).toHaveBeenCalled();
    expect(root.querySelector("dialog")!.hasAttribute("open")).toBe(false);
  });

  it("drops the reviewed plan when the title changes, so a commit needs a new review", async () => {
    hostMock.blockExtractPlan.mockResolvedValue(summary);
    openExtractDialog({ source, expectedSource: revision, title: "Topic" });
    await flush();
    root.querySelector("form")!.requestSubmit();
    await flush();
    expect(root.querySelector("[data-extract-commit]")).not.toBeNull();

    const input = root.querySelector<HTMLInputElement>("#extract-dialog-name")!;
    input.value = "Other";
    input.dispatchEvent(new InputEvent("input", { bubbles: true }));
    await flush();
    expect(root.querySelector("[data-extract-commit]")).toBeNull();
    expect(hostMock.blockExtractCommit).not.toHaveBeenCalled();
  });

  it("shows a refusal and writes nothing", async () => {
    hostMock.blockExtractPlan.mockRejectedValue("already_exists: Topic.md");
    openExtractDialog({ source, expectedSource: revision, title: "Topic" });
    await flush();
    root.querySelector("form")!.requestSubmit();
    await flush();
    expect(root.querySelector("[role=alert]")!.textContent).toContain("already_exists");
    expect(hostMock.blockExtractCommit).not.toHaveBeenCalled();
  });
});
