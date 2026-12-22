import { describe, expect, it } from "vitest";
import { fit, type Leaf, type Part } from "./fitSizes";

const open: Leaf = {};
const row = (children: Part[], shares: number[]): Part => ({ dir: "row", children, shares });
const column = (children: Part[], shares: number[]): Part => ({ dir: "column", children, shares });
const widths = (part: Part, w: number, h = 600) => fit(part, w, h).children.map((child) => child.w);

describe("fit", () => {
  it("shares the window out when nothing keeps its size", () => {
    expect(widths(row([open, open, open], [1, 2, 1]), 1000)).toEqual([250, 500, 250]);
    expect(widths(row([open, open, open], [1, 1, 1]), 1000)).toEqual([333, 334, 333]);
  });

  it("keeps one width while the others stretch in their own proportion", () => {
    const part = row([{ keep: { width: 240 } }, open, open], [1, 2, 1]);
    expect(widths(part, 1000)).toEqual([240, 507, 253]);
    expect(widths(part, 1840)).toEqual([240, 1067, 533]);
  });

  it("keeps the width of a column when one space in it asks for that", () => {
    const part = row([column([open, { keep: { width: 300, height: 120 } }], [1, 1]), open], [1, 1]);
    const fitted = fit(part, 1000, 600);
    expect(fitted.children.map((child) => child.w)).toEqual([300, 700]);
    expect(fitted.children[0].children.map((child) => child.h)).toEqual([480, 120]);
  });

  it("stretches only the free part of a row that lies in another row", () => {
    expect(widths(row([open, row([open, { keep: { width: 200 } }], [1, 1])], [1, 2]), 1000)).toEqual([400, 600]);
  });

  it("gives way when the others would get too small, and when nothing else can stretch", () => {
    expect(widths(row([{ keep: { width: 400 } }, open], [1, 1]), 450)).toEqual([350, 100]);
    expect(widths(row([{ keep: { width: 100 } }, { keep: { width: 300 } }], [1, 1]), 800)).toEqual([200, 600]);
  });
});
