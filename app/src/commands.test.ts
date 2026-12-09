// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { commands } from "./commands";

const toggleTheme = commands.find((command) => command.id === "toggle-theme")!.run;

describe("root theme switching", () => {
  beforeEach(() => {
    delete document.documentElement.dataset.theme;
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: false })));
  });

  afterEach(() => {
    delete document.documentElement.dataset.theme;
    vi.unstubAllGlobals();
  });

  it("toggles one root data attribute", () => {
    toggleTheme();
    expect(document.documentElement.dataset.theme).toBe("dark");
    toggleTheme();
    expect(document.documentElement.dataset.theme).toBe("light");
  });

  it("chooses the opposite of the system theme when no override exists", () => {
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: true })));
    toggleTheme();
    expect(document.documentElement.dataset.theme).toBe("light");
  });
});
