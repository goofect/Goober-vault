// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const noteBlocks = vi.hoisted(() => vi.fn());
const openNote = vi.hoisted(() => vi.fn());
const focusEditorForNote = vi.hoisted(() => vi.fn());
vi.mock("../editor/registry", async (original) => ({
  ...(await original<typeof import("../editor/registry")>()),
  focusEditorForNote,
}));
vi.mock("../../host", async (original) => {
  const real = await original<typeof import("../../host")>();
  return { ...real, host: { ...real.host, noteBlocks } };
});
vi.mock("../../state/vault", async (original) => ({
  ...(await original<typeof import("../../state/vault")>()),
  openNote,
}));

import { setState } from "../../state/vault";
import { setCursorPosition } from "../editor/cursor";
import { Outline } from "./Outline";

const heading = (line: number, heading_path: string) => ({ kind: "heading", line, heading_path });
const listing = (...blocks: object[]) => ({ revision: { hash: "a" }, blocks });
const settle = () => new Promise((resolve) => setTimeout(resolve, 10));

let dispose: (() => void) | undefined;
let root: HTMLDivElement;
const rows = () => [...root.querySelectorAll<HTMLButtonElement>(".outline-row")];
const mount = async () => {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <Outline />, root);
  await settle();
};

beforeEach(() => {
  noteBlocks.mockReset();
  openNote.mockReset();
  focusEditorForNote.mockReset();
  setState({ current: "Alpha.md", indexVersion: 0 });
});
afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  setCursorPosition(null);
  setState({ vaultKey: null, current: null, indexVersion: 0, scrollToLine: null });
});

describe("note outline", () => {
  it("lists headings in order, indented by their nesting", async () => {
    noteBlocks.mockResolvedValue(listing(
      heading(1, "One"),
      { kind: "paragraph", line: 3, heading_path: null },
      heading(5, "One#C# and F#"),
      heading(7, "One#C# and F##Deep"),
      heading(9, "Two"),
    ));
    await mount();
    expect(noteBlocks).toHaveBeenCalledWith("Alpha.md");
    expect(rows().map((row) => [row.textContent, row.style.getPropertyValue("--depth")])).toEqual([
      ["One", "0"],
      ["C# and F#", "1"],
      ["Deep", "2"],
      ["Two", "0"],
    ]);
  });

  it("opens the note at the chosen heading, and again when chosen twice", async () => {
    noteBlocks.mockResolvedValue(listing(heading(4, "One")));
    await mount();
    setState("scrollToLine", 4);
    const seen: (number | null)[] = [];
    openNote.mockImplementation(async () => { seen.push((await import("../../state/vault")).state.scrollToLine); });
    rows()[0]!.click();
    await settle();
    expect(openNote).toHaveBeenCalledWith("Alpha.md", 4);
    expect(seen).toEqual([null]);
  });

  it("nests each heading's list inside the heading above it", async () => {
    noteBlocks.mockResolvedValue(listing(heading(1, "One"), heading(3, "One#Child"), heading(5, "One#Child#Grandchild"), heading(7, "Two")));
    await mount();
    const names = (list: Element) => [...list.children].map((item) => item.querySelector(":scope > button")!.textContent);
    const under = (item: Element) => item.querySelector(":scope > ul");
    const top = root.querySelector(".outline-list > ul")!;
    expect(names(top)).toEqual(["One", "Two"]);
    const child = under(top.children[0]!)!;
    expect(names(child)).toEqual(["Child"]);
    expect(names(under(child.children[0]!)!)).toEqual(["Grandchild"]);
    expect(under(top.children[1]!)).toBeNull();
  });

  it("marks the heading the cursor is under as current", async () => {
    noteBlocks.mockResolvedValue(listing(heading(3, "One"), heading(7, "One#Child")));
    await mount();
    const current = () => rows().filter((row) => row.getAttribute("aria-current") === "location").map((row) => row.textContent);
    expect(current()).toEqual([]);
    for (const [line, expected] of [[1, []], [3, ["One"]], [6, ["One"]], [9, ["Child"]]] as const) {
      setCursorPosition({ path: "Alpha.md", line, column: 1 });
      expect([line, current()]).toEqual([line, expected]);
    }
    setCursorPosition({ path: "Bravo.md", line: 9, column: 1 });
    expect(current()).toEqual([]);
  });

  it("moves focus to the note's text after opening at the heading", async () => {
    noteBlocks.mockResolvedValue(listing(heading(4, "One")));
    setState("vaultKey", "key");
    await mount();
    rows()[0]!.click();
    expect(focusEditorForNote).toHaveBeenCalledWith("key", "Alpha.md");
    expect(openNote.mock.invocationCallOrder[0]!).toBeLessThan(focusEditorForNote.mock.invocationCallOrder[0]!);
  });

  it("reloads when the note or the index changes", async () => {
    noteBlocks.mockResolvedValue(listing(heading(1, "One")));
    await mount();
    noteBlocks.mockResolvedValue(listing(heading(1, "Changed")));
    setState("indexVersion", 1);
    await settle();
    expect(rows().map((row) => row.textContent)).toEqual(["Changed"]);
    noteBlocks.mockResolvedValue(listing(heading(1, "Bravo")));
    setState("current", "Bravo.md");
    await settle();
    expect(noteBlocks).toHaveBeenLastCalledWith("Bravo.md");
    expect(rows().map((row) => row.textContent)).toEqual(["Bravo"]);
  });

  it("never lists the previous note's headings under the new one", async () => {
    noteBlocks.mockResolvedValue(listing(heading(1, "One")));
    await mount();
    noteBlocks.mockReturnValue(new Promise(() => {}));
    setState("current", "Bravo.md");
    await settle();
    expect(rows()).toEqual([]);
  });

  it("says when a note has no headings, or none is open", async () => {
    noteBlocks.mockResolvedValue(listing({ kind: "paragraph", line: 1, heading_path: null }));
    await mount();
    expect(root.textContent).toBe("No headings in this note.");
    setState("current", null);
    await settle();
    expect(root.textContent).toBe("No note open.");
  });

  it("shows why the headings could not be read, and reads them again", async () => {
    noteBlocks.mockRejectedValueOnce({ code: "not_a_note", message: "not a note: Alpha.md" })
      .mockResolvedValue(listing({ kind: "paragraph", line: 1, heading_path: null }));
    await mount();
    expect(root.querySelector("[role='alert']")?.textContent).toBe("not a note: Alpha.md");
    root.querySelector<HTMLButtonElement>(".panel-state-retry")!.click();
    await settle();
    expect(root.textContent).toBe("No headings in this note.");
  });
});
