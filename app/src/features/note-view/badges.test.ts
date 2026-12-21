import { describe, expect, it } from "vitest";
import type { NoteBadge } from "../../host";
import { previewBadge, statusBadge } from "./badges";

const note = (over: Partial<NoteBadge>): NoteBadge => ({
  path: "Item.md", status: "active", redirect: null, redirect_kind: null, labels: [], ...over,
});
const entry = { entity_id: "e", kind: "note", path: "Entry.md", title: "Entry" };

describe("note badges", () => {
  it("says what happened to a replaced note and where it went", () => {
    expect(statusBadge(note({ status: "merged", redirect: entry, redirect_kind: "merged_into" }))).toBe("merged \u2192 Entry");
    expect(statusBadge(note({ status: "deprecated" }))).toBe("deprecated");
    expect(statusBadge(note({ redirect: entry, redirect_kind: "replaced_by" }))).toBe("replaced by \u2192 Entry");
  });

  it("is empty for a note that only has extra labels in a suggestion", () => {
    expect(statusBadge(note({ labels: ["Nick"] }))).toBeNull();
  });

  it("adds the extra labels to the preview line", () => {
    expect(previewBadge(note({ labels: ["Nick", "Alt"] }))).toBe("also called Nick, Alt");
    expect(previewBadge(note({ status: "split", labels: ["Nick"] }))).toBe("split \u00b7 also called Nick");
    expect(previewBadge(note({}))).toBeNull();
  });
});
