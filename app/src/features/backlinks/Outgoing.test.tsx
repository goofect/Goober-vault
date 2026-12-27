// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ linkOutgoing: vi.fn(), linkResolve: vi.fn() }));
vi.mock("../../host", async (original) => ({ ...(await original<typeof import("../../host")>()), host }));
const create = vi.hoisted(() => vi.fn());
vi.mock("../constructors/actions", () => ({ openConstructorCreation: create }));

import { setState } from "../../state/vault";
import { Outgoing } from "./Outgoing";

const links = [
  { target: "Group/Entry", line: 1, path: "Group/Entry.md", missing: false },
  { target: "Missing", line: 2, path: "Missing.md", missing: true },
  { target: "missing#Part", line: 3, path: "missing.md", missing: true },
];

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const rows = () => [...root.querySelectorAll<HTMLButtonElement>(".outgoing-link")];
async function mount() {
  dispose = render(() => <Outgoing path="Alpha.md" />, root);
  await settle();
}

beforeEach(() => {
  root = document.createElement("div");
  document.body.append(root);
  host.linkOutgoing.mockReset().mockResolvedValue(links);
  host.linkResolve.mockReset().mockResolvedValue(null);
  create.mockReset();
  setState({ readOnly: false, notice: null });
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
});

describe("links from the open note (REQ-VUE-30)", () => {
  it("lists each linked note once, marks the missing ones and offers to create them", async () => {
    await mount();
    expect(root.querySelector("h2")!.textContent).toBe("Links to 2 notes");
    expect(rows().map((row) => [row.querySelector(".outgoing-name")!.textContent, row.hasAttribute("data-missing")]))
      .toEqual([["Entry", false], ["Missing", true]]);
    expect(rows()[0].querySelector(".outgoing-folder")!.textContent).toBe("Group");
    expect(rows()[1].getAttribute("aria-label")).toBe("Missing, not created yet");
    rows()[1].click();
    await settle();
    expect(create).toHaveBeenCalledWith({ schemaHints: [], title: "Missing", plainNotePath: "Missing.md" });
  });

  it("does not call a ./ link to a note uncreated, or offer to create it", async () => {
    host.linkOutgoing.mockResolvedValue([{ target: "./Alpha.md", line: 1, path: "./Alpha.md", missing: true }]);
    await mount();
    expect(rows()[0].hasAttribute("data-missing")).toBe(false);
    expect(rows()[0].getAttribute("aria-label")).toBeNull();
    expect(rows()[0].querySelector(".outgoing-folder")).toBeNull();
    rows()[0].click();
    await settle();
    expect(create).not.toHaveBeenCalled();
  });

  it("offers no creation in a read-only folder", async () => {
    setState({ readOnly: true });
    await mount();
    rows()[1].click();
    await settle();
    expect(create).not.toHaveBeenCalled();
  });

  it("says so when the links could not be read, and reads them again", async () => {
    host.linkOutgoing.mockRejectedValueOnce(new Error("busy"));
    await mount();
    expect(root.querySelector('[role="alert"]')!.textContent).toContain("busy");
    root.querySelector<HTMLButtonElement>(".panel-state-retry")!.click();
    await settle();
    expect(rows()).toHaveLength(2);
  });
});
