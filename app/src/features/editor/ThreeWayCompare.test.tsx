// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { EditorSession } from "./session";
import { ThreeWayCompare } from "./ThreeWayCompare";

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
});

async function show(base: string, draft: string, disk: string) {
  const session = {
    status: () => ({ kind: "conflict", reason: "changed_on_disk", disk: null }),
    conflictSnapshot: async () => ({ base, draft, disk, diskRevision: { size: 0, mtime_ms: 0, hash: "d" }, generation: 1 }),
  } as unknown as EditorSession;
  const root = document.body.appendChild(document.createElement("div"));
  dispose = render(() => <ThreeWayCompare session={session} />, root);
  await vi.waitFor(() => expect(root.querySelector(".editor-three-way-footer")).not.toBeNull());
  return root;
}

const precedes = (a: Element, b: Element) =>
  Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);

describe("ThreeWayCompare", () => {
  it("puts the conflicting changes first, folds the whole versions away, and keeps confirming in a footer", async () => {
    const root = await show("a\n", "mine\n", "theirs\n");
    const versions = root.querySelector<HTMLDetailsElement>("details")!;
    expect(versions.open).toBe(false);
    expect(versions.querySelectorAll("figure")).toHaveLength(3);
    expect(precedes(root.querySelector(".editor-three-way-hunks")!, versions)).toBe(true);
    expect(root.querySelector(".editor-three-way-footer button")!.textContent).toBe("Confirm selected changes");
  });

  it("shows the whole versions when there is no conflicting change to choose", async () => {
    const root = await show("a\nb\nc\n", "A\nb\nc\n", "a\nb\nC\n");
    expect(root.querySelector<HTMLDetailsElement>("details")!.open).toBe(true);
  });
});
