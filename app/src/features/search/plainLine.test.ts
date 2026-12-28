import { describe, expect, it } from "vitest";
import { linkWords, markWords, plainLine, startNear } from "./plainLine";

describe("a line as it reads", () => {
  it("drops link brackets and leading marks", () => {
    expect(plainLine("- [ ] See [[Alpha#Group one]] and [[Beta|the second]], then [here](Gamma.md)."))
      .toBe("See Alpha › Group one and the second, then here.");
    expect(plainLine("> ## Heading")).toBe("Heading");
  });

  it("starts near a word that sits far along", () => {
    expect(linkWords("Group/Alpha.md#One")).toBe("Alpha");
    const line = `${"word ".repeat(20)}Alpha follows`;
    expect(startNear(line, "Alpha")).toBe("…word word word word Alpha follows");
    expect(startNear("Alpha follows", "Alpha")).toBe("Alpha follows");
  });

  it("marks words from their start, whatever the case or script", () => {
    const marked = (text: string, words: string[]) => markWords(text, words).filter((part) => part.hit).map((part) => part.text);
    expect(marked("Zebra zebras, not a bizebra", ["zebra"])).toEqual(["Zebra", "zebra"]);
    expect(marked("項目 (a+b) here", ["項目", "(a+b)"])).toEqual(["項目", "(a+b)"]);
    expect(markWords("plain", [])).toEqual([{ text: "plain", hit: false }]);
  });
});

it("marks a word whatever accents either side has", () => {
  const marked = (text: string, word: string) => markWords(text, [word]).filter((part) => part.hit).map((part) => part.text);
  expect(marked("The café here", "cafe")).toEqual(["café"]);
  expect(marked("The cafe here", "café")).toEqual(["cafe"]);
  expect(marked("The cafe\u0301 here", "cafe")).toEqual(["cafe\u0301"]);
});
