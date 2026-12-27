// @vitest-environment jsdom
import { createRoot } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ openMenu: vi.fn(), openNote: vi.fn(async () => {}), trash: vi.fn(), setTitleFocus: vi.fn(), state: { readOnly: false } }));
vi.mock("../file-tree/ContextMenu", () => ({ openMenu: mocks.openMenu }));
vi.mock("../file-tree/actions", () => ({ trash: mocks.trash, setTitleFocus: mocks.setTitleFocus }));
vi.mock("../../state/vault", () => ({ openNote: mocks.openNote, state: mocks.state }));
vi.mock("../tabs/tabState", () => ({ openBeside: (open: () => unknown) => open() }));

import { rowMenu } from "./rowMenu";

afterEach(() => {
  mocks.openMenu.mockReset();
  mocks.state.readOnly = false;
  document.body.replaceChildren();
});

const setup = () => {
  const container = document.createElement("div");
  container.innerHTML = '<div tabindex="0" aria-activedescendant="cell"><div data-note="Alpha.md"><span id="cell">Alpha</span></div></div>';
  document.body.append(container);
  const dispose = createRoot((end) => { rowMenu(container); return end; });
  return { container, dispose };
};
const labels = () => (mocks.openMenu.mock.calls[0]![2] as { label: string }[]).map((item) => item.label);

describe("a row's menu", () => {
  it("opens on a right click and renames, opens beside and trashes that note", async () => {
    const { container, dispose } = setup();
    container.querySelector("span")!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    expect(labels()).toEqual(["Open in new tab", "Rename", "Move to trash"]);
    const items = mocks.openMenu.mock.calls[0]![2] as { run: () => void }[];
    items[1]!.run();
    await vi.waitFor(() => expect(mocks.setTitleFocus).toHaveBeenCalledWith("Alpha.md"));
    items[2]!.run();
    expect(mocks.trash).toHaveBeenCalledWith("Alpha.md");
    dispose();
  });

  it("opens for the current row from the keyboard, and only opens in a read-only folder", () => {
    mocks.state.readOnly = true;
    const { container, dispose } = setup();
    const list = container.firstElementChild as HTMLElement;
    list.focus();
    list.dispatchEvent(new KeyboardEvent("keydown", { key: "F10", shiftKey: true, bubbles: true }));
    expect(labels()).toEqual(["Open in new tab"]);
    dispose();
  });
});
