// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { commands } from "../../commands";
import { commandIcons } from "./commandIcons";
import { commandUsed, matching, rank, recentCommands } from "./rank";

afterEach(() => localStorage.clear());

const list = ["Open folder", "New note", "Show problems", "Show tags", "Switch light and dark"]
  .map((title) => ({ id: title.toLowerCase().replaceAll(" ", "-"), title }));
const titles = (typed: string) => matching(list, typed).map((command) => command.title);

describe("palette matching", () => {
  it("finds a command by the start of its words or by their first letters", () => {
    expect(titles("sho pro")).toEqual(["Show problems"]);
    expect(titles("nn")).toEqual(["New note"]);
    expect(titles("LIGHT")).toEqual(["Switch light and dark"]);
    expect(titles("xyz")).toEqual([]);
    expect(rank("Show tags", "show-tags", "show")).toBeLessThan(rank("Open folder", "open-folder", "old")!);
  });

  it("puts the commands used last first, without letting them beat a better match", () => {
    commandUsed("show-tags");
    commandUsed("switch-light-and-dark");
    expect(titles("").slice(0, 3)).toEqual(["Switch light and dark", "Show tags", "Open folder"]);
    expect(titles("show")).toEqual(["Show tags", "Show problems"]);
    for (let i = 0; i < 12; i++) commandUsed(`c${i}`);
    expect(recentCommands()).toHaveLength(8);
    localStorage.setItem("notes.palette.recent", "not json");
    expect(recentCommands()).toEqual([]);
  });

  it("gives icons only to commands that exist", () => {
    const known = new Set(commands.map((command) => command.id));
    expect(Object.keys(commandIcons).filter((id) => !known.has(id))).toEqual([]);
  });
});
