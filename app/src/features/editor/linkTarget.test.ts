import { describe, expect, it } from "vitest";
import { linkSpanAt } from "./linkTarget";

describe("link target source positions", () => {
  it("points into the wikilink target after an alias", () => {
    const line = "Read [[Alpha|Alpha description]]";
    const span = linkSpanAt(line, line.indexOf("[[") + 2);

    expect(span?.target).toBe("Alpha");
    expect(span?.targetFrom).toBe(line.indexOf("[[") + 2);
  });

  it("points into the Markdown destination when its title repeats it", () => {
    const line = 'Read [Alpha](Alpha "Alpha")';
    const span = linkSpanAt(line, line.indexOf("["));

    expect(span?.target).toBe("Alpha");
    expect(span?.targetFrom).toBe(line.indexOf("(Alpha") + 1);
  });

  it("leaves the table's backslash out of an aliased link in a cell", () => {
    const line = "| [[Alpha\\|x]] |";
    const span = linkSpanAt(line, line.indexOf("Alpha"));

    expect(span?.target).toBe("Alpha");
    expect(span?.to).toBe(line.indexOf("]]") + 2);
  });

  it("takes a whole destination written in angle brackets", () => {
    const line = 'Read [x](<My note (old).md> "Title")';
    const span = linkSpanAt(line, line.indexOf("["));

    expect(span?.target).toBe("My note (old).md");
    expect(span?.targetFrom).toBe(line.indexOf("My"));
    expect(span?.to).toBe(line.length);
  });
});
