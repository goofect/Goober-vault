// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { WorkspaceConflict } from "../../host";

const hostMock = vi.hoisted(() => ({
  workspaceConflicts: vi.fn(),
  resolveAppProperty: vi.fn(),
  schemaKeepWorking: vi.fn(),
}));
const editorMock = vi.hoisted(() => ({ sessions: [] as Array<{ path: () => string }> }));

vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));
vi.mock("../editor/registry", () => ({ conflictedEditorSessions: () => editorMock.sessions }));
vi.mock("../editor/ThreeWayCompare", () => ({
  ThreeWayCompare: (props: { session: { path: () => string } }) => {
    const element = document.createElement("div");
    element.className = "compare-test";
    element.textContent = props.session.path();
    return element;
  },
}));

import { setState } from "../../state/vault";
import { ConflictList } from "./ConflictList";

const waitForRender = () => new Promise((resolve) => setTimeout(resolve, 0));

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
  vi.clearAllMocks();
  hostMock.workspaceConflicts.mockResolvedValue([]);
  hostMock.resolveAppProperty.mockResolvedValue({});
  hostMock.schemaKeepWorking.mockResolvedValue({ outcome: "done" });
  editorMock.sessions = [];
  setState({ vaultKey: "Alpha", problemsVersion: 0, current: null, readOnly: false });
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  setState({ vaultKey: null, problemsVersion: 0, current: null, readOnly: false });
});

describe("ConflictList", () => {
  it("announces loading only until the first reply, not on each update", async () => {
    dispose = render(() => <ConflictList />, root);
    expect(root.textContent).toContain("Loading conflicts…");
    await waitForRender();
    const statuses = () => [...root.querySelectorAll("[role='status']")];
    const [none] = statuses();
    expect(none.textContent).toBe("No unresolved conflicts.");

    hostMock.workspaceConflicts.mockReturnValueOnce(new Promise(() => {}));
    setState("problemsVersion", 1);
    expect(statuses()).toEqual([none]);
  });

  it("drops an answer to Refresh that comes after another folder was opened", async () => {
    dispose = render(() => <ConflictList />, root);
    await waitForRender();
    let answer!: (conflicts: WorkspaceConflict[]) => void;
    hostMock.workspaceConflicts.mockReturnValueOnce(new Promise((resolve) => { answer = resolve; }));
    [...root.querySelectorAll<HTMLButtonElement>("button")].find((button) => button.textContent === "Refresh conflicts")!.click();
    setState("vaultKey", "Bravo");
    await waitForRender();

    answer([{ kind: "sync_copy", original: "Entry.md", copy: "Entry (conflict).md", provider: "generic" } as WorkspaceConflict]);
    await waitForRender();
    expect(root.textContent).toContain("No unresolved conflicts.");
  });

  it("preserves absent and explicit-null app values when resolving conflicts", async () => {
    const conflicts: WorkspaceConflict[] = [
      {
        kind: "app_property",
        entity: "entry-id",
        key: "field_status",
        value: null,
        present: false,
        heads: ["device-a:1", "device-b:1"],
      },
      {
        kind: "app_property",
        entity: "entry-id",
        key: "field_detail",
        value: null,
        present: true,
        heads: ["device-a:2", "device-b:2"],
      },
    ];
    hostMock.workspaceConflicts.mockResolvedValueOnce(conflicts);
    dispose = render(() => <ConflictList />, root);
    await waitForRender();

    const keepButtons = () => [...root.querySelectorAll<HTMLButtonElement>("button")]
      .filter((button) => button.textContent?.includes("Keep current value"));
    expect(keepButtons()).toHaveLength(2);
    keepButtons()[0].click();
    await waitForRender();
    expect(hostMock.resolveAppProperty).toHaveBeenNthCalledWith(
      1,
      "entry-id",
      "field_status",
      false,
      null,
      ["device-a:1", "device-b:1"],
    );

    keepButtons()[0].click();
    await waitForRender();
    expect(hostMock.resolveAppProperty).toHaveBeenNthCalledWith(
      2,
      "entry-id",
      "field_detail",
      true,
      null,
      ["device-a:2", "device-b:2"],
    );
    expect(root.textContent).toContain("No unresolved conflicts.");
  });

  it("shows schema conflicts and sync conflict copies", async () => {
    hostMock.workspaceConflicts.mockResolvedValueOnce([
      { kind: "schema", schema_id: "entry", path: ".notes-app/schemas/entry.json", working_hash: null, heads: ["a", "b"] },
      { kind: "sync_copy", copy: "entries/entry-PC.md", original: "entries/entry.md", provider: "sync" },
    ] satisfies WorkspaceConflict[]);
    dispose = render(() => <ConflictList />, root);
    await waitForRender();

    expect(root.textContent).toContain("Schema · entry");
    expect(root.textContent).toContain("Sync copy · entries/entry-PC.md");
    const keepSchema = [...root.querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent?.includes("Keep working schema"));
    expect(keepSchema?.disabled).toBe(true);
  });

  it("shows a three-way comparison for a dirty editor session", async () => {
    editorMock.sessions = [{ path: () => "entries/entry.md" }];
    dispose = render(() => <ConflictList />, root);
    await waitForRender();

    expect(root.textContent).toContain("Open editor conflicts");
    expect(root.querySelector(".compare-test")?.textContent).toBe("entries/entry.md");
  });
});
