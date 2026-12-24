// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { restoreAppearance, toggleDensity, toggleLightDark } from "./appearance";

const root = document.documentElement;
const startAgain = () => {
  delete root.dataset.theme;
  delete root.dataset.density;
  restoreAppearance();
};

describe("light or dark and density", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: false })));
    startAgain();
  });
  afterEach(() => vi.unstubAllGlobals());

  it("are kept for the next start", () => {
    toggleLightDark();
    toggleDensity();
    startAgain();
    expect([root.dataset.theme, root.dataset.density]).toEqual(["dark", "compact"]);
  });

  it("follow the system again once the choice is what the system shows", () => {
    toggleLightDark();
    toggleLightDark();
    toggleDensity();
    toggleDensity();
    startAgain();
    expect(root.hasAttribute("data-theme")).toBe(false);
    expect(root.hasAttribute("data-density")).toBe(false);
    expect(localStorage.length).toBe(0);
  });
});
