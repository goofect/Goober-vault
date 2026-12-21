// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it } from "vitest";
import { setState } from "../../state/vault";
import { SearchResults } from "../search/Search";
import { Sidebar } from "./Sidebar";

let dispose: (() => void) | undefined;
let root: HTMLDivElement;

function mount(view: () => any) {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(view, root);
}

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  setState({ hits: [], query: "", info: null, sidebarView: "files" });
});

describe("search results semantics", () => {
  it("keeps results as real buttons and announces the count once", () => {
    setState({
      query: "alpha",
      hits: [
        { key: "a", kind: "name", path: "alpha.md", line: null, snippet: "" },
        { key: "b", kind: "name", path: "beta.md", line: null, snippet: "" },
      ] as never,
    });
    mount(() => <SearchResults />);
    const results = [...root.querySelectorAll<HTMLElement>(".result")];
    expect(results).toHaveLength(2);
    for (const result of results) expect(result.getAttribute("role")).toBeNull();
    expect(root.querySelector(".results")?.getAttribute("role")).toBe("group");
    const status = root.querySelectorAll("[role='status']");
    expect(status).toHaveLength(1);
    expect(status[0].textContent).toBe("2 results");
  });

  it("says when nothing matches, in the same live region", () => {
    setState({ query: "zzz", hits: [] });
    mount(() => <SearchResults />);
    expect(root.querySelector("[role='status']")?.textContent).toBe("Nothing matches “zzz”.");
  });
});

describe("sidebar view tabs", () => {
  it("has one Tab stop and moves between views with the arrow keys", () => {
    setState({ info: { name: "Vault", root: "/v", note_count: 0, scan_ms: 0 } as never, sidebarView: "files", entries: [] });
    mount(() => <Sidebar />);
    const tabs = [...root.querySelectorAll<HTMLButtonElement>("[role='tab']")];
    expect(tabs.map((tab) => tab.textContent)).toEqual(["Notes", "Tags", "Outline"]);
    expect(tabs.map((tab) => tab.tabIndex)).toEqual([0, -1, -1]);
    tabs[0].focus();
    tabs[0].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }));
    const selected = () => tabs.findIndex((tab) => tab.getAttribute("aria-selected") === "true");
    expect(selected()).toBe(1);
    expect(tabs.map((tab) => tab.tabIndex)).toEqual([-1, 0, -1]);
    expect(document.activeElement).toBe(tabs[1]);
    const press = (key: string) => (document.activeElement as HTMLElement)
      .dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
    for (const [key, index] of [["ArrowRight", 2], ["ArrowRight", 0], ["ArrowLeft", 2], ["Home", 0], ["End", 2], ["ArrowLeft", 1]] as const) {
      press(key);
      expect([key, selected()]).toEqual([key, index]);
      expect(document.activeElement).toBe(tabs[index]);
    }
  });
});
