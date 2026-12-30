// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TrashEntry } from "../../host";

const host = vi.hoisted(() => ({ trashList: vi.fn(), trashRestore: vi.fn(), pathTrash: vi.fn() }));
vi.mock("../../host", async (original) => ({ ...(await original<typeof import("../../host")>()), host }));

import { setState, state } from "../../state/vault";
import { lastTrashed, trash, undoTrash } from "../file-tree/actions";
import TrashPanel from "./TrashPanel";

const alpha: TrashEntry = { name: "Alpha 2.md", kind: "note", from: "group/Alpha.md", trashed_ms: 1000 };
const other: TrashEntry = { name: "other", kind: "folder", from: null, trashed_ms: null };

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const rows = () => [...root.querySelectorAll("li")].map((row) => row.querySelector(".trash-name")!.textContent);
const button = (name: string) => root.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`);
async function show() {
  dispose = render(() => <TrashPanel />, root);
  await settle();
}

beforeEach(() => {
  vi.resetAllMocks();
  host.trashList.mockResolvedValue([alpha, other]);
  root = document.body.appendChild(document.createElement("div"));
  setState({ info: { name: "Vault" } as never, vaultKey: "a", readOnly: false, current: null, notice: null, error: null });
});
afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  setState({ info: null, vaultKey: null, readOnly: false, current: null });
});

describe("the trash (REQ-STO-30)", () => {
  it("lists what was deleted by its old name and place", async () => {
    await show();
    expect(rows()).toEqual(["Alpha", "other"]);
    const places = [...root.querySelectorAll(".trash-place")].map((place) => place.textContent);
    expect(places[0]).toMatch(/^from group, /);
    expect(places[1]).toBe("old place not known");
  });

  it("restores by the name in the trash and says where it went", async () => {
    await show();
    host.trashRestore.mockResolvedValue("group/Alpha 3.md");
    host.trashList.mockResolvedValue([other]);
    const pressed = button("Restore Alpha")!;
    pressed.focus();
    pressed.click();
    await settle();
    expect(host.trashRestore).toHaveBeenCalledWith("Alpha 2.md");
    expect(rows()).toEqual(["other"]);
    expect(root.querySelector(".trash-outcome")!.textContent).toBe("Restored Alpha 3.md to group. Alpha.md is taken.");
    expect(document.activeElement).toBe(button("Restore other"));
  });

  it("keeps the rows it has when the list is read again", async () => {
    await show();
    const kept = button("Restore other");
    host.trashList.mockResolvedValue([{ ...other }]);
    setState("indexVersion", state.indexVersion + 1);
    await settle();
    expect(rows()).toEqual(["other"]);
    expect(button("Restore other")).toBe(kept);
  });

  it("says why something could not be restored, and keeps it listed", async () => {
    await show();
    host.trashRestore.mockRejectedValue({ code: "io", message: "The disk is full." });
    button("Restore Alpha")!.click();
    await settle();
    expect(root.querySelector(".trash-outcome")!.textContent).toBe("The disk is full.");
    expect(rows()).toEqual(["Alpha", "other"]);
  });

  it("only lists in a read-only folder", async () => {
    setState("readOnly", true);
    await show();
    expect(rows()).toEqual(["Alpha", "other"]);
    expect(root.querySelector("button")).toBeNull();
  });

  it("says when it is empty, and offers to read again after a failure", async () => {
    host.trashList.mockRejectedValueOnce({ code: "io", message: "No access." });
    await show();
    expect(root.textContent).toContain("The trash could not be read: No access.");
    host.trashList.mockResolvedValue([]);
    root.querySelector("button")!.click();
    await settle();
    expect(root.textContent).toContain("The trash is empty.");
  });
});

describe("undoing a delete", () => {
  it("brings the note back and opens it again", async () => {
    setState("current", "group/Alpha.md");
    host.pathTrash.mockResolvedValue(".trash/Alpha 2.md");
    host.trashRestore.mockResolvedValue("group/Alpha.md");
    await trash("group/Alpha.md");
    expect(state.current).toBeNull();
    await undoTrash();
    expect(host.trashRestore).toHaveBeenCalledWith("Alpha 2.md");
    expect(state.current).toBe("group/Alpha.md");
    expect(state.notice).toBe("Restored Alpha.md to group.");
    expect(lastTrashed()).toBeNull();
  });

  it("opens the note that was open in a deleted folder, where the folder now is", async () => {
    setState("current", "group/Alpha.md");
    host.pathTrash.mockResolvedValue(".trash/group");
    host.trashRestore.mockResolvedValue("group 2");
    await trash("group");
    await undoTrash();
    expect(state.current).toBe("group 2/Alpha.md");
  });

  it("is not offered in another folder", async () => {
    host.pathTrash.mockResolvedValue(".trash/Alpha.md");
    await trash("Alpha.md");
    setState("vaultKey", "b");
    expect(lastTrashed()).toBeNull();
    await undoTrash();
    expect(host.trashRestore).not.toHaveBeenCalled();
  });
});
