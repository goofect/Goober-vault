// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const openNote = vi.hoisted(() => vi.fn());
vi.mock("../../state/vault", async (load) => ({ ...await load<object>(), openNote }));

import { host } from "../../host";
import { setState } from "../../state/vault";
import { CanvasDialog } from "./CanvasDialog";
import { setShownCanvas, shownCanvas } from "./shownCanvas";

let root: HTMLElement;
let dispose: () => void;

beforeEach(() => {
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  HTMLDialogElement.prototype.close = function () { this.open = false; this.dispatchEvent(new Event("close")); };
  // The cards near the viewport are drawn, so it needs a height.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({ width: 240, height: 240, top: 0, left: 0, right: 240, bottom: 240 } as DOMRect);
  vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(240);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(240);
  root = document.body.appendChild(document.createElement("div"));
});
afterEach(() => { dispose(); root.remove(); vi.restoreAllMocks(); });

describe("a saved view over the window (REQ-WRK-38)", () => {
  it("draws the rows for the open note, and opens the one that is clicked in place of the dialog", async () => {
    setState("current", "Alpha.md");
    const view = { id: "entries", name: "All entries", kind: "board", fields: [], sort: [], group_by: "status", tree: null, on_drop: null };
    vi.spyOn(host, "savedViewRead").mockResolvedValue({ view, hash: "h" } as never);
    const run = vi.spyOn(host, "savedViewRun").mockResolvedValue({
      view_id: "entries", fields: [], default_fields: [], available_fields: [], groups: [{ value: "open", entity_ids: ["1"] }], edges: [],
      page: { rows: [{ entity_id: "1", note: "Beta.md", modified: null, block_id: null, kind: null, properties: [], formulas: {} }], next_cursor: null },
    } as never);
    setShownCanvas({ viewId: "entries", name: "All entries", kind: "board" });
    dispose = render(() => <CanvasDialog viewId="entries" name="All entries" kind="board" />, root);

    await vi.waitFor(() => expect(root.querySelector('[data-note="Beta.md"]')).not.toBeNull());
    expect(run).toHaveBeenCalledWith({ id: "entries", focused_note: "Alpha.md", cursor: null, page_size: 100 });
    root.querySelector<HTMLElement>('[data-note="Beta.md"]')!.click();
    expect(openNote).toHaveBeenCalledWith("Beta.md");
    expect(shownCanvas()).toBeNull();
  });
});
