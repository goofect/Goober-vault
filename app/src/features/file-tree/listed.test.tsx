// @vitest-environment jsdom
// REQ-WRK-61: a note listed in another folder shows there as a row that opens it, and
// deleting that row takes it out of the folder without touching its file.
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { host, type TreeEntry } from "../../host";
import { pagesApi } from "../../host/api/pages";
import { setState, state } from "../../state/vault";
import { adoptFolders } from "../folders/noteFolders";
import { FileTree, rowActions } from "./FileTree";

const entries: TreeEntry[] = [
  { id: 0, path: "group", name: "group", depth: 0, kind: "folder", parent: null },
  { id: 1, path: "group/Alpha.md", name: "Alpha.md", depth: 1, kind: "note", parent: 0 },
  { id: 2, path: "topic", name: "topic", depth: 0, kind: "folder", parent: null },
  { id: 3, path: "topic/Beta.md", name: "Beta.md", depth: 1, kind: "note", parent: 2 },
];

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  adoptFolders({ notes: {} });
  setState({ entries: [], cursor: null, cursorVia: null, expanded: {} });
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

async function mount() {
  const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
  setState({ entries, expanded: { group: true, topic: true } });
  adoptFolders({ notes: { "group/Alpha.md": { topic: ["One"] } } });
  const root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <FileTree />, root);
  await new Promise((resolve) => setTimeout(resolve, 50));
  return root;
}

const names = (root: HTMLElement) => [...root.querySelectorAll(".tree-row .tree-name")].map((row) => row.textContent);
const key = (root: HTMLElement, name: string) =>
  root.querySelector("[role='tree']")!.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true }));

describe("a note listed in another folder", () => {
  it("shows after that folder's own files, and counts among them", async () => {
    const root = await mount();
    expect(names(root)).toEqual(["group", "Alpha.md", "topic", "Beta.md", "Alpha.md"]);
    const listed = root.querySelector<HTMLElement>(".tree-row[data-listed]")!;
    expect(listed.getAttribute("aria-level")).toBe("2");
    expect(listed.getAttribute("aria-posinset")).toBe("2");
    expect(listed.getAttribute("aria-setsize")).toBe("2");
    expect(listed.draggable).toBe(false);
    expect(new Set([...root.querySelectorAll(".tree-row")].map((row) => row.id)).size).toBe(5);
  });

  it("is taken out of the folder by Delete, never trashed", async () => {
    const set = vi.spyOn(pagesApi, "noteFolderSet").mockResolvedValue({ notes: {} });
    const trash = vi.spyOn(host, "pathTrash");
    const root = await mount();
    key(root, "End");
    expect(state.cursorVia).toBe("topic");
    expect(root.querySelector(".tree-row[aria-selected='true']")?.hasAttribute("data-listed")).toBe(true);
    key(root, "Delete");
    await vi.waitFor(() => expect(names(root)).toEqual(["group", "Alpha.md", "topic", "Beta.md"]));
    expect(set).toHaveBeenCalledWith("group/Alpha.md", "topic", null);
    expect(trash).not.toHaveBeenCalled();
  });

  it("offers to leave the folder where a note's own row offers the trash", async () => {
    await mount();
    const note = entries[1]!;
    const labels = (row: Parameters<typeof rowActions>[0]) => rowActions(row).map((item) => item.label);
    expect(labels(note)).toContain("Move to trash");
    expect(labels(note)).toContain("Show in other folders");
    expect(labels({ ...note, via: "topic" })).toContain("Remove from this folder");
    expect(labels({ ...note, via: "topic" })).not.toContain("Move to trash");
  });
});
