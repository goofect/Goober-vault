// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";

const openNote = vi.hoisted(() => vi.fn());
vi.mock("../../state/vault", async (load) => ({ ...(await load<typeof import("../../state/vault")>()), openNote }));

import { SearchResults } from "./Search";
import { setState } from "../../state/vault";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  root.remove();
  setState({ hits: [], query: "" });
});

describe("SearchResults", () => {
  it("groups the lines of one note under its name and marks the words", () => {
    setState({
      query: "zebra",
      hits: [
        { key: "a", kind: "text", path: "Group/Entry.md", line: 3, snippet: "- A [[zebra]] here" },
        { key: "b", kind: "text", path: "Other.md", line: 1, snippet: "Zebras" },
        { key: "c", kind: "text", path: "Group/Entry.md", line: 9, snippet: "zebra again" },
      ] as never,
    });
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <SearchResults />, root);

    const groups = [...root.querySelectorAll(".result-group")];
    expect(groups.map((group) => group.getAttribute("aria-label"))).toEqual(["Group/Entry", "Other"]);
    expect(groups[0]!.querySelector(".result-note")!.textContent).toBe("EntryGroup");
    expect([...groups[0]!.querySelectorAll(".result-snippet")].map((line) => line.textContent)).toEqual(["A zebra here", "zebra again"]);
    expect([...root.querySelectorAll("mark")].map((mark) => mark.textContent)).toEqual(["zebra", "zebra", "Zebra"]);

    const rows = [...root.querySelectorAll<HTMLButtonElement>(".result")];
    rows[0]!.focus();
    rows[0]!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(document.activeElement).toBe(rows[1]);
    rows[1]!.click();
    expect(openNote).toHaveBeenCalledWith("Group/Entry.md", 9);
  });
});
