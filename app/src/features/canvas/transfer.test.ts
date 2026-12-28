// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ pickFile: vi.fn(), canvasImport: vi.fn(), askYesNo: vi.fn() }));
vi.mock("../../host", () => ({ host: hostMock, errorText: (error: unknown) => String(error) }));
vi.mock("../../host/api/canvas", () => ({ canvasApi: hostMock }));

import { setState, state } from "../../state/vault";
import { setShownCanvas, shownCanvas } from "./shownCanvas";
import { importObsidianCanvas, offerCanvas } from "./transfer";

beforeEach(() => {
  vi.clearAllMocks();
  setState({ info: { root: "/vault" } as never, notice: null, error: null });
  setShownCanvas(null);
});

describe("Obsidian canvas import", () => {
  it("imports the picked file as a new view and shows it", async () => {
    hostMock.pickFile.mockResolvedValue("/elsewhere/Item map.canvas");
    hostMock.canvasImport.mockResolvedValue({ view: { id: "item-map", name: "Item map" }, hash: "h" });
    await importObsidianCanvas();
    expect(hostMock.pickFile).toHaveBeenCalledWith("Obsidian canvas", ["canvas"]);
    expect(hostMock.canvasImport).toHaveBeenCalledWith("/elsewhere/Item map.canvas");
    expect(shownCanvas()).toEqual({ viewId: "item-map", name: "Item map" });
  });

  it("asks before importing a canvas file in the folder", async () => {
    hostMock.askYesNo.mockResolvedValueOnce(false);
    await offerCanvas("Maps/Item.canvas");
    expect(hostMock.canvasImport).not.toHaveBeenCalled();

    hostMock.askYesNo.mockResolvedValueOnce(true);
    hostMock.canvasImport.mockResolvedValue({ view: { id: "item", name: "Item" }, hash: "h" });
    await offerCanvas("Maps/Item.canvas");
    expect(hostMock.canvasImport).toHaveBeenCalledWith("/vault/Maps/Item.canvas");
    expect(shownCanvas()).toEqual({ viewId: "item", name: "Item" });
  });

  it("does nothing when the picker is cancelled, and reports a failed import", async () => {
    hostMock.pickFile.mockResolvedValueOnce(null);
    await importObsidianCanvas();
    expect(hostMock.canvasImport).not.toHaveBeenCalled();

    hostMock.pickFile.mockResolvedValueOnce("/elsewhere/bad.canvas");
    hostMock.canvasImport.mockRejectedValueOnce("invalid JSON Canvas");
    await importObsidianCanvas();
    expect(state.error).toBe("The canvas could not be imported: invalid JSON Canvas");
  });
});
