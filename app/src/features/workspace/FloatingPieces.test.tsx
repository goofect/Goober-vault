import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LayoutFloatingPlace } from "../../host";
import { FloatingPieces, placeStyle, type FloatingFactory } from "./FloatingPieces";
import type { FloatingProjection } from "./layoutProjection";

const place: LayoutFloatingPlace = { x: 8, y: 12, width: 240, height: 160, anchor: "bottom-right", bare: false };
const tab = (id: string) => ({ id, component: "heading", title: id, params: {} });
const piece: FloatingProjection = { id: "main:/floating/0", tabs: [tab("entry"), tab("owner")], active: "entry" };

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
});

describe("FloatingPieces", () => {
  it("measures a piece from its corner and keeps it inside the window", () => {
    expect(placeStyle(place)).toEqual({
      right: "max(0px, min(8px, 100% - 240px))",
      bottom: "max(0px, min(12px, 100% - 160px))",
      width: "min(240px, 100%)",
      height: "min(160px, 100%)",
    });
  });

  it("makes a tab's panel when it comes to the front, and keeps it while the piece moves", () => {
    const made: string[] = [];
    const gone = vi.fn();
    const create: FloatingFactory = ({ id }) => {
      made.push(id);
      return { element: document.createElement("p"), init: () => {}, dispose: gone };
    };
    const [at, setAt] = createSignal(place);
    const [chosen, setChosen] = createSignal<Record<string, string>>({});
    dispose = render(() => (
      <FloatingPieces
        pieces={[piece]}
        place={() => at()}
        chosen={chosen()}
        onTab={(pieceId, panelId) => setChosen({ [pieceId]: panelId })}
        create={create}
        away={false}
      />
    ), document.body);

    expect(made).toEqual(["entry"]);
    setAt({ ...place, x: 40, bare: true });
    expect(made).toEqual(["entry"]);
    expect(document.querySelector("[data-floating]")?.hasAttribute("data-bare")).toBe(true);

    document.querySelectorAll<HTMLButtonElement>("[role=tab]")[1]!.click();
    expect(made).toEqual(["entry", "owner"]);
    expect([...document.querySelectorAll<HTMLElement>("[data-part=floating-content]")].map((content) => content.hidden)).toEqual([true, false]);
    expect(gone).not.toHaveBeenCalled();
  });
});
