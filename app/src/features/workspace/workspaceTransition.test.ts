import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { attachWorkspaceTransitionRoot, runWorkspaceTransition } from "./workspaceTransition";

describe("workspace transitions", () => {
  let detach: (() => void) | undefined;
  let originalMatchMedia: typeof window.matchMedia;

  beforeEach(() => {
    originalMatchMedia = window.matchMedia;
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: vi.fn().mockReturnValue({ matches: false }),
    });
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(true) });
  });

  afterEach(() => {
    detach?.();
    detach = undefined;
    Object.defineProperty(window, "matchMedia", { configurable: true, value: originalMatchMedia });
    vi.unstubAllGlobals();
  });

  it("runs pane changes through the workspace root transition", () => {
    const update = vi.fn();
    const startViewTransition = vi.fn((callback: () => void) => callback());
    detach = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    runWorkspaceTransition(update);

    expect(startViewTransition).toHaveBeenCalledWith(update);
    expect(update).toHaveBeenCalledOnce();
  });

  it("swaps instantly when view transition scopes are unavailable", () => {
    const update = vi.fn();
    const startViewTransition = vi.fn();
    vi.stubGlobal("CSS", { supports: vi.fn().mockReturnValue(false) });
    detach = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    runWorkspaceTransition(update);

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(update).toHaveBeenCalledOnce();
  });

  it("swaps instantly when reduced motion is requested", () => {
    const update = vi.fn();
    const startViewTransition = vi.fn();
    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      value: vi.fn().mockReturnValue({ matches: true }),
    });
    detach = attachWorkspaceTransitionRoot({ startViewTransition } as unknown as HTMLElement);

    runWorkspaceTransition(update);

    expect(startViewTransition).not.toHaveBeenCalled();
    expect(update).toHaveBeenCalledOnce();
  });

  it("swaps instantly before a workspace root is mounted", () => {
    const update = vi.fn();

    runWorkspaceTransition(update);

    expect(update).toHaveBeenCalledOnce();
  });
});
