// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { applyGuards, guardOn, toggleGuard } from "./guards";

afterEach(() => {
  localStorage.clear();
  applyGuards();
});

describe("accessibility guards", () => {
  it("start on, and remember on this device that one was turned off", () => {
    const root = document.documentElement;
    applyGuards();
    expect([guardOn("focus"), guardOn("motion")]).toEqual([true, true]);
    expect(root.hasAttribute("data-guard-focus")).toBe(false);
    expect(toggleGuard("focus")).toBe(false);
    expect(root.getAttribute("data-guard-focus")).toBe("off");
    expect(root.hasAttribute("data-guard-motion")).toBe(false);
    root.removeAttribute("data-guard-focus");
    applyGuards();
    expect(root.getAttribute("data-guard-focus")).toBe("off");
    expect(toggleGuard("focus")).toBe(true);
    expect(root.hasAttribute("data-guard-focus")).toBe(false);
  });
});
