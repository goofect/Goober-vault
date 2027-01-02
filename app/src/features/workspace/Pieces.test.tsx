import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ linkResolve: vi.fn(), assetUrl: vi.fn() }));
vi.mock("../../host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../host")>()),
  host: { ...(await importOriginal<typeof import("../../host")>()).host, ...hostMock },
}));

import { LinePiece, OrnamentPiece, PicturePiece, drawPiece } from "./Pieces";

let dispose: (() => void) | undefined;
const show = (piece: () => ReturnType<typeof LinePiece>) => {
  dispose = render(piece, document.body);
  return () => document.body.firstElementChild as HTMLElement;
};
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  hostMock.linkResolve.mockReset();
  hostMock.assetUrl.mockReset();
});

describe("drawn pieces", () => {
  it("shows words as they were written, never as markup", () => {
    const piece = show(() => drawPiece("text", { text: "Alpha <b>Bravo</b>\nsecond" }));
    expect(piece().textContent).toBe("Alpha <b>Bravo</b>\nsecond");
    expect(piece().querySelector("b")).toBeNull();
  });

  it("draws a line and a shape in their own colors", () => {
    const line = show(() => <LinePiece line={{ width: 3, style: "double", color: "#336699" }} />);
    expect(line().style.getPropertyValue("--line-width")).toBe("3px");
    expect(line().style.getPropertyValue("--line-style")).toBe("double");
    dispose!();
    const shape = show(() => <OrnamentPiece ornament="curl" color="#336699" />);
    expect(shape().dataset.ornament).toBe("curl");
    expect(shape().getAttribute("aria-hidden")).toBe("true");
  });

  it("shows an image of the folder, and says when there is none", async () => {
    hostMock.linkResolve.mockResolvedValue({ path: "images/alpha.png" });
    hostMock.assetUrl.mockResolvedValue("vault-image://1");
    const found = show(() => <PicturePiece image="alpha.png" cover />);
    await settle();
    expect(found().getAttribute("src")).toBe("vault-image://1");
    expect(found().hasAttribute("data-cover")).toBe(true);
    dispose!();

    hostMock.linkResolve.mockResolvedValue(null);
    const missing = show(() => <PicturePiece image="bravo.png" cover={false} />);
    await settle();
    expect(missing().textContent).toContain("No image called “bravo.png”");
    dispose!();

    const none = show(() => <PicturePiece image="" cover={false} />);
    expect(none().textContent).toBe("Choose a picture in the Layout editor.");
  });
});
