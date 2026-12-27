import { describe, expect, it } from "vitest";

import { VIEW_SOURCES, viewSources } from "./viewSources";

describe("view sources", () => {
  it("takes a board panel's items from a saved view only, which says what to group by", () => {
    expect(viewSources("board")).toEqual(["view"]);
    expect(viewSources("list")).toEqual(VIEW_SOURCES);
  });
});
