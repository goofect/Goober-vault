// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const noteBlocks = vi.hoisted(() => vi.fn());
const openNote = vi.hoisted(() => vi.fn());
vi.mock("../../host", async (original) => {
  const real = await original<typeof import("../../host")>();
  return { ...real, host: { ...real.host, noteBlocks } };
});
vi.mock("../../state/vault", async (original) => ({
  ...(await original<typeof import("../../state/vault")>()),
  openNote,
}));

import { setState } from "../../state/vault";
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
  setState({ current: "Alpha.md", indexVersion: 0 });
});
afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  setState({ current: null, indexVersion: 0, scrollToLine: null });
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

  it("shows why the headings could not be read", async () => {
    noteBlocks.mockRejectedValue({ code: "not_a_note", message: "not a note: Alpha.md" });
    await mount();
    expect(root.textContent).toBe("not a note: Alpha.md");
  });
});
