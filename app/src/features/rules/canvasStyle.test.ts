import { afterEach, describe, expect, it } from "vitest";
import { CanvasStyleTable } from "./canvasStyle";

function pane() {
  const root = document.createElement("div");
  document.body.append(root);
  return root;
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("typed canvas style mapping", () => {
  it("maps the fixed tokens to canvas fields and resolves CSS variables in the pane", () => {
    const root = pane();
    root.style.setProperty("--palette-danger", "rgb(200, 0, 0)");
    const table = new CanvasStyleTable(root);
    expect(table.styleFor("node", {
      accent: "var(--palette-danger)",
      surface: "rgb(240, 240, 240)",
      ink: "rgb(10, 10, 10)",
      border: "rgb(200, 0, 0)",
      opacity: 0.5,
      strikethrough: true,
      badge_text: "P1",
      badge_icon: "flag",
    })).toEqual({
      fill: "rgb(240, 240, 240)",
      stroke: "rgb(200, 0, 0)",
      strokeWidth: 1,
      text: "rgb(10, 10, 10)",
      opacity: 0.5,
      strikethrough: true,
      badgeText: "P1",
      badgeIcon: "flag",
    });
  });

  it("leaves canvas defaults alone when no visual tokens are set", () => {
    const root = pane();
    const table = new CanvasStyleTable(root);
    expect(table.styleFor("node", {})).toEqual({});
    expect(root.children.length).toBe(0);
  });

  it("preserves an explicit zero opacity", () => {
    const table = new CanvasStyleTable(pane());
    expect(table.styleFor("node", { opacity: 0 })).toEqual({ opacity: 0 });
  });

  it("caches answers until cleared", () => {
    const root = pane();
    const table = new CanvasStyleTable(root);
    expect(table.styleFor("card", { surface: "red" }).fill).toBe("red");
    expect(table.styleFor("card", { surface: "blue" }).fill).toBe("blue");
    expect(table.styleFor("card", { surface: "red" }).fill).toBe("red");
    table.clear();
    expect(table.styleFor("card", { surface: "red" }).fill).toBe("red");
  });

  it("ignores malformed token values at the renderer boundary", () => {
    const root = pane();
    const table = new CanvasStyleTable(root);
    expect(table.styleFor("node", { accent: "red; background: url(x)" } as never)).toEqual({});
  });
});
