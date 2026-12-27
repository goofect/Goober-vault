// @vitest-environment jsdom
import { render } from "solid-js/web";
import { describe, expect, it, vi } from "vitest";

vi.mock("../../host", async (original) => ({
  ...(await original<typeof import("../../host")>()),
  host: { tagList: () => Promise.resolve([{ name: "group/entry", notes: 1 }]) },
}));

import { TagList } from "./TagList";

describe("a nested tag", () => {
  it("has a row for a parent that no note is tagged with", async () => {
    const root = document.createElement("div");
    const dispose = render(() => <TagList />, root);
    await vi.waitFor(() => expect([...root.querySelectorAll(".tag-name")].map((name) => name.textContent)).toEqual(["group", "entry"]));
    dispose();
  });
});
