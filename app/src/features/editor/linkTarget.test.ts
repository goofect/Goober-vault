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
});
