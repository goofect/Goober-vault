// @vitest-environment jsdom
// "Show tags" and "Show outline" must show something when the sidebar is out of sight.
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ tagList: vi.fn(async () => []) }));
vi.mock("./host", async (original) => ({
  ...(await original<typeof import("./host")>()),
  host,
}));

import { commands } from "./commands";
import { Sidebar } from "./features/sidebar/Sidebar";
import { setSidebarHidden, sidebarHidden } from "./features/sidebar/sidebarState";
import { setState } from "./state/vault";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
  root = document.createElement("div");
  document.body.append(root);
  setState({ info: { name: "Alpha" } as never, sidebarView: "files" });
});

afterEach(() => {
  dispose?.();
  document.body.replaceChildren();
  setSidebarHidden(false);
  setState({ info: null, sidebarView: "files", query: "" });
});

const run = (id: string) => commands.find((command) => command.id === id)!.run();

describe.each([["show-tags", "Tags"], ["show-outline", "Outline"]])("%s", (id, label) => {
  it("shows a hidden sidebar and focuses the chosen view", () => {
    dispose = render(() => <Sidebar />, root);
    setSidebarHidden(true);
    run(id);
    expect(sidebarHidden()).toBe(false);
    expect(root.querySelector("nav")!.hidden).toBe(false);
    expect(document.activeElement?.textContent).toBe(label);
    expect(document.activeElement?.getAttribute("aria-selected")).toBe("true");
  });

  it("opens the folded dock of a declared layout that holds the sidebar", () => {
    root.className = "workspace-dock-folded";
    const open = document.createElement("button");
    open.className = "workspace-dock-fold";
    const onOpen = vi.fn();
    open.addEventListener("click", onOpen);
    const viewport = document.createElement("div");
    root.append(open, viewport);
    dispose = render(() => <Sidebar />, viewport);
    run(id);
    expect(onOpen).toHaveBeenCalledOnce();
  });
});
