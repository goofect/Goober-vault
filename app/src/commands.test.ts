// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ windowZoom: vi.fn() }));
vi.mock("./host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./host")>()),
  host: hostMock,
}));

import { commands, installKeys } from "./commands";
import { setState, state } from "./state/vault";

const toggleTheme = commands.find((command) => command.id === "toggle-theme")!.run;
const toggleDensity = commands.find((command) => command.id === "toggle-density")!.run;

describe("root appearance switching", () => {
  beforeEach(() => {
    delete document.documentElement.dataset.theme;
    delete document.documentElement.dataset.density;
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: false })));
  });

  afterEach(() => {
    delete document.documentElement.dataset.theme;
    delete document.documentElement.dataset.density;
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

  it("switches density by setting and removing one root attribute", () => {
    toggleDensity();
    expect(document.documentElement.dataset.density).toBe("compact");
    toggleDensity();
    expect(document.documentElement.hasAttribute("data-density")).toBe(false);
  });
});

describe("zoom commands", () => {
  afterEach(() => {
    hostMock.windowZoom.mockReset();
    setState("error", null);
  });

  it("asks the host for one step per key and reports a failed save", async () => {
    hostMock.windowZoom.mockResolvedValue(110);
    const uninstall = installKeys();
    const isMac = navigator.platform.toLowerCase().includes("mac");
    const press = (key: string) =>
      window.dispatchEvent(new KeyboardEvent("keydown", { key, metaKey: isMac, ctrlKey: !isMac }));
    press("=");
    press("-");
    press("0");
    expect(hostMock.windowZoom.mock.calls).toEqual([["in"], ["out"], ["reset"]]);

    hostMock.windowZoom.mockRejectedValueOnce({ code: "workspace_state_invalid", message: "Workspace state is invalid." });
    press("=");
    await vi.waitFor(() => expect(state.error).toContain("Zoom could not be saved"));
    uninstall();
  });
});
