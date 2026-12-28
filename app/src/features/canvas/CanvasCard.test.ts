import { describe, expect, it } from "vitest";
import type { CanvasNode } from "../../host";
import { canvasNodeLabel } from "./CanvasCard";

const text = (value: string) => ({ id: "b7951a6e507a4f9a", type: "text", text: value, x: 0, y: 0, width: 1, height: 1 }) as CanvasNode;

describe("card titles", () => {
  it("titles a text card by its first line, never its ID", () => {
    expect(canvasNodeLabel(text("\n## **First** line\nmore"))).toBe("First line");
    expect(canvasNodeLabel(text("- [ ] a_task"))).toBe("a_task");
    expect(canvasNodeLabel(text("x".repeat(80)))).toBe(`${"x".repeat(60)}…`);
    expect(canvasNodeLabel(text("  \n"))).toBe("Text card");
  });
});
