// @vitest-environment jsdom
// A failed read must not look like an empty result.
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";

const reads = vi.hoisted(() => ({ linkSuggest: vi.fn(), tagList: vi.fn() }));
vi.mock("./host", async (original) => {
  const real = await original<typeof import("./host")>();
  return { ...real, host: { ...real.host, ...reads } };
});

import { CommandPalette } from "./features/commands/CommandPalette";
import { openCommandPalette } from "./features/commands/paletteState";
import { Sidebar } from "./features/sidebar/Sidebar";
import { setState } from "./state/vault";

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
let dispose: (() => void) | undefined;

function mount(view: () => any) {
  const root = document.body.appendChild(document.createElement("div"));
  dispose = render(view, root);
  return root;
}

afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  setState({ info: null, sidebarView: "files", indexVersion: 0 });
});

describe("load failures", () => {
  it("says why Go to note has no notes, and forgets it on the next good answer", async () => {
    HTMLDialogElement.prototype.showModal = function () { this.setAttribute("open", ""); };
    reads.linkSuggest.mockRejectedValueOnce({ code: "busy", message: "The index is busy." }).mockResolvedValue([]);
    const root = mount(() => <CommandPalette />);
    openCommandPalette("notes");
    await settle();
    const empty = () => root.querySelector("[data-part=palette-empty]")!.textContent;
    expect(empty()).toBe("Could not load: The index is busy.");

    const input = root.querySelector("input")!;
    input.value = "Alpha";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    expect(empty()).toBe("No matching notes.");
  });

  it("says why the tag list is empty, and forgets it on the next good answer", async () => {
    reads.tagList.mockRejectedValueOnce({ code: "busy", message: "The index is busy." }).mockResolvedValue([]);
    setState({ info: { name: "Vault", root: "/v", note_count: 0, scan_ms: 0 } as never, sidebarView: "tags", entries: [] });
    const root = mount(() => <Sidebar />);
    await settle();
    const empty = () => root.querySelector(".tag-list p")!.textContent;
    expect(empty()).toBe("Could not load: The index is busy.");

    setState("indexVersion", 1);
    await settle();
    expect(empty()).toBe("No tags in this folder.");
  });
});
