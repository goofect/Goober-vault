// @vitest-environment jsdom
import { createSignal, Show } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  tagList: vi.fn(async () => [{ name: "topic", notes: 2 }]),
  linkBacklinks: vi.fn(async () => []),
  linkOutgoing: vi.fn(async () => []),
  noteBlocks: vi.fn(async () => ({ blocks: [] })),
  search: vi.fn(async () => []),
}));
vi.mock("../../host", async (original) => ({
  ...(await original<typeof import("../../host")>()),
  host,
}));

import { commands } from "../../commands";
import { setState } from "../../state/vault";
import { Sidebar } from "./Sidebar";
import { LinksPanel, OutlinePanel, SearchPanel, TagsPanel } from "./StandalonePanels";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const tabs = () => [...root.querySelectorAll("nav [role='tab']")].map((tab) => tab.textContent);
const run = (id: string) => commands.find((command) => command.id === id)!.run();

beforeEach(() => {
  root = document.createElement("div");
  document.body.append(root);
  setState({ info: { name: "Alpha" } as never, sidebarView: "files", query: "", hits: [], entries: [], current: null });
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  setState({ info: null, sidebarView: "files", query: "", hits: [], current: null });
});

describe("panels of their own (REQ-WRK-27)", () => {
  it("leaves out of Files what has its own panel, and puts it back when that panel closes", () => {
    const [separate, setSeparate] = createSignal(true);
    setState("sidebarView", "tags");
    dispose = render(() => <><Sidebar /><Show when={separate()}><SearchPanel /><TagsPanel /></Show></>, root);
    expect(tabs()).toEqual(["Notes", "Outline"]);
    expect(root.querySelector("nav [aria-selected='true']")!.textContent).toBe("Notes");
    expect(root.querySelectorAll(".search-field")).toHaveLength(1);
    expect(root.querySelector("nav .search-field")).toBeNull();
    setSeparate(false);
    expect(tabs()).toEqual(["Notes", "Tags", "Outline"]);
    expect(root.querySelector("nav .search-field")).not.toBeNull();
  });

  it("shows results in the Search panel and keeps the files in place", () => {
    setState({ query: "bravo", hits: [{ key: "b", kind: "name", path: "Bravo.md", line: null, snippet: "" }] as never });
    dispose = render(() => <><Sidebar /><SearchPanel /></>, root);
    expect(root.querySelector("[data-side-panel='search'] .result")).not.toBeNull();
    expect(root.querySelector("nav .result")).toBeNull();
  });

  it("shows a tag's notes in the Tags panel when nothing else can", async () => {
    dispose = render(() => <TagsPanel />, root);
    await settle();
    expect(root.querySelector(".tag-row")!.textContent).toContain("topic");
    setState({ query: "#topic", hits: [{ key: "a", kind: "name", path: "Alpha.md", line: null, snippet: "" }] as never });
    expect(root.querySelector(".result")!.textContent).toContain("Alpha");
    root.querySelector<HTMLButtonElement>(".side-panel-back")!.click();
    await settle();
    expect(root.querySelector(".tag-list")).not.toBeNull();
  });

  it("follows the open note in Outline and Links", async () => {
    dispose = render(() => <><OutlinePanel /><LinksPanel /></>, root);
    expect([...root.querySelectorAll(".empty")].map((note) => note.textContent)).toEqual(["No note open.", "No note open."]);
    setState("current", "Alpha.md");
    await settle();
    expect(host.noteBlocks).toHaveBeenCalledWith("Alpha.md");
    expect(host.linkBacklinks).toHaveBeenCalledWith("Alpha.md");
  });

  it.each([["show-tags", "tags"], ["show-outline", "outline"], ["search", "search"]])("%s asks for the panel first", (id, kind) => {
    const asked = vi.fn((event: Event) => event.preventDefault());
    window.addEventListener("panel:show", asked);
    run(id);
    window.removeEventListener("panel:show", asked);
    expect((asked.mock.calls[0][0] as CustomEvent).detail).toEqual({ kind });
  });
});
