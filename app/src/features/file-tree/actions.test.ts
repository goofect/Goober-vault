// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";

const calls = vi.hoisted(() => [] as string[]);
vi.mock("../../host", () => {
  const rewrite = (name: string) => async () => {
    calls.push(name);
    return { moved: [], rewritten: [], skipped: [] };
  };
  return { errorText: String, host: { pathRename: rewrite("rename"), renameUndo: rewrite("undo") } };
});
vi.mock("../editor/registry", () => ({
  saveOpenNotes: async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
    calls.push("saved");
  },
}));

const { moveTo, renameFromTitle, undoRename } = await import("./actions");

describe("renames that rewrite notes", () => {
  it("save the open notes first, so no unsaved text is left behind the rewrite", async () => {
    await moveTo("Alpha.md", "group/Alpha.md");
    await renameFromTitle("group/Alpha.md", "Omega");
    await undoRename();
    expect(calls).toEqual(["saved", "rename", "saved", "rename", "saved", "undo"]);
  });
});
