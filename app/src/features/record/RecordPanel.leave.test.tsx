// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ propertyInspector: vi.fn(), propertyPatchPreview: vi.fn(), noteOverlay: vi.fn() }));
vi.mock("../../host", () => ({ host: hostMock, errorText: (error: unknown) => String(error) }));

import { setState } from "../../state/vault";
import { acquireSession } from "../editor/registry";
import type { EditorSession } from "../editor/session";
import { RecordPanel } from "./RecordPanel";

const revision = { size: 5, mtime_ms: 1, hash: "revision-a" };
const target = { scope: "file" } as const;
const edits = [{ from: 0, to: 0, insert: "typed" }];
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  root?.remove();
});

describe("RecordPanel when the person leaves the note", () => {
  it("still puts the edit left in a box into that note, then saves and closes it", async () => {
    const order: string[] = [];
    const session = {
      vaultKey: "Alpha",
      registryKey: "Alpha entry.md",
      setNoteIdentityRegistrar: () => {},
      keepDraftsIn: () => {},
      keepHistoryIn: () => {},
      path: () => "entry.md",
      baseRevision: revision,
      text: "entry",
      generation: 4,
      status: () => ({ kind: "clean" }),
      applySessionEditsIfCurrent: vi.fn(() => { order.push("edit"); return true; }),
    } as unknown as EditorSession;
    const editor = acquireSession("Alpha", "entry.md", () => session, () => { order.push("close"); });
    hostMock.propertyInspector.mockResolvedValue({
      revision, target,
      breadcrumb: [{ target, label: "entry.md" }],
      fields: [],
      properties: [{ key: "status", value_type: "text", value: "old", source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] }],
      diagnostics: [], task_statuses: [], transitions: [],
    });
    hostMock.noteOverlay.mockResolvedValue(null);
    let answer!: (value: typeof edits) => void;
    hostMock.propertyPatchPreview.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    setState({ info: null, vaultKey: "Alpha", current: "entry.md", indexVersion: 1, readOnly: false, treeParents: null });
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <RecordPanel />, root);
    await settle();

    // Clicking another note leaves the box, then changes the note.
    const box = root.querySelector<HTMLInputElement>('[aria-label="status"]')!;
    box.value = "typed";
    box.dispatchEvent(new Event("change", { bubbles: true }));
    setState("current", "other.md");
    editor.release();
    await settle();
    answer(edits);
    await settle();

    expect(session.applySessionEditsIfCurrent).toHaveBeenCalledWith(edits, "inspector", "entry", 4);
    expect(order).toEqual(["edit", "close"]);
  });
});
